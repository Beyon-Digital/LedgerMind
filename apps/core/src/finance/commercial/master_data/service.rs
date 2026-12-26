//! The public surface of `finance::commercial::master_data` — every write
//! is a command through `uow::execute`: receipts, effects and audit rows
//! land in the same transaction as the domain rows. Read/list helpers sit
//! on `DatabaseTransaction` inside the domain modules (`parties::*`,
//! `beneficiaries::*`, `catalog::*`, `terms::*`, `account_roles::*`,
//! `contact_map::*`).
//!
//! All mutating commands require the `party:write` capability on the
//! resolved execution context — the §8.1 master-data gate.

use uuid::Uuid;

use super::error::MasterDataError;
use super::types::{
    AccountRoleSpec, BeneficiaryRevisionSpec, BeneficiarySpec, CatalogClassifySpec,
    CatalogItemSpec, CatalogLinkSpec, ContactMapSpec, ImportSpec, PartyCreateSpec, PartyMergeSpec,
    PartyUpdateSpec, TermsSpec,
};
use crate::db::DbRegistry;
use crate::finance::authorization::{capability, ResolvedExecutionContext};
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget};
use crate::finance::commands::types::{BusinessId, NewEffect, OutcomeKind};
use crate::finance::commands::uow;
use crate::finance::commands::uow::Execution;

/// Command-type vocabulary (the `command_type` on receipts).
pub const OP_PARTY_CREATE: &str = "commercial.party.create";
pub const OP_PARTY_UPDATE: &str = "commercial.party.update";
pub const OP_PARTY_MERGE: &str = "commercial.party.merge";
pub const OP_PARTY_IMPORT_ROWS: &str = "commercial.party.import_rows";
pub const OP_PARTY_BULK_UPDATE: &str = "commercial.party.bulk_update";
pub const OP_BENEFICIARY_REGISTER: &str = "commercial.beneficiary.register";
pub const OP_BENEFICIARY_REVISE: &str = "commercial.beneficiary.revise";
pub const OP_CONTACT_MAP: &str = "commercial.contact.map";
pub const OP_CONTACTS_IMPORT: &str = "commercial.contacts.import";
pub const OP_TERMS_UPSERT: &str = "commercial.terms.upsert";
pub const OP_CATALOG_UPSERT: &str = "commercial.catalog.upsert";
pub const OP_CATALOG_CLASSIFY: &str = "commercial.catalog.classify";
pub const OP_CATALOG_LINK_STOCK: &str = "commercial.catalog.link_stock";
pub const OP_ACCOUNT_ROLE_MAP: &str = "commercial.account_role.map";

const EFFECT_PARTY: &str = "PARTY";
const EFFECT_PARTY_ROLE: &str = "PARTY_ROLE";
const EFFECT_PARTY_ALIAS: &str = "PARTY_ALIAS";
const EFFECT_BENEFICIARY: &str = "BENEFICIARY";
const EFFECT_BENEFICIARY_REVISION: &str = "BENEFICIARY_REVISION";
const EFFECT_CONTACT_MAP: &str = "CONTACT_MAP";
const EFFECT_TERMS: &str = "PAYMENT_TERMS";
const EFFECT_CATALOG_ITEM: &str = "CATALOG_ITEM";
const EFFECT_CATALOG_CLASSIFICATION: &str = "CATALOG_CLASSIFICATION";
const EFFECT_ACCOUNT_ROLE_MAP: &str = "ACCOUNT_ROLE_MAPPING";
const EFFECT_WORK_ITEM: &str = "WORK_ITEM";

fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    idempotency_key: &str,
    payload: serde_json::Value,
    target: Option<CommandTarget>,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: operation.to_string(),
        contract_version: 1,
        idempotency_key: idempotency_key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target,
        payload,
        source_refs: vec![],
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    }
}

fn effect(kind: &str, key: String, book: Option<Uuid>, result_ref: Option<String>) -> NewEffect {
    NewEffect {
        effect_kind: kind.to_string(),
        effect_key: key,
        target_book_id: book,
        target: result_ref.clone(),
        request_digest: None,
        outcome: OutcomeKind::Succeeded,
        result_ref,
    }
}

fn bid(kind: &str, id: impl std::fmt::Display) -> BusinessId {
    BusinessId {
        kind: kind.to_string(),
        id: id.to_string(),
    }
}

