//! Tenant tax registrations — the service half of the tax-pack system.
//!
//! A *registration* binds a runtime pack (see [`crate::tax::store`]) to one
//! jurisdiction for one tenant: enabling it upserts the role accounts,
//! materializes the pack's code templates into ordinary `tax_codes` rows
//! stamped with `pack_id`/`pack_version`/`registration_id`, and records the
//! registration row — all in ONE transaction, so a failure leaves nothing
//! behind. Disabling soft-offs the registration and its codes; postings
//! keep their attribution.
//!
//! Every operation exists at transaction level (`*_tx`, used by the v2
//! commands and the tax-profile save so they compose atomically with their
//! own receipt) and as a `TenantContext` wrapper (the Copilot tools).
//!
//! `resolve` is the read-side companion: given a supply context it asks the
//! pack's [`TaxProvider`](crate::tax::provider::TaxProvider) which of the
//! tenant's materialized codes apply — declarative determination rules by
//! default, code overrides where a jurisdiction needs real logic (IN
//! intra/inter-state).

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;

use sea_orm::{DatabaseTransaction, DbBackend, Statement};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::auth::TenantContext;
use crate::db::{self, DbRegistry};
use crate::tax::pack::{into_code_with_provenance, materialize, PackDescriptor};
use crate::tax::provider::{provider_for, ResolveContext, ResolvedCode};
use crate::tax::service::{db_err, validate_tax_code};
use crate::tax::store::{self, PackCatalog};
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
    /// Display name of the pack's family, when its pack is active.
    pub display_name: Option<String>,
    /// What the registration number is called here (`GSTIN`, `VAT ID`).
    pub registration_label: Option<String>,
    /// Active tax codes this registration currently owns.
    pub active_code_count: i64,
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
    /// Item category slug, when known (narrows, never widens).
    pub item_category: Option<String>,
    /// Counterparty treatment (`registered`, `unregistered`, …), when known.
    pub party_treatment: Option<String>,
    /// Whether reverse charge applies, when known.
    pub reverse_charge: Option<bool>,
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

/// What one registration-changing operation did, for receipts and UI.
#[derive(Debug, Clone, Serialize)]
pub struct RegistrationChange {
    pub registration: TaxRegistration,
    /// `created`, `reactivated`, `unchanged`, `disabled` or `upgraded`.
    pub action: &'static str,
    /// Codes created or refreshed (enable, upgrade).
    pub codes: Vec<String>,
    /// Codes switched off (disable, upgrade).
    pub retired_codes: Vec<String>,
    /// Chart accounts that did not exist and were created.
    pub accounts_created: Vec<String>,
}

/// Whether enabling an already-active registration is an error (explicit
/// command) or a no-op (profile save).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnableMode {
    Explicit,
    Ensure,
}

type TxFuture<'c, T> = Pin<Box<dyn Future<Output = Result<T, TaxError>> + Send + 'c>>;

/// Run `f` on a tenant transaction with the tenant's entity resolved and the
/// bundled packs installed. The `TenantContext` entry points (Copilot tools)
/// use this; the v2 commands call the `*_tx` functions inside their own
/// transaction after [`store::ensure_bundled`].
pub(crate) async fn with_entity<T, F>(
    registry: &DbRegistry,
    ctx: &TenantContext,
    f: F,
) -> Result<T, TaxError>
where
    T: 'static,
    F: for<'c> FnOnce(&'c DatabaseTransaction, Option<Uuid>) -> TxFuture<'c, T>,
{
    let target = db::routing::resolve_target(registry, ctx).await?;
    let entity = store::ensure_bundled(registry, target.clone()).await?;
    db::with_tenant_connection::<T, TaxError, _>(registry, target, move |tx| f(tx, entity)).await
}

/// The pack catalog for the entity, grouped by family.
pub async fn list_packs_tx(
    tx: &DatabaseTransaction,
    entity_id: Option<Uuid>,
) -> Result<Vec<PackView>, TaxError> {
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let catalog = store::load_catalog_tx(tx, entity_id).await?;
    Ok(catalog
        .families()
        .iter()
        .map(|d| pack_view(d, &today))
        .collect())
}

/// The pack catalog — active runtime packs only.
pub async fn list_packs(
    registry: &DbRegistry,
    ctx: &TenantContext,
) -> Result<Vec<PackView>, TaxError> {
    with_entity(registry, ctx, |tx, entity| {
        Box::pin(async move { list_packs_tx(tx, entity).await })
    })
    .await
}

