//! Tenant tax registrations — the service half of the tax-pack system.
//!
//! A *registration* binds a bundled [`PackDescriptor`] to one jurisdiction for
//! one tenant: enabling it upserts the role accounts (through the
//! provisioning chart insert — `accounting::insert_chart_account_scoped`),
//! materializes the pack's code templates into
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

use sea_orm::{DbBackend, Statement};
use serde::{Deserialize, Serialize};

use crate::auth::TenantContext;
use crate::db::{self, DbRegistry};
use crate::tax::pack::{into_code_with_provenance, materialize, PackDescriptor};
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

fn pack_view(d: &PackDescriptor, today: &str) -> PackView {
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
                    .filter(|c| crate::tax::pack::template_effective_on(c, today))
                    .map(|c| c.code.replace("{j}", &j.id))
                    .collect(),
            })
            .collect(),
    }
}

/// The bundled pack catalog — no DB access needed. Descriptors are static
/// (the provider registry is `OnceLock`-cached), but the effective-window
/// filter moves with the date, so the view is rebuilt per call.
pub fn list_packs() -> Vec<PackView> {
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    provider::providers()
        .iter()
        .map(|p| pack_view(p.descriptor(), &today))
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
            let rows =
                crate::db::observe::query_all(tx, Statement::from_string(DbBackend::Postgres, sql))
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
    uuid::Uuid::parse_str(id.trim()).map_err(|_| TaxError::validation("id", "not a uuid"))?;
    let id = id.trim().to_string();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    format!("{REGISTRATION_SELECT} WHERE id = $1::uuid"),
                    [id.clone().into()],
                ),
            )
            .await
            .map_err(db_err)?
            .ok_or_else(|| TaxError::NotFound(format!("registration '{id}' not found")))?;
            row_to_registration(&row)
        })
    })
    .await
}

/// Pure role → account_number resolution: an override wins, otherwise the
/// pack's `suggested_number`.
fn resolve_account_map(
    pack: &PackDescriptor,
    overrides: &HashMap<String, String>,
) -> HashMap<String, String> {
    pack.account_roles
        .iter()
        .map(|role| {
            (
                role.role.clone(),
                overrides
                    .get(&role.role)
                    .cloned()
                    .unwrap_or_else(|| role.suggested_number.clone()),
            )
        })
        .collect()
}