fn opt_uuid_v(v: Option<Uuid>) -> serde_json::Value {
    v.map(|u| serde_json::Value::String(u.to_string()))
        .unwrap_or(serde_json::Value::Null)
}

/// Warnings as the wire shape clients render: a stable `code`, a sentence and,
/// for an address warning, the address it is about.
pub fn warnings_json(warnings: &[super::validate::Warning]) -> serde_json::Value {
    serde_json::Value::Array(
        warnings
            .iter()
            .map(|w| {
                serde_json::json!({
                    "code": w.code,
                    "message": w.message,
                    "address_id": w.address_id,
                    "party_ids": w.party_ids,
                })
            })
            .collect(),
    )
}

fn require_party_write(ctx: &ResolvedExecutionContext) -> Result<(), MasterDataError> {
    if !ctx.has_capability(capability::PARTY_WRITE) {
        return Err(MasterDataError::forbidden("capability:party:write"));
    }
    Ok(())
}

/// `commercial.party.create` — the counterpart anchor + initial roles and
/// attributes in one command. `idempotency_key` dedupes submissions;
/// `external_ref` (optional) is the caller business key making repeat
/// creates an adopt-instead-of-duplicate.
pub async fn create_party(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: PartyCreateSpec,
) -> Result<Execution, MasterDataError> {
    require_party_write(ctx)?;
    let acknowledge = spec.acknowledge_duplicates;
    let echo = serde_json::json!({
        "display_name": spec.display_name,
        "party_kind": spec.party_kind.as_str(),
        "external_ref": spec.external_ref,
        "roles": spec.roles.iter().map(|r| r.as_str()).collect::<Vec<_>>(),
    });
    let env = envelope(ctx, OP_PARTY_CREATE, idempotency_key, echo, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let (party, adopted) = super::parties::create(tx, &inv, &spec)
                .await
                .map_err(MasterDataError::into_command)?;
            let roles = super::parties::live_roles(tx, party.party_id)
                .await
                .map_err(MasterDataError::into_command)?;
            let mut warnings = super::parties::warnings_for(tx, party.party_id)
                .await
                .map_err(MasterDataError::into_command)?;
            if !adopted {
                warnings.extend(
                    super::parties::check_duplicates(
                        tx,
                        inv.context.entity_id(),
                        party.party_id,
                        super::parties::Touched {
                            name: true,
                            email: true,
                            tax: true,
                        },
                        acknowledge,
                    )
                    .await
                    .map_err(MasterDataError::into_command)?,
                );
            }
            let result = serde_json::json!({
                "party_id": party.party_id.to_string(),
                "adopted": adopted,
                "status": party.status.as_str(),
                "row_version": party.row_version,
                "roles": roles.iter().map(|r| r.role.as_str()).collect::<Vec<_>>(),
                "warnings": warnings_json(&warnings),
            });
            let mut effects = vec![effect(
                EFFECT_PARTY,
                format!("party:{}", party.party_id),
                None,
                Some(party.party_id.to_string()),
            )];
            for r in &roles {
                effects.push(effect(
                    EFFECT_PARTY_ROLE,
                    format!("party-role:{}", r.party_role_id),
                    None,
                    Some(r.party_role_id.to_string()),
                ));
            }
            Ok(uow::succeeded(
                result,
                vec![bid("parties", party.party_id)],
                effects,
            ))
        })
    })
    .await
    .map_err(MasterDataError::from)
}