fn row_to_registration(
    row: &sea_orm::QueryResult,
    catalog: &PackCatalog,
) -> Result<TaxRegistration, TaxError> {
    macro_rules! get {
        ($k:literal) => {
            row.try_get("", $k).map_err(db::routing::db_err)
        };
    }
    let pack_id: String = get!("pack_id")?;
    let pack_version: String = get!("pack_version")?;
    let jurisdiction: String = get!("jurisdiction")?;
    let map_json: String = get!("account_map")?;
    let enabled_at: chrono::DateTime<chrono::Utc> = get!("enabled_at")?;
    let disabled_at: Option<chrono::DateTime<chrono::Utc>> = get!("disabled_at")?;
    let current = catalog.descriptor(&pack_id, &jurisdiction);
    Ok(TaxRegistration {
        id: get!("id")?,
        update_available: current.is_some_and(|d| d.version != pack_version),
        display_name: current.map(|d| d.display_name.clone()),
        registration_label: current.map(|d| d.registration_label.clone()),
        active_code_count: get!("active_codes")?,
        pack_id,
        pack_version,
        jurisdiction,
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
    })
}

const REGISTRATION_SELECT: &str = "SELECT r.id::text AS id, r.pack_id, r.pack_version, \
    r.jurisdiction, r.registration_number, r.account_map::text AS account_map, \
    r.is_active, r.enabled_at, r.disabled_at, r.upgraded_from_version, \
    (SELECT COUNT(*) FROM tax_codes c WHERE c.registration_id = r.id AND c.is_active)::bigint \
        AS active_codes \
    FROM tenant_tax_registrations r";

async fn list_registrations_with(
    tx: &DatabaseTransaction,
    catalog: &PackCatalog,
    include_inactive: bool,
) -> Result<Vec<TaxRegistration>, TaxError> {
    let sql = if include_inactive {
        format!("{REGISTRATION_SELECT} ORDER BY r.is_active DESC, r.pack_id, r.jurisdiction")
    } else {
        format!("{REGISTRATION_SELECT} WHERE r.is_active ORDER BY r.pack_id, r.jurisdiction")
    };
    let rows = crate::db::observe::query_all(tx, Statement::from_string(DbBackend::Postgres, sql))
        .await
        .map_err(db_err)?;
    rows.iter()
        .map(|r| row_to_registration(r, catalog))
        .collect()
}

/// List registrations — active first, then by enable order.
pub async fn list_registrations_tx(
    tx: &DatabaseTransaction,
    entity_id: Option<Uuid>,
    include_inactive: bool,
) -> Result<Vec<TaxRegistration>, TaxError> {
    let catalog = store::load_catalog_tx(tx, entity_id).await?;
    list_registrations_with(tx, &catalog, include_inactive).await
}

pub async fn list_registrations(
    registry: &DbRegistry,
    ctx: &TenantContext,
    include_inactive: bool,
) -> Result<Vec<TaxRegistration>, TaxError> {
    with_entity(registry, ctx, move |tx, entity| {
        Box::pin(async move { list_registrations_tx(tx, entity, include_inactive).await })
    })
    .await
}

