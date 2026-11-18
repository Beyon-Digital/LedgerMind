//! Legacy contact map — the deterministic, forever-stable binding from
//! every `contacts.id` to a `party_id` (§25 C01, P11's
//! `migration_event_map` claim pattern). Rows are append-only: once
//! claimed the binding never changes — existing contact IDs stay
//! resolvable forever and the original record identity is preserved.
//!
//! `commercial.contacts.import` batches over unmapped `contacts` rows
//! (`FOR UPDATE SKIP LOCKED`): each won claim creates one party (from the
//! deterministic import identity) + its role + channel copies, and a
//! same-name existing party produces a `party.duplicate_suspect`
//! WorkItem — NEVER an automatic fuzzy merge.

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::digest;
use super::error::MasterDataError;
use super::parties;
use super::rowutil;
use super::types::{
    ChannelInput, ChannelKind, ImportReport, ImportSpec, LegacyContactMap, MapOrigin,
    PartyCreateSpec, PartyKind, PartyRoleKind,
};
use crate::finance::commands::uow::Invocation;
use crate::finance::workflow::types::NewWorkItem;
use crate::finance::workflow::workitem;

fn map_from_row(row: sea_orm::QueryResult) -> Result<LegacyContactMap, MasterDataError> {
    Ok(LegacyContactMap {
        legacy_contact_id: rowutil::req_uuid(
            rowutil::opt_str(&row, "legacy_contact_id")?,
            "legacy_contact_id",
        )?,
        entity_id: rowutil::req_uuid(rowutil::opt_str(&row, "entity_id")?, "entity_id")?,
        party_id: rowutil::req_uuid(rowutil::opt_str(&row, "party_id")?, "party_id")?,
        mapped_by: MapOrigin::parse(&rowutil::req_str(&row, "mapped_by")?)
            .ok_or_else(|| MasterDataError::dependency("mapped_by_decode"))?,
        mapped_command_id: rowutil::req_uuid(
            rowutil::opt_str(&row, "mapped_command_id")?,
            "mapped_command_id",
        )?,
        mapped_at: rowutil::ts(&row, "mapped_at")
            .ok_or_else(|| MasterDataError::dependency("mapped_at_missing"))?,
        detail: rowutil::opt_str(&row, "detail")?
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_else(|| serde_json::json!({})),
    })
}

const MAP_SELECT: &str =
    "SELECT legacy_contact_id::text, entity_id::text, party_id::text, mapped_by, \
     mapped_command_id::text, mapped_at, detail::text FROM legacy_contact_map";

/// Resolve a legacy `contacts.id` to a `party_id` — the forever-stable
/// lookup the rest of the estate relies on (existing ids never go dead).
pub async fn resolve(
    tx: &DatabaseTransaction,
    legacy_contact_id: Uuid,
) -> Result<Option<Uuid>, MasterDataError> {
    let row = tx
        .query_one(rowutil::stmt(
            "SELECT party_id::text FROM legacy_contact_map WHERE legacy_contact_id = $1::uuid",
            vec![legacy_contact_id.to_string().into()],
        ))
        .await?;
    row.map(|r| rowutil::req_uuid(rowutil::opt_str(&r, "party_id")?, "party_id"))
        .transpose()
}

/// Fetch the full map row.
pub async fn get(
    tx: &DatabaseTransaction,
    legacy_contact_id: Uuid,
) -> Result<Option<LegacyContactMap>, MasterDataError> {
    tx.query_one(rowutil::stmt(
        &format!("{MAP_SELECT} WHERE legacy_contact_id = $1::uuid"),
        vec![legacy_contact_id.to_string().into()],
    ))
    .await?
    .map(map_from_row)
    .transpose()
}

