//! Tenant tax registrations — the service half of the tax-pack system.
//!
//! A *registration* binds a bundled [`PackDescriptor`] to one jurisdiction for
//! one tenant: enabling it upserts the role accounts (through the audited
//! `ACCOUNT_UPSERT` path), materializes the pack's code templates into
//! ordinary `tax_codes` rows stamped with `pack_id`/`pack_version`/
//! `registration_id`, and records the registration row. Disabling soft-off's
//! both the registration and its codes; postings keep their attribution.
//!
//! `resolve` is the read-side companion: given a supply context it asks the
//! pack's [`TaxProvider`](crate::tax::provider::TaxProvider) which of the
//! tenant's materialized codes apply — declarative `applies_when` matching by
//! default, code overrides where a jurisdiction needs real logic (IN
//! intra/inter-state).

use std::collections::{HashMap, HashSet};

use sea_orm::{ConnectionTrait, DbBackend, Statement};
use serde::{Deserialize, Serialize};

use crate::auth::TenantContext;
use crate::db::{self, DbRegistry};
use crate::tax::pack::{
    into_code_with_provenance, materialize, PackDescriptor,
};
use crate::tax::provider::{self, ResolveContext, ResolvedCode};
use crate::tax::service::{db_err, scoped, validate_tax_code};
use crate::tax::types::TaxDirection;
use crate::tax::TaxError;

/// Serializable catalog view of one bundled pack.
#[derive(Debug, Clone, Serialize)]
pub struct PackView {
    pub pack_id: String,
    pub version: String,
    pub display_name: String,
    /// Tier-B provider id when the pack ships one (`in-gst`).
    pub provider: Option<String>,
    pub registration_label: String,
    pub registration_hint: Option<String>,
    pub notes: Option<String>,
    /// Rates are statewide/base approximations (US pack) — surface to users.
    pub approximate: bool,
    /// Role → suggested account the pack needs at enable time.
    pub account_roles: Vec<crate::tax::pack::AccountRole>,
    pub jurisdictions: Vec<JurisdictionView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct JurisdictionView {
    pub id: String,
    pub name: String,
    /// Templates in the descriptor (including out-of-window ones).
    pub code_count: usize,
    /// Codes that would materialize for today's date.
    pub codes: Vec<String>,
}

/// A persisted `tenant_tax_registrations` row.
#[derive(Debug, Clone, Serialize)]
pub struct TaxRegistration {
    pub id: String,
    pub pack_id: String,
    pub pack_version: String,
    pub jurisdiction: String,
    pub registration_number: String,
    /// role → account_number chosen at enable time.
    pub account_map: HashMap<String, String>,
    pub is_active: bool,
    pub enabled_at: String,
    pub disabled_at: Option<String>,
    /// Set by `upgrade` — the descriptor version previously materialized.
    pub upgraded_from_version: Option<String>,
    /// `pack_version` differs from the bundled descriptor's — an upgrade is
    /// available.
    pub update_available: bool,
}

/// `POST /tax/registrations` body.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnableRequest {
    pub pack_id: String,
    /// Jurisdiction id within the pack (`DE`, `US-CA`, …).
    pub jurisdiction: String,
    #[serde(default)]
    pub registration_number: String,
    /// Optional role → account_number overrides; unmapped roles fall back to
    /// the pack's suggested account number.
    #[serde(default)]
    pub account_map: HashMap<String, String>,
}

/// `GET /tax/resolve` params — everything optional; absent `registration_id`
/// resolves across every active registration.
#[derive(Debug, Clone, Default)]
pub struct ResolveRequest {
    pub registration_id: Option<String>,
    pub jurisdiction: Option<String>,
    pub counterparty_country: Option<String>,
    pub counterparty_region: Option<String>,
    /// Override for the workspace's region (IN state, …) — the workspace only
    /// stores a country.
    pub home_region: Option<String>,
    pub document_date: Option<String>,
    /// `OUTPUT` | `INPUT`.
    pub direction: Option<String>,
}