/// `commercial.party.update` — patched attributes + role opens/closes +
/// attribute upserts under the party row lock; `expected_version` is the
/// optimistic-concurrency gate (lost update → `VERSION_CONFLICT`).
pub async fn update_party(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: PartyUpdateSpec,
) -> Result<Execution, MasterDataError> {
    require_party_write(ctx)?;
    let target = CommandTarget {
        resource_kind: "parties".to_string(),
        resource_id: spec.party_id.to_string(),
        expected_version: Some(spec.expected_version),
    };
    let acknowledge = spec.acknowledge_duplicates;
    // Only what this update touches is checked for duplicates.
    let touched = super::parties::Touched {
        name: spec.display_name.is_some(),
        email: spec
            .channels
            .iter()
            .any(|c| c.channel == super::types::ChannelKind::Email),
        tax: !spec.tax_identities.is_empty(),
    };
    let echo = serde_json::json!({
        "party_id": spec.party_id.to_string(),
        "expected_version": spec.expected_version,
        "display_name": spec.display_name,
        "status": spec.status.map(|s| s.as_str()),
        "open_roles": spec.open_roles.iter().map(|r| r.as_str()).collect::<Vec<_>>(),
        "close_roles": spec.close_roles.iter().map(|r| r.as_str()).collect::<Vec<_>>(),
    });
    let env = envelope(ctx, OP_PARTY_UPDATE, idempotency_key, echo, Some(target));
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let party = super::parties::update(tx, &inv, &spec)
                .await
                .map_err(MasterDataError::into_command)?;
            let roles = super::parties::live_roles(tx, party.party_id)
                .await
                .map_err(MasterDataError::into_command)?;
            let mut warnings = super::parties::warnings_for(tx, party.party_id)
                .await
                .map_err(MasterDataError::into_command)?;
            warnings.extend(
                super::parties::check_duplicates(
                    tx,
                    inv.context.entity_id(),
                    party.party_id,
                    touched,
                    acknowledge,
                )
                .await
                .map_err(MasterDataError::into_command)?,
            );
            let result = serde_json::json!({
                "party_id": party.party_id.to_string(),
                "status": party.status.as_str(),
                "row_version": party.row_version,
                "roles": roles.iter().map(|r| r.role.as_str()).collect::<Vec<_>>(),
                "warnings": warnings_json(&warnings),
            });
            Ok(uow::succeeded(
                result,
                vec![bid("parties", party.party_id)],
                vec![effect(
                    EFFECT_PARTY,
                    format!("party:{}", party.party_id),
                    None,
                    Some(party.party_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(MasterDataError::from)
}

/// `commercial.beneficiary.register` — the protected detail row + its
/// initial revision link. `account_display` must already be masked; the
/// raw material lives behind `secret_ref` outside this schema.
pub async fn register_beneficiary(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: BeneficiarySpec,
) -> Result<Execution, MasterDataError> {
    require_party_write(ctx)?;
    let echo = serde_json::json!({
        "party_id": spec.party_id.to_string(),
        "label": spec.label,
        "currency": spec.currency,
        "account_display": spec.account_display,
        "secret_ref": spec.secret_ref,
        "evidence_id": opt_uuid_v(spec.evidence_id),
    });
    let env = envelope(ctx, OP_BENEFICIARY_REGISTER, idempotency_key, echo, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let (detail, revision, adopted) = super::beneficiaries::register(tx, &inv, &spec)
                .await
                .map_err(MasterDataError::into_command)?;
            let result = serde_json::json!({
                "beneficiary_id": detail.beneficiary_id.to_string(),
                "beneficiary_revision_id": revision.beneficiary_revision_id.to_string(),
                "revision": revision.revision,
                "adopted": adopted,
                "status": detail.status.as_str(),
            });
            Ok(uow::succeeded(
                result,
                vec![
                    bid("beneficiary_details", detail.beneficiary_id),
                    bid("beneficiary_revisions", revision.beneficiary_revision_id),
                ],
                vec![
                    effect(
                        EFFECT_BENEFICIARY,
                        format!("beneficiary:{}", detail.beneficiary_id),
                        None,
                        Some(detail.beneficiary_id.to_string()),
                    ),
                    effect(
                        EFFECT_BENEFICIARY_REVISION,
                        format!("beneficiary-revision:{}", revision.beneficiary_revision_id),
                        None,
                        Some(revision.beneficiary_revision_id.to_string()),
                    ),
                ],
            ))
        })
    })
    .await
    .map_err(MasterDataError::from)
}

/// `commercial.beneficiary.revise` — append the next revision link under
/// the row lock and emit the approval-invalidation surface through
/// workflow: approver WorkItems resolve `beneficiary_moved`, a
/// `payment.reapproval_required` attention item lands per pending
/// approval, and `verify_binding` fail-closes stale claims
/// (`APPROVAL_STALE beneficiary_moved`). Approval rows are never edited.
pub async fn revise_beneficiary(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: BeneficiaryRevisionSpec,
) -> Result<Execution, MasterDataError> {
    require_party_write(ctx)?;
    let target = CommandTarget {
        resource_kind: "beneficiary_details".to_string(),
        resource_id: spec.beneficiary_id.to_string(),
        expected_version: Some(spec.expected_revision),
    };
    let echo = serde_json::json!({
        "beneficiary_id": spec.beneficiary_id.to_string(),
        "expected_revision": spec.expected_revision,
        "label": spec.label,
        "currency": spec.currency,
        "account_display": spec.account_display,
        "secret_ref": spec.secret_ref,
        "status": spec.status.map(|s| s.as_str()),
        "reason": spec.reason,
        "evidence_id": opt_uuid_v(spec.evidence_id),
    });
    let env = envelope(
        ctx,
        OP_BENEFICIARY_REVISE,
        idempotency_key,
        echo,
        Some(target),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let out = super::beneficiaries::revise(tx, &inv, &spec)
                .await
                .map_err(MasterDataError::into_command)?;
            let mut effects = vec![effect(
                EFFECT_BENEFICIARY,
                format!("beneficiary:{}", out.detail.beneficiary_id),
                None,
                Some(out.detail.beneficiary_id.to_string()),
            )];
            let mut business_ids = vec![bid("beneficiary_details", out.detail.beneficiary_id)];
            if let Some(rev) = &out.revision {
                business_ids.push(bid("beneficiary_revisions", rev.beneficiary_revision_id));
                effects.push(effect(
                    EFFECT_BENEFICIARY_REVISION,
                    format!("beneficiary-revision:{}", rev.beneficiary_revision_id),
                    None,
                    Some(rev.beneficiary_revision_id.to_string()),
                ));
            }
            for wid in &out.reapproval_work_item_ids {
                effects.push(effect(
                    EFFECT_WORK_ITEM,
                    format!("work-item:{wid}"),
                    None,
                    Some(wid.to_string()),
                ));
            }
            let result = serde_json::json!({
                "beneficiary_id": out.detail.beneficiary_id.to_string(),
                "revision": out.revision.as_ref().map(|r| r.revision),
                "changed": out.revision.is_some(),
                "status": out.detail.status.as_str(),
                "approvals_invalidated": out.invalidated_approval_ids.len(),
                "reapproval_work_items": out.reapproval_work_item_ids.iter()
                    .map(|w| w.to_string()).collect::<Vec<_>>(),
            });
            Ok(uow::succeeded(result, business_ids, effects))
        })
    })
    .await
    .map_err(MasterDataError::from)
}