/// `commercial.contact.map` — the explicit binding. The claim is the
/// PK insert: a won insert binds; an existing row under the same party
/// replays (`deduplicated`); the same contact under a different party is
/// `IDEMPOTENCY_CONFLICT` — the binding never changes once claimed.
pub async fn map_explicit(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &super::types::ContactMapSpec,
) -> Result<(LegacyContactMap, bool), MasterDataError> {
    let entity_id = inv.context.entity_id();
    // The contact row must exist — the map claims a real legacy record.
    let contact = tx
        .query_one(rowutil::stmt(
            "SELECT id::text FROM contacts WHERE id = $1::uuid",
            vec![spec.legacy_contact_id.to_string().into()],
        ))
        .await?;
    if contact.is_none() {
        return Err(MasterDataError::not_found(
            "contacts",
            spec.legacy_contact_id,
        ));
    }
    // The target party must exist in this entity.
    let party = parties::get(tx, spec.party_id)
        .await?
        .ok_or_else(|| MasterDataError::not_found("parties", spec.party_id))?;
    if party.entity_id != entity_id {
        return Err(MasterDataError::not_found("parties", spec.party_id));
    }

    let won = tx
        .query_one(rowutil::stmt(
            "INSERT INTO legacy_contact_map (legacy_contact_id, entity_id, party_id, \
             mapped_by, mapped_command_id, detail) \
             VALUES ($1::uuid, $2::uuid, $3::uuid, 'EXPLICIT', $4::uuid, $5::jsonb) \
             ON CONFLICT (legacy_contact_id) DO NOTHING \
             RETURNING legacy_contact_id::text",
            vec![
                spec.legacy_contact_id.to_string().into(),
                entity_id.to_string().into(),
                spec.party_id.to_string().into(),
                inv.command_id.to_string().into(),
                serde_json::json!({"origin": "explicit_map"})
                    .to_string()
                    .into(),
            ],
        ))
        .await?;
    let deduplicated = won.is_none();
    let row = get(tx, spec.legacy_contact_id)
        .await?
        .ok_or_else(|| MasterDataError::dependency("contact_map_readback"))?;
    if deduplicated && row.party_id != spec.party_id {
        return Err(MasterDataError::idempotency_conflict(
            "legacy_contact_map",
            spec.legacy_contact_id,
        ));
    }
    Ok((row, deduplicated))
}

/// One legacy `contacts` row as the importer sees it.
#[derive(Debug, Clone)]
struct ContactRow {
    id: Uuid,
    kind: String,
    name: String,
    email: Option<String>,
    phone: Option<String>,
    notes: Option<String>,
    is_active: bool,
}

async fn unmapped_contacts(
    tx: &DatabaseTransaction,
    limit: i32,
) -> Result<Vec<ContactRow>, MasterDataError> {
    // FOR UPDATE SKIP LOCKED — concurrent imports skip in-flight rows.
    let rows = tx
        .query_all(rowutil::stmt(
            "SELECT c.id::text, c.kind, c.name, c.email, c.phone, c.notes, c.is_active \
             FROM contacts c \
             WHERE NOT EXISTS (SELECT 1 FROM legacy_contact_map m \
                               WHERE m.legacy_contact_id = c.id) \
             ORDER BY c.id LIMIT $1 \
             FOR UPDATE OF c SKIP LOCKED",
            vec![(limit as i64).into()],
        ))
        .await?;
    rows.iter()
        .map(|r| {
            Ok(ContactRow {
                id: rowutil::req_uuid(rowutil::opt_str(r, "id")?, "id")?,
                kind: rowutil::req_str(r, "kind")?,
                name: rowutil::req_str(r, "name")?,
                email: rowutil::opt_str(r, "email")?,
                phone: rowutil::opt_str(r, "phone")?,
                notes: rowutil::opt_str(r, "notes")?,
                is_active: r
                    .try_get::<bool>("", "is_active")
                    .map_err(MasterDataError::storage)?,
            })
        })
        .collect::<Vec<_>>()
        .into_iter()
        .collect::<Result<Vec<_>, MasterDataError>>()
}