/// One resolve response row — a suggested code plus its registration.
#[derive(Debug, Clone, Serialize)]
pub struct ResolveRow {
    pub registration_id: String,
    pub pack_id: String,
    #[serde(flatten)]
    pub code: ResolvedCode,
}

fn pack_view(d: &PackDescriptor) -> PackView {
    PackView {
        pack_id: d.pack_id.clone(),
        version: d.version.clone(),
        display_name: d.display_name.clone(),
        provider: d.provider.clone(),
        registration_label: d.registration_label.clone(),
        registration_hint: d.registration_hint.clone(),
        notes: d.notes.clone(),
        approximate: d.approximate,
        account_roles: d.account_roles.clone(),
        jurisdictions: d
            .jurisdictions
            .iter()
            .map(|j| JurisdictionView {
                id: j.id.clone(),
                name: j.name.clone(),
                code_count: j.codes.len(),
                codes: j
                    .codes
                    .iter()
                    .map(|c| c.code.replace("{j}", &j.id))
                    .collect(),
            })
            .collect(),
    }
}

/// The bundled pack catalog — no DB access needed.
pub fn list_packs() -> Vec<PackView> {
    provider::providers()
        .iter()
        .map(|p| pack_view(p.descriptor()))
        .collect()
}

fn row_to_registration(row: &sea_orm::QueryResult) -> Result<TaxRegistration, TaxError> {
    macro_rules! get {
        ($k:literal) => {
            row.try_get("", $k).map_err(db::routing::db_err)
        };
    }
    let pack_id: String = get!("pack_id")?;
    let pack_version: String = get!("pack_version")?;
    let map_json: String = get!("account_map")?;
    let enabled_at: chrono::DateTime<chrono::Utc> = get!("enabled_at")?;
    let disabled_at: Option<chrono::DateTime<chrono::Utc>> = get!("disabled_at")?;
    let current_version = provider::provider(&pack_id)
        .map(|p| p.descriptor().version.clone())
        .unwrap_or_default();
    Ok(TaxRegistration {
        id: get!("id")?,
        pack_id,
        pack_version: pack_version.clone(),
        jurisdiction: get!("jurisdiction")?,
        registration_number: get!("registration_number")?,
        account_map: serde_json::from_str(&map_json).map_err(|e| {
            TaxError::Persistence(crate::errors::PersistenceError::Storage(format!(
                "registration account_map json: {e}"
            )))
        })?,
        is_active: get!("is_active")?,
        enabled_at: crate::render::format_utc_isoformat(enabled_at),
        disabled_at: disabled_at.map(crate::render::format_utc_isoformat),
        upgraded_from_version: get!("upgraded_from_version")?,
        update_available: !current_version.is_empty() && current_version != pack_version,
    })
}

const REGISTRATION_SELECT: &str = "SELECT id::text AS id, pack_id, pack_version, \
    jurisdiction, registration_number, account_map::text AS account_map, \
    is_active, enabled_at, disabled_at, upgraded_from_version \
    FROM tenant_tax_registrations";

/// List registrations — active first, then by enable order.
pub async fn list_registrations(
    registry: &DbRegistry,
    ctx: &TenantContext,
    include_inactive: bool,
) -> Result<Vec<TaxRegistration>, TaxError> {
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let sql = if include_inactive {
                format!("{REGISTRATION_SELECT} ORDER BY is_active DESC, pack_id, jurisdiction")
            } else {
                format!("{REGISTRATION_SELECT} WHERE is_active ORDER BY pack_id, jurisdiction")
            };
            let rows = tx
                .query_all(Statement::from_string(DbBackend::Postgres, sql))
                .await
                .map_err(db_err)?;
            rows.iter().map(row_to_registration).collect()
        })
    })
    .await
}

