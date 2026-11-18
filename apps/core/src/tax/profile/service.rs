use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend, QueryResult, Statement};
use serde_json::json;
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::{verify_execution_binding, ResolvedExecutionContext};
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget};
use crate::finance::commands::types::{BusinessId, HandlerOutcome, NewEffect, OutcomeKind};
use crate::finance::commands::{uow, CommandError, Execution};
use crate::tax::{compute_tax_str, TaxMode};

use super::catalog::snapshot_tx;
use super::types::{date, invalid, snapshot_digest, SaveTaxProfile, TaxPreview, TaxProfile};

pub const SAVE_OPERATION: &str = "tax.profile.save";

pub fn require_read(ctx: &ResolvedExecutionContext) -> Result<(), CommandError> {
    if !ctx.has_scope("tax:read") {
        return Err(CommandError::forbidden("scope:tax:read"));
    }
    Ok(())
}

fn row_to_profile(row: QueryResult) -> Result<TaxProfile, CommandError> {
    let payload: String = row.try_get("", "snapshot")?;
    let profile = TaxProfile {
        entity_id: row.try_get("", "entity_id")?,
        version: row.try_get("", "version")?,
        snapshot: serde_json::from_str(&payload)
            .map_err(|_| CommandError::dependency("tax_profile_snapshot_invalid"))?,
        snapshot_digest: row.try_get("", "snapshot_digest")?,
        created_at: crate::render::format_utc_isoformat(row.try_get("", "created_at")?),
        created_by: row.try_get("", "created_by")?,
    };
    if snapshot_digest(&profile.snapshot)? != profile.snapshot_digest {
        return Err(CommandError::dependency(
            "tax_profile_snapshot_digest_mismatch",
        ));
    }
    Ok(profile)
}

async fn load_profile(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    version: Option<i32>,
) -> Result<Option<TaxProfile>, CommandError> {
    if version.is_some_and(|v| v <= 0) {
        return Err(invalid("profile_version", "must be positive"));
    }
    tx.query_one(Statement::from_sql_and_values(
        DbBackend::Postgres,
        "SELECT entity_id::text AS entity_id, version, snapshot::text AS snapshot, \
         snapshot_digest, created_at, created_by::text AS created_by \
         FROM tax_profile_revisions WHERE entity_id=$1::uuid \
           AND ($2::int IS NULL OR version=$2::int) ORDER BY version DESC LIMIT 1",
        [entity_id.to_string().into(), version.into()],
    ))
    .await?
    .map(row_to_profile)
    .transpose()
}

/// Read only within the server-resolved entity and tenant snapshot.
pub async fn get_profile(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    version: Option<i32>,
) -> Result<Option<TaxProfile>, CommandError> {
    require_read(ctx)?;
    verify_execution_binding(tx, ctx).await?;
    load_profile(tx, ctx.entity_id(), version).await
}