fn normalize_name(name: &str) -> String {
    name.trim()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Emit the `party.duplicate_suspect` WorkItem for a name cluster — one
/// item per normalized-name cluster (reopened in place as members
/// accrete); NEVER an automatic merge.
async fn flag_duplicate_suspect(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    new_party_id: Uuid,
    normalized_name: &str,
    members: &[Uuid],
) -> Result<Uuid, MasterDataError> {
    let entity_id = inv.context.entity_id();
    let member_ids: Vec<String> = members.iter().map(|p| p.to_string()).collect();
    let (item, _deduped) = workitem::create(
        tx,
        &inv.context,
        &NewWorkItem {
            item_type: super::types::WORK_ITEM_PARTY_DUPLICATE.to_string(),
            book_id: inv.context.book_id(),
            source_kind: Some(super::types::SOURCE_PARTIES.to_string()),
            source_id: Some(new_party_id.to_string()),
            source_version: Some(members.len() as i64),
            title_key: "workflow.workitem.party_duplicate_suspect".to_string(),
            safe_parameters: serde_json::json!({
                "normalized_name": normalized_name,
                "party_ids": member_ids,
            }),
            reason_code: Some("duplicate_suspect".to_string()),
            priority: 50,
            due_at: None,
            queue: super::types::QUEUE_MASTER_DATA.to_string(),
            available_actions: serde_json::json!(["review", "dismiss"]),
            blocked_reasons: serde_json::json!([]),
            evidence_refs: serde_json::json!([]),
            required: true,
            dedupe_key: digest::duplicate_work_item_key(&entity_id, normalized_name),
        },
    )
    .await?;
    Ok(item.work_item_id)
}

/// `commercial.contacts.import` — a bounded batch over unmapped
/// `contacts` rows under `FOR UPDATE SKIP LOCKED`. Every won claim
/// creates one party (deterministic import identity) + the role implied
/// by `contacts.kind` + channel copies; same-name existing parties are
/// flagged via WorkItem — never auto-merged.
pub async fn import_batch(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &ImportSpec,
) -> Result<ImportReport, MasterDataError> {
    let limit = spec.limit.clamp(1, 500);
    let contacts = unmapped_contacts(tx, limit).await?;
    let entity_id = inv.context.entity_id();
    let mut mapped: i64 = 0;
    let mut duplicates_flagged: i64 = 0;

    for contact in &contacts {
        // Party first (the map's FK target) — deterministic id, and the
        // claim below decides which writer's party the contact binds to.
        let party_id = digest::imported_party_identity(&entity_id, &contact.id);
        let role = if contact.kind == "VENDOR" {
            PartyRoleKind::Vendor
        } else {
            PartyRoleKind::Customer
        };
        let mut channels = Vec::new();
        if let Some(email) = &contact.email {
            channels.push(ChannelInput {
                channel_id: None,
                channel_key: "email".to_string(),
                channel: ChannelKind::Email,
                channel_value: email.clone(),
                is_primary: true,
            });
        }
        if let Some(phone) = &contact.phone {
            channels.push(ChannelInput {
                channel_id: None,
                channel_key: "phone".to_string(),
                channel: ChannelKind::Phone,
                channel_value: phone.clone(),
                is_primary: contact.email.is_none(),
            });
        }
        let create = PartyCreateSpec {
            display_name: contact.name.clone(),
            party_kind: PartyKind::Organization,
            external_ref: Some(format!("legacy-contact:{}", contact.id)),
            notes: contact.notes.clone().unwrap_or_default(),
            default_payment_terms_id: None,
            credit_limit: None,
            default_currency: None,
            tax_treatment: None,
            acknowledge_duplicates: false,
            roles: vec![role],
            addresses: vec![],
            channels,
            tax_identities: vec![],
        };
        parties::insert_imported_party(tx, inv, party_id, &create, contact.is_active).await?;

        // The claim — PK on legacy_contact_id is the linearization point;
        // a racing import's party insert was a deterministic no-op.
        let won = tx
            .query_one(rowutil::stmt(
                "INSERT INTO legacy_contact_map (legacy_contact_id, entity_id, party_id, \
                 mapped_by, mapped_command_id, detail) \
                 VALUES ($1::uuid, $2::uuid, $3::uuid, 'IMPORT', $4::uuid, $5::jsonb) \
                 ON CONFLICT (legacy_contact_id) DO NOTHING \
                 RETURNING legacy_contact_id::text",
                vec![
                    contact.id.to_string().into(),
                    entity_id.to_string().into(),
                    party_id.to_string().into(),
                    inv.command_id.to_string().into(),
                    serde_json::json!({
                        "kind": contact.kind,
                        "name": contact.name,
                        "origin": "contacts.import",
                    })
                    .to_string()
                    .into(),
                ],
            ))
            .await?;
        if won.is_none() {
            continue; // a racing import claimed this contact first
        }
        mapped += 1;

        // Same-name existing parties are flagged for review — never merged.
        let normalized = normalize_name(&contact.name);
        let candidates = parties::same_name_candidates(tx, entity_id, &normalized).await?;
        let members: Vec<Uuid> = candidates.iter().map(|p| p.party_id).collect();
        if members.len() > 1 {
            flag_duplicate_suspect(tx, inv, party_id, &normalized, &members).await?;
            duplicates_flagged += 1;
        }
    }

    Ok(ImportReport {
        scanned: contacts.len() as i64,
        mapped,
        duplicates_flagged,
    })
}