async fn get_registration_with(
    tx: &DatabaseTransaction,
    catalog: &PackCatalog,
    id: &str,
) -> Result<TaxRegistration, TaxError> {
    uuid::Uuid::parse_str(id.trim()).map_err(|_| TaxError::validation("id", "not a uuid"))?;
    let id = id.trim().to_string();
    let row = crate::db::observe::query_one(
        tx,
        Statement::from_sql_and_values(
            DbBackend::Postgres,
            format!("{REGISTRATION_SELECT} WHERE r.id = $1::uuid"),
            [id.clone().into()],
        ),
    )
    .await
    .map_err(db_err)?
    .ok_or_else(|| TaxError::NotFound(format!("registration '{id}' not found")))?;
    row_to_registration(&row, catalog)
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

/// Create only the MISSING role accounts, inside the caller's transaction (so
/// a later failure rolls them back too). An existing account keeps the
/// tenant's name, type and activity — the enable merely references it, after
/// checking its `account_type` is compatible with the role's declared type.
/// Returns the account numbers that were created.
async fn ensure_role_accounts_tx(
    tx: &DatabaseTransaction,
    tenant_id: &str,
    pack: &PackDescriptor,
    resolved: &HashMap<String, String>,
) -> Result<Vec<String>, TaxError> {
    // Two roles resolving to the same number must agree on account_type —
    // otherwise the second upsert would silently overwrite the first role's
    // declared type.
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
    let numbers: Vec<String> = {
        let mut seen = HashSet::new();
        pack.account_roles
            .iter()
            .map(|role| resolved[&role.role].trim().to_string())
            .filter(|n| !n.is_empty() && seen.insert(n.clone()))
            .collect()
    };
    let mut existing = crate::accounting::service::accounts_by_numbers_in(tx, numbers)
        .await
        .map_err(|e| TaxError::validation("account_map", e.to_string()))?;
    let mut created = Vec::new();
    for role in &pack.account_roles {
        let number = resolved[&role.role].trim().to_string();
        match existing.get(&number) {
            Some(found) => {
                if !found.account_type.eq_ignore_ascii_case(&role.account_type) {
                    return Err(TaxError::Conflict(format!(
                        "role {} → account '{number}' exists as {}, expected {}",
                        role.role, found.account_type, role.account_type
                    )));
                }
            }
            None => {
                crate::accounting::insert_chart_account(
                    tx,
                    tenant_id,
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
                created.push(number.clone());
                // Refresh so a later role on the same number gets the
                // compatibility check against the account just created.
                if let Some(account) =
                    crate::accounting::service::accounts_by_numbers_in(tx, vec![number.clone()])
                        .await
                        .map_err(|e| TaxError::validation("account_map", e.to_string()))?
                        .into_values()
                        .next()
                {
                    existing.insert(number.clone(), account);
                }
            }
        }
    }
    Ok(created)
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

/// Enable a pack for a jurisdiction: create missing role accounts, insert or
/// reactivate the registration row, materialize every code template — one
/// transaction. `Ensure` makes an already-active registration a no-op.
pub async fn enable_tx(
    tx: &DatabaseTransaction,
    tenant_id: &str,
    entity_id: Option<Uuid>,
    req: &EnableRequest,
    mode: EnableMode,
) -> Result<RegistrationChange, TaxError> {
    let catalog = store::load_catalog_tx(tx, entity_id).await?;
    if !catalog
        .descriptors()
        .iter()
        .any(|d| d.pack_id == req.pack_id)
    {
        return Err(TaxError::validation(
            "pack_id",
            format!("unknown or inactive pack '{}'", req.pack_id),
        ));
    }
    let pack = catalog
        .descriptor(&req.pack_id, &req.jurisdiction)
        .ok_or_else(|| {
            TaxError::validation(
                "jurisdiction",
                format!(
                    "pack '{}' has no active jurisdiction '{}'",
                    req.pack_id, req.jurisdiction
                ),
            )
        })?
        .clone();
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
    let registration_number = req.registration_number.trim().to_string();

    // Existing registration for the same (pack, jurisdiction)?
    let existing = crate::db::observe::query_one(
        tx,
        Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT id::text AS id, is_active, registration_number FROM tenant_tax_registrations \
             WHERE pack_id=$1::varchar AND jurisdiction=$2::varchar FOR UPDATE",
            [req.pack_id.clone().into(), req.jurisdiction.clone().into()],
        ),
    )
    .await
    .map_err(db_err)?;
    if let Some(row) = &existing {
        let id: String = row.try_get("", "id").map_err(db_err)?;
        let active: bool = row.try_get("", "is_active").map_err(db_err)?;
        if active {
            if mode == EnableMode::Explicit {
                return Err(TaxError::Conflict(format!(
                    "pack '{}' is already enabled for '{}'",
                    req.pack_id, req.jurisdiction
                )));
            }
            let current: String = row.try_get("", "registration_number").map_err(db_err)?;
            if !registration_number.is_empty() && registration_number != current {
                crate::db::observe::execute(
                    tx,
                    Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        "UPDATE tenant_tax_registrations SET registration_number=$2::varchar, \
                         updated_at=NOW() WHERE id=$1::uuid",
                        [id.clone().into(), registration_number.clone().into()],
                    ),
                )
                .await
                .map_err(db_err)?;
            }
            return Ok(RegistrationChange {
                registration: get_registration_with(tx, &catalog, &id).await?,
                action: "unchanged",
                codes: Vec::new(),
                retired_codes: Vec::new(),
                accounts_created: Vec::new(),
            });
        }
    }

    let account_map = resolve_account_map(&pack, &req.account_map);
    let specs = materialize(&pack, &req.jurisdiction, &account_map, None)
        .map_err(|e| TaxError::validation("jurisdiction", e.to_string()))?;
    let accounts_created = ensure_role_accounts_tx(tx, tenant_id, &pack, &account_map).await?;
    let map_json = serde_json::to_string(&account_map).map_err(|e| {
        TaxError::Persistence(crate::errors::PersistenceError::Storage(format!(
            "account_map: {e}"
        )))
    })?;
    let pack_version = pack.version.clone();

    let (reg_id, action) = match existing {
        Some(row) => {
            let id: String = row.try_get("", "id").map_err(db_err)?;
            crate::db::observe::execute(
                tx,
                Statement::from_sql_and_values(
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
                ),
            )
            .await
            .map_err(db_err)?;
            (id, "reactivated")
        }
        None => {
            let row = crate::db::observe::query_one(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "INSERT INTO tenant_tax_registrations \
                     (pack_id, pack_version, jurisdiction, registration_number, account_map) \
                     VALUES ($1::varchar, $2::varchar, $3::varchar, $4::varchar, $5::jsonb) \
                     RETURNING id::text AS id",
                    [
                        req.pack_id.clone().into(),
                        pack_version.clone().into(),
                        req.jurisdiction.clone().into(),
                        registration_number.clone().into(),
                        map_json.clone().into(),
                    ],
                ),
            )
            .await
            .map_err(db_err)?
            .ok_or_else(|| {
                TaxError::Persistence(crate::errors::PersistenceError::Storage(
                    "registration insert returned no id".into(),
                ))
            })?;
            (row.try_get("", "id").map_err(db_err)?, "created")
        }
    };
    // One ownership read for the whole spec set inside the txn.
    let codes: Vec<String> = specs.iter().map(|s| s.code.clone()).collect();
    let owners = load_code_owners_in(tx, &codes).await?;
    for spec in &specs {
        let code = into_code_with_provenance(
            spec.clone(),
            &req.pack_id,
            &pack_version,
            Some(reg_id.clone()),
        );
        validate_tax_code(&code)?;
        upsert_materialized_code(tx, &code, &owners).await?;
    }
    Ok(RegistrationChange {
        registration: get_registration_with(tx, &catalog, &reg_id).await?,
        action,
        codes,
        retired_codes: Vec::new(),
        accounts_created,
    })
}