async fn get_registration(
    registry: &DbRegistry,
    ctx: &TenantContext,
    id: &str,
) -> Result<TaxRegistration, TaxError> {
    uuid::Uuid::parse_str(id.trim())
        .map_err(|_| TaxError::validation("id", "not a uuid"))?;
    let id = id.trim().to_string();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = tx
                .query_one(Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!("{REGISTRATION_SELECT} WHERE id = $1::uuid"),
                    [id.clone().into()],
                ))
                .await
                .map_err(db_err)?
                .ok_or_else(|| TaxError::NotFound(format!("registration '{id}' not found")))?;
            row_to_registration(&row)
        })
    })
    .await
}

/// Upsert the pack's role accounts through the audited `ACCOUNT_UPSERT`
/// path, then return the effective role → account_number map.
async fn ensure_role_accounts(
    registry: &DbRegistry,
    ctx: &TenantContext,
    pack: &PackDescriptor,
    account_map: &HashMap<String, String>,
) -> Result<HashMap<String, String>, TaxError> {
    let mut resolved = HashMap::new();
    for role in &pack.account_roles {
        let number = account_map
            .get(&role.role)
            .cloned()
            .unwrap_or_else(|| role.suggested_number.clone());
        crate::accounting::upsert_account(
            registry,
            ctx,
            &crate::accounting::AccountSpec {
                account_number: number.clone(),
                account_name: role.suggested_name.clone(),
                account_type: role.account_type.clone(),
                is_active: Some(true),
            },
        )
        .await
        .map_err(|e| {
            TaxError::validation(
                "account_map",
                format!("role {} → account '{number}': {e}", role.role),
            )
        })?;
        resolved.insert(role.role.clone(), number);
    }
    Ok(resolved)
}

/// Insert-or-refresh one materialized code inside the registration txn.
/// Conflicts: a row for the same code owned by ANOTHER registration or
/// hand-authored aborts the enable (409).
async fn upsert_materialized_code(
    tx: &sea_orm::DatabaseTransaction,
    code: &crate::tax::TaxCode,
) -> Result<(), TaxError> {
    let existing = tx
        .query_one(Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT pack_id, registration_id::text AS registration_id \
             FROM tax_codes WHERE code = $1::varchar",
            [code.code.clone().into()],
        ))
        .await
        .map_err(db_err)?;
    let components_json = serde_json::to_string(&code.components).map_err(|e| {
        TaxError::Persistence(crate::errors::PersistenceError::Storage(format!(
            "components: {e}"
        )))
    })?;
    match existing {
        None => {
            tx.execute(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "INSERT INTO tax_codes \
                 (code, name, jurisdiction, inclusive, components, is_active, \
                  pack_id, pack_version, registration_id) \
                 VALUES ($1::varchar, $2::varchar, $3::varchar, $4, $5::jsonb, TRUE, \
                         $6::varchar, $7::varchar, $8::uuid)",
                [
                    code.code.clone().into(),
                    code.name.clone().into(),
                    code.jurisdiction.clone().into(),
                    code.inclusive.into(),
                    components_json.into(),
                    code.pack_id.clone().into(),
                    code.pack_version.clone().into(),
                    code.registration_id.clone().into(),
                ],
            ))
            .await
            .map_err(db_err)?;
        }
        Some(row) => {
            let row_pack: Option<String> = row.try_get("", "pack_id").map_err(db_err)?;
            let row_reg: Option<String> =
                row.try_get("", "registration_id").map_err(db_err)?;
            let owned = row_reg.as_deref() == code.registration_id.as_deref()
                || (row_pack.is_some() && row_pack == code.pack_id);
            if !owned {
                return Err(TaxError::Conflict(format!(
                    "tax code '{}' already exists and is not owned by this pack",
                    code.code
                )));
            }
            tx.execute(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "UPDATE tax_codes SET name=$2::varchar, jurisdiction=$3::varchar, \
                    inclusive=$4, components=$5::jsonb, is_active=TRUE, \
                    pack_id=$6::varchar, pack_version=$7::varchar, \
                    registration_id=$8::uuid, updated_at=NOW() \
                 WHERE code=$1::varchar",
                [
                    code.code.clone().into(),
                    code.name.clone().into(),
                    code.jurisdiction.clone().into(),
                    code.inclusive.into(),
                    components_json.into(),
                    code.pack_id.clone().into(),
                    code.pack_version.clone().into(),
                    code.registration_id.clone().into(),
                ],
            ))
            .await
            .map_err(db_err)?;
        }
    }
    Ok(())
}