/// Create only the MISSING role accounts through the provisioning chart
/// insert (`accounting::insert_chart_account_scoped` — the account-master
/// write that survives the `ACCOUNT_UPSERT` commit's retirement; HC11). An
/// existing account keeps the tenant's name, type, and activity — the
/// enable merely references it, after checking its `account_type` is
/// compatible with the role's declared type.
///
/// All resolved numbers are fetched in ONE bulk query — not per role.
async fn ensure_role_accounts(
    registry: &DbRegistry,
    ctx: &TenantContext,
    pack: &PackDescriptor,
    resolved: &HashMap<String, String>,
) -> Result<(), TaxError> {
    let numbers: Vec<String> = pack
        .account_roles
        .iter()
        .map(|role| resolved[&role.role].clone())
        .collect();
    // Two roles resolving to the same number must agree on account_type —
    // otherwise the second upsert would silently overwrite the first role's
    // declared type. Reject before any write (same Conflict posture as an
    // existing-but-incompatible account).
    {
        let mut by_number: HashMap<&str, &str> = HashMap::new();
        for role in &pack.account_roles {
            let number: &str = &resolved[&role.role];
            if let Some(prev_type) = by_number.insert(number, &role.account_type) {
                if !prev_type.eq_ignore_ascii_case(&role.account_type) {
                    return Err(TaxError::Conflict(format!(
                        "roles map to account '{number}' with incompatible types {prev_type} and {}",
                        role.account_type
                    )));
                }
            }
        }
    }
    let mut existing = crate::accounting::list_accounts_by_numbers(registry, ctx, &numbers)
        .await
        .map_err(|e| TaxError::validation("account_map", e.to_string()))?;
    for role in &pack.account_roles {
        let number = resolved[&role.role].clone();
        match existing.get(&number) {
            Some(existing) => {
                if !existing
                    .account_type
                    .eq_ignore_ascii_case(&role.account_type)
                {
                    return Err(TaxError::Conflict(format!(
                        "role {} → account '{number}' exists as {}, expected {}",
                        role.role, existing.account_type, role.account_type
                    )));
                }
            }
            None => {
                crate::accounting::insert_chart_account_scoped(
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
                // The bulk snapshot predates this create — refresh it so a
                // later role on the same number sees the new account's type
                // and gets the compatibility check, not a blind overwrite.
                if let Some(created) = crate::accounting::list_accounts_by_numbers(
                    registry,
                    ctx,
                    std::slice::from_ref(&number),
                )
                .await
                .map_err(|e| TaxError::validation("account_map", e.to_string()))?
                .into_values()
                .next()
                {
                    existing.insert(number.clone(), created);
                }
            }
        }
    }
    Ok(())
}

/// Read-only conflict scan run BEFORE any account write: a materialized code
/// colliding with a row owned by a different registration (or hand-authored)
/// aborts the enable while the chart is still untouched. The enable txn
/// re-checks in [`upsert_materialized_code`] against concurrent writers.
async fn preflight_code_conflicts(
    registry: &DbRegistry,
    ctx: &TenantContext,
    pack_id: &str,
    jurisdiction: &str,
    specs: &[crate::tax::types::TaxCodeSpec],
) -> Result<(), TaxError> {
    let codes: Vec<String> = specs
        .iter()
        .map(|s| s.code.replace("{j}", jurisdiction))
        .collect();
    let pack_id_owned = pack_id.to_string();
    let jurisdiction_owned = jurisdiction.to_string();
    scoped(registry, ctx, move |tx| {
        Box::pin(async move {
            // A prior (disabled) registration for this pack+jurisdiction owns
            // its codes; codes owned by ANY row of this pack refresh in place.
            let reg_id: Option<String> = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT id::text AS id FROM tenant_tax_registrations \
                     WHERE pack_id=$1::varchar AND jurisdiction=$2::varchar",
                    [
                        pack_id_owned.clone().into(),
                        jurisdiction_owned.clone().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?
            .and_then(|r| r.try_get("", "id").ok());
            // One bulk ownership read for every candidate code — no
            // per-code round trips during preflight.
            let owners = load_code_owners_in(tx, &codes).await?;
            for code in &codes {
                let Some((row_pack, row_reg)) = owners.get(code) else {
                    continue;
                };
                let owned = (reg_id.is_some() && row_reg.as_ref() == reg_id.as_ref())
                    || row_pack.as_deref() == Some(pack_id_owned.as_str());
                if !owned {
                    return Err(TaxError::Conflict(format!(
                        "tax code '{code}' already exists and is not owned by this pack"
                    )));
                }
            }
            Ok(())
        })
    })
    .await
}

/// Fetch code → (pack_id, registration_id) ownership for a code set in ONE
/// query.
async fn load_code_owners_in(
    tx: &sea_orm::DatabaseTransaction,
    codes: &[String],
) -> Result<HashMap<String, (Option<String>, Option<String>)>, TaxError> {
    let rows = crate::db::observe::query_all(
        tx,
        Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT code, pack_id, registration_id::text AS registration_id \
             FROM tax_codes WHERE code = ANY($1::varchar[])",
            [codes.to_vec().into()],
        ),
    )
    .await
    .map_err(db_err)?;
    let mut owners = HashMap::with_capacity(rows.len());
    for row in &rows {
        let code: String = row.try_get("", "code").map_err(db_err)?;
        let pack: Option<String> = row.try_get("", "pack_id").map_err(db_err)?;
        let reg: Option<String> = row.try_get("", "registration_id").map_err(db_err)?;
        owners.insert(code, (pack, reg));
    }
    Ok(owners)
}

/// Insert-or-refresh one materialized code inside the registration txn,
/// against the ownership map preloaded by the caller (one query for the
/// whole spec set — no per-code SELECT). Conflicts: a row for the same
/// code owned by ANOTHER registration or hand-authored aborts the
/// enable (409).
async fn upsert_materialized_code(
    tx: &sea_orm::DatabaseTransaction,
    code: &crate::tax::TaxCode,
    owners: &HashMap<String, (Option<String>, Option<String>)>,
) -> Result<(), TaxError> {
    let components_json = serde_json::to_string(&code.components).map_err(|e| {
        TaxError::Persistence(crate::errors::PersistenceError::Storage(format!(
            "components: {e}"
        )))
    })?;
    match owners.get(&code.code) {
        None => {
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "INSERT INTO tax_codes \
                 (code, name, jurisdiction, inclusive, components, is_active, \
                  pack_id, pack_version, registration_id, effective_from, effective_to) \
                 VALUES ($1::varchar, $2::varchar, $3::varchar, $4, $5::jsonb, TRUE, \
                         $6::varchar, $7::varchar, $8::uuid, $9::varchar, $10::varchar)",
                    [
                        code.code.clone().into(),
                        code.name.clone().into(),
                        code.jurisdiction.clone().into(),
                        code.inclusive.into(),
                        components_json.into(),
                        code.pack_id.clone().into(),
                        code.pack_version.clone().into(),
                        code.registration_id.clone().into(),
                        code.effective_from.clone().into(),
                        code.effective_to.clone().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
        }
        Some((row_pack, row_reg)) => {
            let owned = row_reg.as_deref() == code.registration_id.as_deref()
                || (row_pack.is_some() && row_pack.as_ref() == code.pack_id.as_ref());
            if !owned {
                return Err(TaxError::Conflict(format!(
                    "tax code '{}' already exists and is not owned by this pack",
                    code.code
                )));
            }
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE tax_codes SET name=$2::varchar, jurisdiction=$3::varchar, \
                    inclusive=$4, components=$5::jsonb, is_active=TRUE, \
                    pack_id=$6::varchar, pack_version=$7::varchar, \
                    registration_id=$8::uuid, effective_from=$9::varchar, \
                    effective_to=$10::varchar, updated_at=NOW() \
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
                        code.effective_from.clone().into(),
                        code.effective_to.clone().into(),
                    ],
                ),
            )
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

    // Order matters: resolve the role→number map and pre-check code
    // conflicts BEFORE any account write — the role accounts commit as
    // separate chart inserts, so a conflict detected later could
    // not roll them back.
    let account_map = resolve_account_map(pack, &req.account_map);
    let specs = materialize(pack, &req.jurisdiction, &account_map, None)
        .map_err(|e| TaxError::validation("jurisdiction", e.to_string()))?;
    preflight_code_conflicts(registry, ctx, &req.pack_id, &req.jurisdiction, &specs).await?;
    ensure_role_accounts(registry, ctx, pack, &account_map).await?;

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
            let existing = crate::db::observe::query_one(tx,Statement::from_sql_and_values(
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
                    crate::db::observe::execute(tx, Statement::from_sql_and_values(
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
                    let row = crate::db::observe::query_one(tx,Statement::from_sql_and_values(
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
            // One ownership read for the whole spec set inside the txn —
            // re-checks the preflight under concurrent writers without a
            // per-code SELECT.
            let codes: Vec<String> = specs
                .iter()
                .map(|s| s.code.replace("{j}", &jurisdiction))
                .collect();
            let owners = load_code_owners_in(tx, &codes).await?;
            for spec in &specs {
                let code = into_code_with_provenance(
                    spec.clone(),
                    &pack_id,
                    &pack_version,
                    Some(reg_id.clone()),
                );
                validate_tax_code(&code)?;
                upsert_materialized_code(tx, &code, &owners).await?;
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
            // Serialize against a concurrent upgrade/re-enable: the row lock
            // makes the is_active decision and the writes atomic.
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT is_active FROM tenant_tax_registrations \
                     WHERE id=$1::uuid FOR UPDATE",
                    [reg_id.clone().into()],
                ),
            )
            .await
            .map_err(db_err)?
            .ok_or_else(|| TaxError::NotFound(format!("registration '{reg_id}'")))?;
            let active: bool = row.try_get("", "is_active").map_err(db_err)?;
            if !active {
                return Ok(());
            }
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE tenant_tax_registrations SET is_active=FALSE, \
                    disabled_at=NOW(), updated_at=NOW() WHERE id=$1::uuid",
                    [reg_id.clone().into()],
                ),
            )
            .await
            .map_err(db_err)?;
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE tax_codes SET is_active=FALSE, updated_at=NOW() \
                 WHERE registration_id=$1::uuid",
                    [reg_id.clone().into()],
                ),
            )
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
    // Provision accounts for roles the new version introduces — existing
    // mappings stand; unmapped roles fall back to the pack's suggestions.
    // Same audited path as enable: reuse without mutating, type-checked.
    let account_map = resolve_account_map(pack, &reg.account_map);
    ensure_role_accounts(registry, ctx, pack, &account_map).await?;
    let map_json = serde_json::to_string(&account_map).map_err(|e| {
        TaxError::Persistence(crate::errors::PersistenceError::Storage(format!(
            "account_map: {e}"
        )))
    })?;
    let keep: Vec<String> = specs
        .iter()
        .map(|s| s.code.replace("{j}", &reg.jurisdiction))
        .collect();

    let old_version = reg.pack_version.clone();
    scoped(registry, ctx, move |tx| {
        let reg_id = reg.id.clone();
        let pack_id = reg.pack_id.clone();
        Box::pin(async move {
            // Re-check activity under the row lock: a concurrent disable
            // must not be followed by this txn reactivating its codes.
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT is_active FROM tenant_tax_registrations \
                     WHERE id=$1::uuid FOR UPDATE",
                    [reg_id.clone().into()],
                ),
            )
            .await
            .map_err(db_err)?
            .ok_or_else(|| TaxError::NotFound(format!("registration '{reg_id}'")))?;
            let active: bool = row.try_get("", "is_active").map_err(db_err)?;
            if !active {
                return Err(TaxError::validation(
                    "id",
                    "registration is disabled — re-enable it instead",
                ));
            }
            let codes: Vec<String> = specs
                .iter()
                .map(|s| s.code.replace("{j}", &reg.jurisdiction))
                .collect();
            let owners = load_code_owners_in(tx, &codes).await?;
            for spec in &specs {
                let code = into_code_with_provenance(
                    spec.clone(),
                    &pack_id,
                    &new_version,
                    Some(reg_id.clone()),
                );
                validate_tax_code(&code)?;
                upsert_materialized_code(tx, &code, &owners).await?;
            }
            // Retire codes the new descriptor no longer ships.
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE tax_codes SET is_active=FALSE, updated_at=NOW() \
                 WHERE registration_id=$1::uuid \
                   AND NOT (code = ANY($2::varchar[]))",
                    [reg_id.clone().into(), keep.into()],
                ),
            )
            .await
            .map_err(db_err)?;
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "UPDATE tenant_tax_registrations SET pack_version=$2::varchar, \
                    upgraded_from_version=$3::varchar, account_map=$4::jsonb, \
                    updated_at=NOW() WHERE id=$1::uuid",
                    [
                        reg_id.clone().into(),
                        new_version.clone().into(),
                        old_version.clone().into(),
                        map_json.into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?;
            Ok(())
        })
    })
    .await?;
    get_registration(registry, ctx, id).await
}