/// `commercial.contact.map` — the explicit, append-only binding from a
/// legacy `contacts.id` to a `party_id`. Same contact + same party
/// replays (`deduplicated`); same contact + different party is
/// `IDEMPOTENCY_CONFLICT` — the binding never changes once claimed.
pub async fn map_contact(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ContactMapSpec,
) -> Result<Execution, MasterDataError> {
    require_party_write(ctx)?;
    let target = CommandTarget {
        resource_kind: "contacts".to_string(),
        resource_id: spec.legacy_contact_id.to_string(),
        expected_version: None,
    };
    let echo = serde_json::json!({
        "legacy_contact_id": spec.legacy_contact_id.to_string(),
        "party_id": spec.party_id.to_string(),
    });
    let env = envelope(ctx, OP_CONTACT_MAP, idempotency_key, echo, Some(target));
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let (map, deduplicated) = super::contact_map::map_explicit(tx, &inv, &spec)
                .await
                .map_err(MasterDataError::into_command)?;
            let result = serde_json::json!({
                "legacy_contact_id": map.legacy_contact_id.to_string(),
                "party_id": map.party_id.to_string(),
                "deduplicated": deduplicated,
                "mapped_by": map.mapped_by.as_str(),
            });
            Ok(uow::succeeded(
                result,
                vec![
                    bid("legacy_contact_map", map.legacy_contact_id),
                    bid("parties", map.party_id),
                ],
                vec![effect(
                    EFFECT_CONTACT_MAP,
                    format!("contact-map:{}", map.legacy_contact_id),
                    None,
                    Some(map.party_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(MasterDataError::from)
}

/// `commercial.contacts.import` — a bounded batch over unmapped
/// `contacts` rows under `FOR UPDATE SKIP LOCKED`. Each won claim
/// creates one party (deterministic import identity) + the role implied
/// by `contacts.kind` + channel copies; same-name existing parties are
/// flagged via `party.duplicate_suspect` WorkItem — never merged.
pub async fn import_contacts(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: ImportSpec,
) -> Result<Execution, MasterDataError> {
    require_party_write(ctx)?;
    let echo = serde_json::json!({ "limit": spec.limit });
    let env = envelope(ctx, OP_CONTACTS_IMPORT, idempotency_key, echo, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let report = super::contact_map::import_batch(tx, &inv, &spec)
                .await
                .map_err(MasterDataError::into_command)?;
            let result = serde_json::json!({
                "scanned": report.scanned,
                "mapped": report.mapped,
                "duplicates_flagged": report.duplicates_flagged,
            });
            Ok(uow::succeeded(result, vec![], vec![]))
        })
    })
    .await
    .map_err(MasterDataError::from)
}

/// `commercial.party.merge` — fold `source` into `target`: alias, union of the
/// source's roles, contact channels, addresses and tax identities onto the
/// target, source set inactive. Nothing posted is rewritten. Audited before it
/// is applied, like every command through `uow::execute`.
pub async fn merge_parties(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: PartyMergeSpec,
) -> Result<Execution, MasterDataError> {
    require_party_write(ctx)?;
    let target = CommandTarget {
        resource_kind: "parties".to_string(),
        resource_id: spec.target_party_id.to_string(),
        expected_version: Some(spec.expected_target_version),
    };
    let echo = serde_json::json!({
        "source_party_id": spec.source_party_id.to_string(),
        "target_party_id": spec.target_party_id.to_string(),
        "expected_source_version": spec.expected_source_version,
        "expected_target_version": spec.expected_target_version,
    });
    let env = envelope(ctx, OP_PARTY_MERGE, idempotency_key, echo, Some(target));
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let report = super::merge::merge(tx, &inv, &spec)
                .await
                .map_err(MasterDataError::into_command)?;
            let result = serde_json::json!({
                "source_party_id": spec.source_party_id.to_string(),
                "target_party_id": spec.target_party_id.to_string(),
                "roles_copied": report.roles_copied,
                "channels_copied": report.channels_copied,
                "addresses_copied": report.addresses_copied,
                "tax_identities_copied": report.tax_identities_copied,
                "tax_identities_conflicting": report.tax_identities_conflicting,
            });
            Ok(uow::succeeded(
                result,
                vec![
                    bid("parties", spec.target_party_id),
                    bid("parties", spec.source_party_id),
                ],
                vec![
                    effect(
                        EFFECT_PARTY,
                        format!("party:{}", spec.target_party_id),
                        None,
                        Some(spec.target_party_id.to_string()),
                    ),
                    effect(
                        EFFECT_PARTY_ALIAS,
                        format!("party-alias:{}", spec.source_party_id),
                        None,
                        Some(spec.source_party_id.to_string()),
                    ),
                ],
            ))
        })
    })
    .await
    .map_err(MasterDataError::from)
}