pub async fn enable_registration(
    registry: &DbRegistry,
    ctx: &TenantContext,
    req: &EnableRequest,
) -> Result<TaxRegistration, TaxError> {
    let tenant_id = ctx.tenant_id.clone();
    let req = req.clone();
    with_entity(registry, ctx, move |tx, entity| {
        Box::pin(async move {
            enable_tx(tx, &tenant_id, entity, &req, EnableMode::Explicit)
                .await
                .map(|c| c.registration)
        })
    })
    .await
}

/// Disable a registration and deactivate the codes it owns. Disabling an
/// already-disabled registration changes nothing.
pub async fn disable_tx(
    tx: &DatabaseTransaction,
    entity_id: Option<Uuid>,
    id: &str,
) -> Result<RegistrationChange, TaxError> {
    let catalog = store::load_catalog_tx(tx, entity_id).await?;
    let reg = get_registration_with(tx, &catalog, id).await?;
    // Serialize against a concurrent upgrade/re-enable: the row lock makes
    // the is_active decision and the writes atomic.
    let row = crate::db::observe::query_one(
        tx,
        Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT is_active FROM tenant_tax_registrations WHERE id=$1::uuid FOR UPDATE",
            [reg.id.clone().into()],
        ),
    )
    .await
    .map_err(db_err)?
    .ok_or_else(|| TaxError::NotFound(format!("registration '{}'", reg.id)))?;
    let active: bool = row.try_get("", "is_active").map_err(db_err)?;
    if !active {
        return Ok(RegistrationChange {
            registration: reg,
            action: "unchanged",
            codes: Vec::new(),
            retired_codes: Vec::new(),
            accounts_created: Vec::new(),
        });
    }
    crate::db::observe::execute(
        tx,
        Statement::from_sql_and_values(
            DbBackend::Postgres,
            "UPDATE tenant_tax_registrations SET is_active=FALSE, \
             disabled_at=NOW(), updated_at=NOW() WHERE id=$1::uuid",
            [reg.id.clone().into()],
        ),
    )
    .await
    .map_err(db_err)?;
    let retired = crate::db::observe::query_all(
        tx,
        Statement::from_sql_and_values(
            DbBackend::Postgres,
            "UPDATE tax_codes SET is_active=FALSE, updated_at=NOW() \
             WHERE registration_id=$1::uuid AND is_active RETURNING code",
            [reg.id.clone().into()],
        ),
    )
    .await
    .map_err(db_err)?;
    let mut retired_codes = Vec::with_capacity(retired.len());
    for r in &retired {
        retired_codes.push(r.try_get::<String>("", "code").map_err(db_err)?);
    }
    retired_codes.sort();
    Ok(RegistrationChange {
        registration: get_registration_with(tx, &catalog, &reg.id).await?,
        action: "disabled",
        codes: Vec::new(),
        retired_codes,
        accounts_created: Vec::new(),
    })
}