/// Enable a pack for a jurisdiction: upsert role accounts, insert the
/// registration row, materialize every code template. Re-enabling a disabled
/// (pack_id, jurisdiction) pair refreshes codes to the current version.
pub async fn enable_registration(
    registry: &DbRegistry,
    ctx: &TenantContext,
    req: &EnableRequest,
) -> Result<TaxRegistration, TaxError> {
    let provider = provider::provider(&req.pack_id).ok_or_else(|| {
        TaxError::validation("pack_id", format!("unknown pack '{}'", req.pack_id))
    })?;
    let pack = provider.descriptor();
    if pack.jurisdiction(&req.jurisdiction).is_none() {
        return Err(TaxError::validation(
            "jurisdiction",
            format!(
                "pack '{}' has no jurisdiction '{}'",
                req.pack_id, req.jurisdiction
            ),
        ));
    }
    if req.registration_number.chars().count() > 63 {
        return Err(TaxError::validation(
            "registration_number",
            "must be at most 63 characters",
        ));
    }
    let declared: HashSet<&str> = pack.account_roles.iter().map(|r| r.role.as_str()).collect();
    for k in req.account_map.keys() {
        if !declared.contains(k.as_str()) {
            return Err(TaxError::validation(
                "account_map",
                format!("'{k}' is not a role declared by pack '{}'", req.pack_id),
            ));
        }
    }

    let account_map = ensure_role_accounts(registry, ctx, pack, &req.account_map).await?;
    let specs = materialize(pack, &req.jurisdiction, &account_map, None)
        .map_err(|e| TaxError::validation("jurisdiction", e.to_string()))?;

    let pack_id = req.pack_id.clone();
    let jurisdiction = req.jurisdiction.clone();
    let registration_number = req.registration_number.trim().to_string();
    let pack_version = pack.version.clone();
    let map_json = serde_json::to_string(&account_map).map_err(|e| {
        TaxError::Persistence(crate::errors::PersistenceError::Storage(format!(
            "account_map: {e}"
        )))
    })?;

    let reg_id = scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            // Existing registration for the same (pack, jurisdiction)?
            let existing = tx
                .query_one(Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT id::text AS id, is_active FROM tenant_tax_registrations \
                     WHERE pack_id=$1::varchar AND jurisdiction=$2::varchar FOR UPDATE",
                    [pack_id.clone().into(), jurisdiction.clone().into()],
                ))
                .await
                .map_err(db_err)?;
            let reg_id: String = match existing {
                Some(row) => {
                    let id: String = row.try_get("", "id").map_err(db_err)?;
                    let active: bool = row.try_get("", "is_active").map_err(db_err)?;
                    if active {
                        return Err(TaxError::Conflict(format!(
                            "pack '{pack_id}' is already enabled for '{jurisdiction}'"
                        )));
                    }
                    tx.execute(Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        "UPDATE tenant_tax_registrations SET is_active=TRUE, \
                            disabled_at=NULL, pack_version=$2::varchar, \
                            registration_number=$3::varchar, account_map=$4::jsonb, \
                            updated_at=NOW() WHERE id=$1::uuid",
                        [
                            id.clone().into(),
                            pack_version.clone().into(),
                            registration_number.clone().into(),
                            map_json.clone().into(),
                        ],
                    ))
                    .await
                    .map_err(db_err)?;
                    id
                }
                None => {
                    let row = tx
                        .query_one(Statement::from_sql_and_values(
                            DbBackend::Postgres,
                            "INSERT INTO tenant_tax_registrations \
                             (pack_id, pack_version, jurisdiction, registration_number, account_map) \
                             VALUES ($1::varchar, $2::varchar, $3::varchar, $4::varchar, $5::jsonb) \
                             RETURNING id::text AS id",
                            [
                                pack_id.clone().into(),
                                pack_version.clone().into(),
                                jurisdiction.clone().into(),
                                registration_number.clone().into(),
                                map_json.clone().into(),
                            ],
                        ))
                        .await
                        .map_err(db_err)?
                        .ok_or_else(|| {
                            TaxError::Persistence(crate::errors::PersistenceError::Storage(
                                "registration insert returned no id".into(),
                            ))
                        })?;
                    row.try_get("", "id").map_err(db_err)?
                }
            };
            for spec in &specs {
                let code = into_code_with_provenance(
                    spec.clone(),
                    &pack_id,
                    &pack_version,
                    Some(reg_id.clone()),
                );
                validate_tax_code(&code)?;
                upsert_materialized_code(tx, &code).await?;
            }
            Ok(reg_id)
        })
    })
    .await?;

    get_registration(registry, ctx, &reg_id).await
}