/// `commercial.party.import_rows` — import the rows a person confirmed after the
/// preview, all in one transaction (the file is imported whole or not at all).
/// `echo` is the request payload, so a replay with different rows under the
/// same key is a conflict, not a silent reuse.
pub async fn import_party_rows(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    echo: serde_json::Value,
    rows: Vec<super::import::CommitRow>,
) -> Result<Execution, MasterDataError> {
    require_party_write(ctx)?;
    let env = envelope(ctx, OP_PARTY_IMPORT_ROWS, idempotency_key, echo, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let report = super::import::apply(tx, &inv, &rows)
                .await
                .map_err(MasterDataError::into_command)?;
            let result = serde_json::json!({
                "created": report.created,
                "updated": report.updated,
                "unchanged": report.unchanged,
                "party_ids": report.party_ids.iter().map(|u| u.to_string()).collect::<Vec<_>>(),
            });
            let effects = report
                .party_ids
                .iter()
                .map(|id| {
                    effect(
                        EFFECT_PARTY,
                        format!("party:{id}"),
                        None,
                        Some(id.to_string()),
                    )
                })
                .collect();
            Ok(uow::succeeded(
                result,
                report
                    .party_ids
                    .iter()
                    .map(|id| bid("parties", id))
                    .collect(),
                effects,
            ))
        })
    })
    .await
    .map_err(MasterDataError::from)
}