pub async fn disable_registration(
    registry: &DbRegistry,
    ctx: &TenantContext,
    id: &str,
) -> Result<TaxRegistration, TaxError> {
    let id = id.to_string();
    with_entity(registry, ctx, move |tx, entity| {
        Box::pin(async move { disable_tx(tx, entity, &id).await.map(|c| c.registration) })
    })
    .await
}

/// Re-materialize a registration's codes from the pack version that is now
/// active. Codes the newer version no longer ships are deactivated, never
/// deleted; roles it newly introduces get their accounts.
pub async fn upgrade_tx(
    tx: &DatabaseTransaction,
    tenant_id: &str,
    entity_id: Option<Uuid>,
    id: &str,
) -> Result<RegistrationChange, TaxError> {
    let catalog = store::load_catalog_tx(tx, entity_id).await?;
    let reg = get_registration_with(tx, &catalog, id).await?;
    if !reg.is_active {
        return Err(TaxError::validation(
            "id",
            "registration is disabled — re-enable it instead",
        ));
    }
    let pack = catalog
        .descriptor(&reg.pack_id, &reg.jurisdiction)
        .ok_or_else(|| {
            TaxError::NotFound(format!(
                "pack '{}' for '{}' is no longer active",
                reg.pack_id, reg.jurisdiction
            ))
        })?
        .clone();
    if reg.pack_version == pack.version {
        return Err(TaxError::Conflict(format!(
            "registration is already at pack version {}",
            pack.version
        )));
    }
    // Re-check activity under the row lock: a concurrent disable must not be
    // followed by this txn reactivating its codes.
    let locked = crate::db::observe::query_one(
        tx,
        Statement::from_sql_and_values(
            DbBackend::Postgres,
            "SELECT is_active FROM tenant_tax_registrations WHERE id=$1::uuid FOR UPDATE",
            [reg.id.clone().into()],
        ),
    )
    .await
    .map_err(db_err)?
    .ok_or_else(|| TaxError::NotFound(format!("registration '{}'", reg.id)))?;
    if !locked.try_get::<bool>("", "is_active").map_err(db_err)? {
        return Err(TaxError::validation(
            "id",
            "registration is disabled — re-enable it instead",
        ));
    }
    let specs = materialize(&pack, &reg.jurisdiction, &reg.account_map, None)
        .map_err(|e| TaxError::validation("jurisdiction", e.to_string()))?;
    // Existing mappings stand; unmapped roles fall back to the suggestions.
    let account_map = resolve_account_map(&pack, &reg.account_map);
    let accounts_created = ensure_role_accounts_tx(tx, tenant_id, &pack, &account_map).await?;
    let map_json = serde_json::to_string(&account_map).map_err(|e| {
        TaxError::Persistence(crate::errors::PersistenceError::Storage(format!(
            "account_map: {e}"
        )))
    })?;
    let keep: Vec<String> = specs.iter().map(|s| s.code.clone()).collect();
    let owners = load_code_owners_in(tx, &keep).await?;
    for spec in &specs {
        let code = into_code_with_provenance(
            spec.clone(),
            &reg.pack_id,
            &pack.version,
            Some(reg.id.clone()),
        );
        validate_tax_code(&code)?;
        upsert_materialized_code(tx, &code, &owners).await?;
    }
    let retired = crate::db::observe::query_all(
        tx,
        Statement::from_sql_and_values(
            DbBackend::Postgres,
            "UPDATE tax_codes SET is_active=FALSE, updated_at=NOW() \
             WHERE registration_id=$1::uuid AND is_active \
               AND NOT (code = ANY($2::varchar[])) RETURNING code",
            [reg.id.clone().into(), keep.clone().into()],
        ),
    )
    .await
    .map_err(db_err)?;
    let mut retired_codes = Vec::with_capacity(retired.len());
    for r in &retired {
        retired_codes.push(r.try_get::<String>("", "code").map_err(db_err)?);
    }
    retired_codes.sort();
    crate::db::observe::execute(
        tx,
        Statement::from_sql_and_values(
            DbBackend::Postgres,
            "UPDATE tenant_tax_registrations SET pack_version=$2::varchar, \
             upgraded_from_version=$3::varchar, account_map=$4::jsonb, \
             updated_at=NOW() WHERE id=$1::uuid",
            [
                reg.id.clone().into(),
                pack.version.clone().into(),
                reg.pack_version.clone().into(),
                map_json.into(),
            ],
        ),
    )
    .await
    .map_err(db_err)?;
    Ok(RegistrationChange {
        registration: get_registration_with(tx, &catalog, &reg.id).await?,
        action: "upgraded",
        codes: keep,
        retired_codes,
        accounts_created,
    })
}