/// Append a draft revision and its receipt/effect/audit in one tenant UoW.
/// Plugin selection is configuration only and cannot authorize a posting.
pub async fn save_profile(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: SaveTaxProfile,
) -> Result<Execution, CommandError> {
    if !ctx.has_scope("tax:write") {
        return Err(CommandError::forbidden("scope:tax:write"));
    }
    // A bundled or runtime plugin enables a registration, its accounts and
    // codes, so it needs the same capability as the registration commands.
    if spec
        .plugin_id
        .as_deref()
        .is_some_and(|p| p != super::types::CUSTOM_PLUGIN_ID)
    {
        crate::tax::commands::require_configure(ctx)?;
    }
    let payload = serde_json::to_value(&spec)
        .map_err(|_| CommandError::dependency("tax_profile_payload_invalid"))?;
    // Install any missing bundled pack in its own short transaction, so the
    // command's snapshot and registration see the same catalog every
    // tenant sees (the save itself runs inside the unit of work).
    let target = crate::finance::authorization::open_routing_target(registry, ctx.route())
        .await
        .map_err(|e| CommandError::dependency(e.to_string()))?;
    crate::tax::store::ensure_bundled(registry, target).await?;
    let env = CommandEnvelope {
        command_type: SAVE_OPERATION.into(),
        contract_version: 1,
        idempotency_key: idempotency_key.into(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target: Some(CommandTarget {
            resource_kind: "tax_profile".into(),
            resource_id: ctx.entity_id().to_string(),
            expected_version: Some(i64::from(spec.expected_version)),
        }),
        payload,
        source_refs: vec![],
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    };
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            // Build after the UoW replay check: a retry must return the
            // recorded receipt even if a newer binary bundles newer rules.
            let entity_id = inv.context.entity_id();
            let captured = snapshot_tx(tx, entity_id, &spec).await?;
            let anchor = tx
                .query_one(Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT entity_id FROM legal_entity_profile \
                 WHERE entity_id=$1::uuid FOR UPDATE",
                    [entity_id.to_string().into()],
                ))
                .await?;
            if anchor.is_none() {
                return Err(CommandError::not_found("legal_entity_profile", entity_id));
            }
            let before = load_profile(tx, entity_id, None).await?;
            let current_version = before.as_ref().map_or(0, |p| p.version);
            if current_version != spec.expected_version {
                return Err(CommandError::version_conflict("tax_profile", entity_id));
            }
            let version = current_version
                .checked_add(1)
                .ok_or_else(|| invalid("expected_version", "revision limit reached"))?;
            let digest = snapshot_digest(&captured)?;
            let snapshot_json = serde_json::to_string(&captured)
                .map_err(|_| CommandError::dependency("tax_profile_snapshot_invalid"))?;
            tx.execute(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "INSERT INTO tax_profile_revisions \
                 (entity_id, version, snapshot, snapshot_digest, created_by, command_id) \
                 VALUES ($1::uuid,$2,$3::jsonb,$4,$5::uuid,$6::uuid)",
                [
                    entity_id.to_string().into(),
                    version.into(),
                    snapshot_json.into(),
                    digest.clone().into(),
                    inv.context.principal().id().to_string().into(),
                    inv.command_id.to_string().into(),
                ],
            ))
            .await?;
            let after = load_profile(tx, entity_id, Some(version))
                .await?
                .ok_or_else(|| CommandError::dependency("tax_profile_insert_missing"))?;
            // One setup path: a bundled or runtime plugin also enables its
            // registration and codes, in this same transaction. Custom rules
            // stay a captured draft calculation.
            let registration = match (&captured.plugin_id, spec.plugin_id.as_deref()) {
                (Some(pack_id), Some(plugin)) if plugin != super::types::CUSTOM_PLUGIN_ID => {
                    Some(
                        crate::tax::registrations::enable_tx(
                            tx,
                            &inv.context.tenant_id().to_string(),
                            entity_id,
                            &crate::tax::EnableRequest {
                                pack_id: pack_id.clone(),
                                jurisdiction: captured.jurisdiction.clone(),
                                registration_number: spec
                                    .registration_number
                                    .clone()
                                    .unwrap_or_default(),
                                account_map: spec.account_map.clone(),
                            },
                            crate::tax::EnableMode::Ensure,
                        )
                        .await?,
                    )
                }
                _ => None,
            };
            let result_ref = format!("tax-profile:{entity_id}@{version}");
            Ok(HandlerOutcome {
                outcome: OutcomeKind::Succeeded,
                result: json!({"profile": after, "registration": registration}),
                error_code: None,
                error_reason: None,
                business_ids: vec![BusinessId {
                    kind: "tax_profile".into(),
                    id: result_ref.clone(),
                }],
                effects: vec![NewEffect {
                    effect_kind: "TAX_PROFILE_DRAFT".into(),
                    effect_key: format!("tax-profile:{version}"),
                    target_book_id: None,
                    target: Some(result_ref.clone()),
                    request_digest: Some(digest.clone()),
                    outcome: OutcomeKind::Succeeded,
                    result_ref: Some(result_ref),
                }],
                state_before_digest: before.map(|p| p.snapshot_digest),
                state_after_digest: Some(digest),
                audit_detail: Some(json!({
                    "profile_version": version,
                    "status":"DRAFT",
                    "registration": registration.as_ref().map(|r| json!({
                        "id": r.registration.id,
                        "pack_id": r.registration.pack_id,
                        "pack_version": r.registration.pack_version,
                        "jurisdiction": r.registration.jurisdiction,
                        "action": r.action,
                        "codes": r.codes,
                        "accounts_created": r.accounts_created,
                    })),
                })),
            })
        })
    })
    .await
}