/// Disable a registration and deactivate the codes it owns.
pub async fn disable_registration(
    registry: &DbRegistry,
    ctx: &TenantContext,
    id: &str,
) -> Result<TaxRegistration, TaxError> {
    let reg = get_registration(registry, ctx, id).await?;
    if !reg.is_active {
        return Ok(reg);
    }
    scoped(registry, ctx, move |tx| {
        let reg_id = reg.id.clone();
        Box::pin(async move {
            tx.execute(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "UPDATE tenant_tax_registrations SET is_active=FALSE, \
                    disabled_at=NOW(), updated_at=NOW() WHERE id=$1::uuid",
                [reg_id.clone().into()],
            ))
            .await
            .map_err(db_err)?;
            tx.execute(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "UPDATE tax_codes SET is_active=FALSE, updated_at=NOW() \
                 WHERE registration_id=$1::uuid",
                [reg_id.clone().into()],
            ))
            .await
            .map_err(db_err)?;
            Ok(())
        })
    })
    .await?;
    get_registration(registry, ctx, id).await
}

/// Re-materialize a registration's codes from the current bundled descriptor.
/// Codes dropped by the newer descriptor are deactivated, not deleted.
pub async fn upgrade_registration(
    registry: &DbRegistry,
    ctx: &TenantContext,
    id: &str,
) -> Result<TaxRegistration, TaxError> {
    let reg = get_registration(registry, ctx, id).await?;
    let provider = provider::provider(&reg.pack_id).ok_or_else(|| {
        TaxError::NotFound(format!("pack '{}' is no longer bundled", reg.pack_id))
    })?;
    let pack = provider.descriptor();
    if !reg.is_active {
        return Err(TaxError::validation(
            "id",
            "registration is disabled — re-enable it instead",
        ));
    }
    if reg.pack_version == pack.version {
        return Err(TaxError::Conflict(format!(
            "registration is already at pack version {}",
            pack.version
        )));
    }
    let specs = materialize(pack, &reg.jurisdiction, &reg.account_map, None)
        .map_err(|e| TaxError::validation("jurisdiction", e.to_string()))?;
    let new_version = pack.version.clone();
    let keep: Vec<String> = specs.iter().map(|s| {
        s.code.replace("{j}", &reg.jurisdiction)
    }).collect();
    let keep_json = serde_json::to_string(&keep).unwrap_or_else(|_| "[]".to_string());
    let old_version = reg.pack_version.clone();
    scoped(registry, ctx, move |tx| {
        let reg_id = reg.id.clone();
        let pack_id = reg.pack_id.clone();
        Box::pin(async move {
            for spec in &specs {
                let code = into_code_with_provenance(
                    spec.clone(),
                    &pack_id,
                    &new_version,
                    Some(reg_id.clone()),
                );
                validate_tax_code(&code)?;
                upsert_materialized_code(tx, &code).await?;
            }
            // Retire codes the new descriptor no longer ships.
            tx.execute(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "UPDATE tax_codes SET is_active=FALSE, updated_at=NOW() \
                 WHERE registration_id=$1::uuid \
                   AND NOT (code = ANY(SELECT jsonb_array_elements_text($2::jsonb)))",
                [reg_id.clone().into(), keep_json.into()],
            ))
            .await
            .map_err(db_err)?;
            tx.execute(Statement::from_sql_and_values(
                DbBackend::Postgres,
                "UPDATE tenant_tax_registrations SET pack_version=$2::varchar, \
                    upgraded_from_version=$3::varchar, updated_at=NOW() \
                 WHERE id=$1::uuid",
                [reg_id.clone().into(), new_version.clone().into(), old_version.clone().into()],
            ))
            .await
            .map_err(db_err)?;
            Ok(())
        })
    })
    .await?;
    get_registration(registry, ctx, id).await
}