pub async fn upgrade_registration(
    registry: &DbRegistry,
    ctx: &TenantContext,
    id: &str,
) -> Result<TaxRegistration, TaxError> {
    let id = id.to_string();
    let tenant_id = ctx.tenant_id.clone();
    with_entity(registry, ctx, move |tx, entity| {
        Box::pin(async move {
            upgrade_tx(tx, &tenant_id, entity, &id)
                .await
                .map(|c| c.registration)
        })
    })
    .await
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
pub async fn resolve_tx(
    tx: &DatabaseTransaction,
    entity_id: Option<Uuid>,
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
    let catalog = store::load_catalog_tx(tx, entity_id).await?;
    let regs = list_registrations_with(tx, &catalog, false).await?;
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
                let reg: Option<String> = row.try_get("", "registration_id").map_err(db_err)?;
                owners.insert(code, (pack, reg));
            }
            owners
        }
    };

    let mut out = Vec::new();
    for reg in selected {
        // The registration resolves against the version it was materialized
        // from — the current one when it still is, else the pinned rows.
        let descriptor = match catalog
            .descriptor(&reg.pack_id, &reg.jurisdiction)
            .filter(|d| d.version == reg.pack_version)
        {
            Some(d) => d.clone(),
            None => store::load_pinned_tx(
                tx,
                entity_id,
                &reg.pack_id,
                &reg.jurisdiction,
                &reg.pack_version,
            )
            .await?
            .ok_or_else(|| {
                TaxError::NotFound(format!(
                    "pack '{}'@{} is not available",
                    reg.pack_id, reg.pack_version
                ))
            })?,
        };
        let prov = provider_for(descriptor);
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
            item_category: req.item_category.clone(),
            party_treatment: req.party_treatment.clone(),
            reverse_charge: req.reverse_charge,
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

pub async fn resolve_tax(
    registry: &DbRegistry,
    ctx: &TenantContext,
    req: &ResolveRequest,
) -> Result<Vec<ResolveRow>, TaxError> {
    let req = req.clone();
    with_entity(registry, ctx, move |tx, entity| {
        Box::pin(async move { resolve_tx(tx, entity, &req).await })
    })
    .await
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
        let pack = crate::tax::provider::provider("in-gst")
            .unwrap()
            .descriptor()
            .clone();
        let mut overrides = HashMap::new();
        overrides.insert("CGST_PAYABLE".to_string(), "2150".to_string());
        let map = resolve_account_map(&pack, &overrides);
        assert_eq!(map["CGST_PAYABLE"], "2150");
        // Unmapped roles fall back to the suggested number.
        assert_eq!(map["SGST_PAYABLE"], "2120");
        assert_eq!(map["IGST_PAYABLE"], "2130");
    }
}