pub fn preview_snapshot(
    profile: &TaxProfile,
    code_name: &str,
    amount: &str,
    document_date: &str,
    mode: Option<&str>,
) -> Result<TaxPreview, CommandError> {
    date("document_date", document_date)?;
    let captured = &profile.snapshot;
    if captured.calculator_version != super::types::CALCULATOR_VERSION {
        return Err(CommandError::feature_unavailable(
            "tax_calculator_version_unavailable",
        ));
    }
    if document_date < captured.period_start.as_str()
        || document_date > captured.period_end.as_str()
    {
        return Err(invalid("document_date", "outside the profile period"));
    }
    let code = captured
        .codes
        .iter()
        .find(|c| c.code == code_name)
        .ok_or_else(|| CommandError::not_found("tax_profile_code", code_name))?;
    if !code.is_active
        || code
            .effective_from
            .as_deref()
            .is_some_and(|d| document_date < d)
        || code
            .effective_to
            .as_deref()
            .is_some_and(|d| document_date > d)
    {
        return Err(invalid(
            "document_date",
            "outside the rule effective period",
        ));
    }
    let mode = match mode {
        None => None,
        Some("EXCLUSIVE") => Some(TaxMode::Exclusive),
        Some("INCLUSIVE") => Some(TaxMode::Inclusive),
        _ => return Err(invalid("mode", "expected EXCLUSIVE or INCLUSIVE")),
    };
    let calculation =
        compute_tax_str(amount, code, mode).map_err(|e| invalid("amount", &e.to_string()))?;
    Ok(TaxPreview {
        entity_id: profile.entity_id.clone(),
        profile_version: profile.version,
        snapshot_digest: profile.snapshot_digest.clone(),
        plugin_id: captured.plugin_id.clone(),
        plugin_version: captured.plugin_version.clone(),
        calculator_version: captured.calculator_version.clone(),
        document_date: document_date.into(),
        status: "DRAFT",
        requires_review: true,
        source_refs: captured.source_refs.clone(),
        calculation,
    })
}

pub async fn preview(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    version: i32,
    code: &str,
    amount: &str,
    document_date: &str,
    mode: Option<&str>,
) -> Result<TaxPreview, CommandError> {
    let profile = get_profile(tx, ctx, Some(version))
        .await?
        .ok_or_else(|| CommandError::not_found("tax_profile", version))?;
    preview_snapshot(&profile, code, amount, document_date, mode)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> TaxProfile {
        let input = serde_json::from_value(json!({
            "country":"GB", "entity_kind":"COMPANY", "period_start":"2026-01-01", "period_end":"2026-12-31",
            "plugin_id":"custom-rules", "plugin_version":"1", "expected_version":0,
            "source_refs":["test-fixture:percentage-only"],
            "custom_codes":[{"code":"EXAMPLE", "name":"Test fixture only", "jurisdiction":"GB", "inclusive":false,
                "effective_from":"2026-02-01", "effective_to":"2026-11-30",
                "components":[{"name":"Example", "rate":"7.125", "account_number":"2100"}]}]
        })).unwrap();
        let captured = snapshot(&input).unwrap();
        TaxProfile {
            entity_id: Uuid::nil().to_string(),
            version: 1,
            snapshot_digest: snapshot_digest(&captured).unwrap(),
            snapshot: captured,
            created_at: "2026-01-01T00:00:00+00:00".into(),
            created_by: Uuid::nil().to_string(),
        }
    }

    #[test]
    fn draft_preview_is_exact_reproducible_and_bound_to_its_saved_revision() {
        let profile = fixture();
        let first = preview_snapshot(&profile, "EXAMPLE", "100.0000", "2026-06-01", None).unwrap();
        let second = preview_snapshot(&profile, "EXAMPLE", "100.0000", "2026-06-01", None).unwrap();
        assert_eq!(first.calculation.tax_amount, "7.1250");
        assert_eq!(first.calculation.gross_amount, "107.1250");
        assert_eq!(
            serde_json::to_value(first).unwrap(),
            serde_json::to_value(second).unwrap()
        );
        let inclusive = preview_snapshot(
            &profile,
            "EXAMPLE",
            "107.1250",
            "2026-06-01",
            Some("INCLUSIVE"),
        )
        .unwrap();
        assert_eq!(inclusive.calculation.base_amount, "100.0000");
        assert_eq!(inclusive.profile_version, 1);
        assert!(inclusive.requires_review);
        assert_eq!(inclusive.status, "DRAFT");
    }

    #[test]
    fn draft_preview_rejects_wrong_period_rule_and_calculator_version() {
        let mut profile = fixture();
        assert!(preview_snapshot(&profile, "EXAMPLE", "100", "2027-01-01", None).is_err());
        assert!(preview_snapshot(&profile, "EXAMPLE", "100", "2026-01-15", None).is_err());
        assert!(preview_snapshot(&profile, "OTHER", "100", "2026-06-01", None).is_err());
        assert!(preview_snapshot(&profile, "EXAMPLE", "NaN", "2026-06-01", None).is_err());
        profile.snapshot.calculator_version = "unavailable".into();
        assert_eq!(
            preview_snapshot(&profile, "EXAMPLE", "100", "2026-06-01", None)
                .unwrap_err()
                .code(),
            "FEATURE_UNAVAILABLE"
        );
    }
}