/// `commercial.party.bulk_update` — one patch for many parties. A party whose
/// version moved, or that cannot take the change, is skipped and reported.
pub async fn bulk_update_parties(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    echo: serde_json::Value,
    targets: Vec<(Uuid, i64)>,
    patch: super::import::BulkPatch,
) -> Result<Execution, MasterDataError> {
    require_party_write(ctx)?;
    let env = envelope(ctx, OP_PARTY_BULK_UPDATE, idempotency_key, echo, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let report = super::import::bulk_update(tx, &inv, &targets, &patch)
                .await
                .map_err(MasterDataError::into_command)?;
            let result = serde_json::json!({
                "updated": report.updated.iter().map(|u| u.to_string()).collect::<Vec<_>>(),
                "skipped": report.skipped.iter().map(|(id, reason)| {
                    serde_json::json!({"party_id": id.to_string(), "reason": reason})
                }).collect::<Vec<_>>(),
            });
            let effects = report
                .updated
                .iter()
                .map(|id| {
                    effect(
                        EFFECT_PARTY,
                        format!("party:{id}"),
                        None,
                        Some(id.to_string()),
                    )
                })
                .collect();
            Ok(uow::succeeded(
                result,
                report.updated.iter().map(|id| bid("parties", id)).collect(),
                effects,
            ))
        })
    })
    .await
    .map_err(MasterDataError::from)
}