/// The workspace's home country (`workspace_preferences.country`) — `None`
/// when preferences were never saved.
async fn home_country(
    registry: &DbRegistry,
    ctx: &TenantContext,
) -> Result<Option<String>, TaxError> {
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = tx
                .query_one(Statement::from_string(
                    DbBackend::Postgres,
                    "SELECT country FROM workspace_preferences WHERE singleton=TRUE"
                        .to_string(),
                ))
                .await
                .map_err(db_err)?;
            Ok(row
                .and_then(|r| r.try_get::<String>("", "country").ok()))
        })
    })
    .await
}

/// Resolve which of the tenant's materialized codes apply to a supply —
/// asks each active registration's provider. `registration_id`/`jurisdiction`
/// narrow the set; both absent ⇒ all active registrations answer.
pub async fn resolve_tax(
    registry: &DbRegistry,
    ctx: &TenantContext,
    req: &ResolveRequest,
) -> Result<Vec<ResolveRow>, TaxError> {
    let direction = match &req.direction {
        None => None,
        Some(d) => Some(
            TaxDirection::parse(d).ok_or_else(|| {
                TaxError::validation("direction", format!("'{d}' is not OUTPUT|INPUT"))
            })?,
        ),
    };
    if let Some(d) = &req.document_date {
        crate::accounting::reports::parse_date_bound(d, false)
            .map_err(|e| TaxError::validation("document_date", e))?;
    }
    let home = home_country(registry, ctx).await?;
    let regs = list_registrations(registry, ctx, false).await?;
    let selected: Vec<&TaxRegistration> = regs
        .iter()
        .filter(|r| {
            req.registration_id
                .as_deref()
                .map(|id| id == r.id)
                .unwrap_or(true)
                && req
                    .jurisdiction
                    .as_deref()
                    .map(|j| j == r.jurisdiction)
                    .unwrap_or(true)
        })
        .collect();
    if let (Some(id), true) = (&req.registration_id, selected.is_empty()) {
        return Err(TaxError::NotFound(format!(
            "no active registration '{id}'"
        )));
    }

    // Active materialized codes — suggestions are filtered to these.
    let active_codes: HashSet<String> = {
        let codes = crate::tax::list_tax_codes(registry, ctx, false).await?;
        codes.into_iter().map(|c| c.code).collect()
    };

    let mut out = Vec::new();
    for reg in selected {
        let Some(prov) = provider::provider(&reg.pack_id) else {
            continue;
        };
        let rctx = ResolveContext {
            home_country: home.clone(),
            home_region: req.home_region.clone(),
            counterparty_country: req.counterparty_country.clone(),
            counterparty_region: req.counterparty_region.clone(),
            direction,
            document_date: req.document_date.clone(),
        };
        for mut code in prov.resolve(&reg.jurisdiction, &rctx) {
            code.available = active_codes.contains(&code.code);
            out.push(ResolveRow {
                registration_id: reg.id.clone(),
                pack_id: reg.pack_id.clone(),
                code,
            });
        }
    }
    Ok(out)
}