/// The registration's country — the first segment of its jurisdiction id
/// (`US-CA` → `US`). Each registration classifies against ITS OWN country,
/// not the workspace's: a DE workspace's FR registration is domestic for
/// French supplies, while the DE registration still sees FR as export.
fn registration_country(jurisdiction: &str) -> String {
    jurisdiction
        .split('-')
        .next()
        .unwrap_or(jurisdiction)
        .to_string()
}

/// Explicit registration ownership takes precedence over a shared pack id.
/// Pack-only rows are the historical, unregistered provenance form.
fn owns_resolved_code(
    row_pack: Option<&str>,
    row_registration: Option<&str>,
    pack_id: &str,
    registration_id: &str,
) -> bool {
    match row_registration {
        Some(owner) => owner == registration_id,
        None => row_pack == Some(pack_id),
    }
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
        Some(d) => Some(TaxDirection::parse(d).ok_or_else(|| {
            TaxError::validation("direction", format!("'{d}' is not OUTPUT|INPUT"))
        })?),
    };
    if let Some(d) = &req.document_date {
        crate::accounting::reports::parse_date_bound(d, false)
            .map_err(|e| TaxError::validation("document_date", e))?;
    }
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
        return Err(TaxError::NotFound(format!("no active registration '{id}'")));
    }

    // Active materialized codes RELEVANT to the selected registrations —
    // scoped to the selected packs/registrations (never a full-tenant scan).
    // A suggestion is available only when the active row is owned by this
    // registration (or its pack), so a shared code name can't point a
    // posting at another registration's ledger.
    let code_owners: HashMap<String, (Option<String>, Option<String>)> = {
        let reg_ids: Vec<String> = selected.iter().map(|r| r.id.clone()).collect();
        let pack_ids: Vec<String> = selected.iter().map(|r| r.pack_id.clone()).collect();
        if reg_ids.is_empty() {
            HashMap::new()
        } else {
            scoped(registry, ctx, move |tx| {
                Box::pin(async move {
                    let rows = crate::db::observe::query_all(
                        tx,
                        Statement::from_sql_and_values(
                            DbBackend::Postgres,
                            "SELECT code, pack_id, registration_id::text AS registration_id \
                             FROM tax_codes WHERE is_active AND ( \
                               pack_id = ANY($1::varchar[]) OR \
                               registration_id::text = ANY($2::varchar[]))",
                            [pack_ids.into(), reg_ids.into()],
                        ),
                    )
                    .await
                    .map_err(db_err)?;
                    let mut owners = HashMap::with_capacity(rows.len());
                    for row in &rows {
                        let code: String = row.try_get("", "code").map_err(db_err)?;
                        let pack: Option<String> = row.try_get("", "pack_id").map_err(db_err)?;
                        let reg: Option<String> =
                            row.try_get("", "registration_id").map_err(db_err)?;
                        owners.insert(code, (pack, reg));
                    }
                    Ok(owners)
                })
            })
            .await?
        }
    };

    let mut out = Vec::new();
    for reg in selected {
        let Some(prov) = provider::provider(&reg.pack_id) else {
            return Err(TaxError::NotFound(format!(
                "pack '{}' is not available",
                reg.pack_id
            )));
        };
        if prov.descriptor().version != reg.pack_version {
            return Err(TaxError::Conflict(format!(
                "registration '{}' is pinned to {} but the bundled provider is {}; review and upgrade before resolving",
                reg.id, reg.pack_version, prov.descriptor().version
            )));
        }
        let rctx = ResolveContext {
            home_country: Some(registration_country(&reg.jurisdiction)),
            home_region: req
                .home_region
                .clone()
                .or_else(|| prov.home_region_from_registration(&reg.registration_number)),
            counterparty_country: req.counterparty_country.clone(),
            counterparty_region: req.counterparty_region.clone(),
            direction,
            document_date: req.document_date.clone(),
        };
        for mut code in prov.resolve(&reg.jurisdiction, &rctx) {
            code.available = match code_owners.get(&code.code) {
                Some((row_pack, row_reg)) => owns_resolved_code(
                    row_pack.as_deref(),
                    row_reg.as_deref(),
                    &reg.pack_id,
                    &reg.id,
                ),
                None => false,
            };
            out.push(ResolveRow {
                registration_id: reg.id.clone(),
                pack_id: reg.pack_id.clone(),
                code,
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_pack_does_not_override_another_registration_owner() {
        assert!(!owns_resolved_code(
            Some("pack"),
            Some("other"),
            "pack",
            "selected"
        ));
        assert!(owns_resolved_code(
            Some("pack"),
            Some("selected"),
            "pack",
            "selected"
        ));
        assert!(owns_resolved_code(Some("pack"), None, "pack", "selected"));
        assert!(!owns_resolved_code(
            Some("other-pack"),
            None,
            "pack",
            "selected"
        ));
    }

    #[test]
    fn registration_country_uses_the_jurisdiction_country() {
        assert_eq!(registration_country("IN"), "IN");
        assert_eq!(registration_country("US-CA"), "US");
        assert_eq!(registration_country("DE"), "DE");
    }

    #[test]
    fn resolve_account_map_prefers_overrides() {
        let pack = provider::provider("in-gst").unwrap().descriptor().clone();
        let mut overrides = HashMap::new();
        overrides.insert("CGST_PAYABLE".to_string(), "2150".to_string());
        let map = resolve_account_map(&pack, &overrides);
        assert_eq!(map["CGST_PAYABLE"], "2150");
        // Unmapped roles fall back to the suggested number.
        assert_eq!(map["SGST_PAYABLE"], "2120");
        assert_eq!(map["IGST_PAYABLE"], "2130");
    }
}