/// `commercial.catalog.link_stock` — link a catalog item to its stock item (or
/// unlink it). Audited before it is applied like every command.
pub async fn link_catalog_stock(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CatalogLinkSpec,
) -> Result<Execution, MasterDataError> {
    require_party_write(ctx)?;
    let target = CommandTarget {
        resource_kind: "catalog_items".to_string(),
        resource_id: spec.catalog_item_id.to_string(),
        expected_version: Some(spec.expected_version),
    };
    let echo = serde_json::json!({
        "catalog_item_id": spec.catalog_item_id.to_string(),
        "inv_item_id": opt_uuid_v(spec.inv_item_id),
        "expected_version": spec.expected_version,
    });
    let env = envelope(
        ctx,
        OP_CATALOG_LINK_STOCK,
        idempotency_key,
        echo,
        Some(target),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let item = super::catalog::link_stock(tx, &inv, &spec)
                .await
                .map_err(MasterDataError::into_command)?;
            let result = serde_json::json!({
                "catalog_item_id": item.catalog_item_id.to_string(),
                "inv_item_id": opt_uuid_v(item.inv_item_id),
                "row_version": item.row_version,
            });
            Ok(uow::succeeded(
                result,
                vec![bid("catalog_items", item.catalog_item_id)],
                vec![effect(
                    EFFECT_CATALOG_ITEM,
                    format!("catalog-item:{}", item.catalog_item_id),
                    None,
                    Some(item.catalog_item_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(MasterDataError::from)
}

/// `commercial.catalog.classify` — set an item's HSN/SAC code and tax category
/// together and keep who chose them (`india-tax-depth` requirement 2.4).
pub async fn classify_catalog_item(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CatalogClassifySpec,
) -> Result<Execution, MasterDataError> {
    require_party_write(ctx)?;
    let target = CommandTarget {
        resource_kind: "catalog_items".to_string(),
        resource_id: spec.catalog_item_id.to_string(),
        expected_version: Some(spec.expected_version),
    };
    let echo = serde_json::json!({
        "catalog_item_id": spec.catalog_item_id.to_string(),
        "expected_version": spec.expected_version,
        "hsn_sac": spec.hsn_sac,
        "tax_category": spec.tax_category,
        "confidence": spec.confidence,
        "rationale": spec.rationale,
    });
    let env = envelope(
        ctx,
        OP_CATALOG_CLASSIFY,
        idempotency_key,
        echo,
        Some(target),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let item = super::classification::classify(tx, &inv, &spec)
                .await
                .map_err(MasterDataError::into_command)?;
            let result = serde_json::json!({
                "catalog_item_id": item.catalog_item_id.to_string(),
                "hsn_sac": item.hsn_sac,
                "tax_category": item.tax_category,
                "row_version": item.row_version,
            });
            Ok(uow::succeeded(
                result,
                vec![bid("catalog_items", item.catalog_item_id)],
                vec![effect(
                    EFFECT_CATALOG_CLASSIFICATION,
                    format!("catalog-classification:{}", item.catalog_item_id),
                    None,
                    Some(item.catalog_item_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(MasterDataError::from)
}

/// `commercial.terms.upsert` — the per-entity payment-terms code table.
pub async fn upsert_terms(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: TermsSpec,
) -> Result<Execution, MasterDataError> {
    require_party_write(ctx)?;
    let echo = serde_json::json!({
        "code": spec.code,
        "label": spec.label,
        "due_days": spec.due_days,
        "discount_percent": spec.discount_percent,
        "discount_days": spec.discount_days,
    });
    let env = envelope(ctx, OP_TERMS_UPSERT, idempotency_key, echo, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let terms = super::terms::upsert(tx, &inv, &spec)
                .await
                .map_err(MasterDataError::into_command)?;
            let result = serde_json::json!({
                "payment_terms_id": terms.payment_terms_id.to_string(),
                "code": terms.code,
                "row_version": terms.row_version,
            });
            Ok(uow::succeeded(
                result,
                vec![bid("payment_terms", terms.payment_terms_id)],
                vec![effect(
                    EFFECT_TERMS,
                    format!("payment-terms:{}", terms.payment_terms_id),
                    None,
                    Some(terms.payment_terms_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(MasterDataError::from)
}

/// `commercial.catalog.upsert` — the item keyed by (entity, sku) plus an
/// optional unit ensure + price upsert in the same command.
pub async fn upsert_catalog_item(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: CatalogItemSpec,
) -> Result<Execution, MasterDataError> {
    require_party_write(ctx)?;
    let echo = serde_json::json!({
        "sku": spec.sku,
        "label": spec.label,
        "item_kind": spec.item_kind.as_str(),
        "uom_code": spec.uom.as_ref().map(|u| u.code.clone()),
        "hsn_sac": spec.hsn_sac,
        "tax_category": spec.tax_category,
        "price": spec.price.as_ref().map(|p| serde_json::json!({
            "price_list": p.price_list, "currency": p.currency,
            "unit_price": p.unit_price, "valid_from": p.valid_from, "valid_to": p.valid_to,
        })),
    });
    let env = envelope(ctx, OP_CATALOG_UPSERT, idempotency_key, echo, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let item = super::catalog::upsert_item(tx, &inv, &spec)
                .await
                .map_err(MasterDataError::into_command)?;
            let result = serde_json::json!({
                "catalog_item_id": item.catalog_item_id.to_string(),
                "sku": item.sku,
                "status": item.status.as_str(),
                "row_version": item.row_version,
            });
            Ok(uow::succeeded(
                result,
                vec![bid("catalog_items", item.catalog_item_id)],
                vec![effect(
                    EFFECT_CATALOG_ITEM,
                    format!("catalog-item:{}", item.catalog_item_id),
                    None,
                    Some(item.catalog_item_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(MasterDataError::from)
}

/// `commercial.account_role.map` — the explicit (book, role, currency)
/// → account binding. This is the ONLY attach point for financial
/// semantics — nothing infers AR/AP from account names.
pub async fn map_account_role(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: AccountRoleSpec,
) -> Result<Execution, MasterDataError> {
    require_party_write(ctx)?;
    let echo = serde_json::json!({
        "book_id": spec.book_id.to_string(),
        "account_role": spec.account_role.as_str(),
        "account_id": spec.account_id.to_string(),
        "currency": spec.currency,
        "priority": spec.priority,
    });
    let target = CommandTarget {
        resource_kind: "books".to_string(),
        resource_id: spec.book_id.to_string(),
        expected_version: None,
    };
    let env = envelope(
        ctx,
        OP_ACCOUNT_ROLE_MAP,
        idempotency_key,
        echo,
        Some(target),
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let map = super::account_roles::upsert(tx, &inv, &spec)
                .await
                .map_err(MasterDataError::into_command)?;
            let result = serde_json::json!({
                "account_role_mapping_id": map.account_role_mapping_id.to_string(),
                "book_id": map.book_id.to_string(),
                "account_role": map.account_role.as_str(),
                "account_id": map.account_id.to_string(),
                "currency": map.currency,
            });
            Ok(uow::succeeded(
                result,
                vec![bid("account_role_mappings", map.account_role_mapping_id)],
                vec![effect(
                    EFFECT_ACCOUNT_ROLE_MAP,
                    format!("account-role-mapping:{}", map.account_role_mapping_id),
                    Some(map.book_id),
                    Some(map.account_role_mapping_id.to_string()),
                )],
            ))
        })
    })
    .await
    .map_err(MasterDataError::from)
}
