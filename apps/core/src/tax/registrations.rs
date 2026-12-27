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
use std::sync::Arc;

use sea_orm::{DatabaseTransaction, DbBackend, Statement};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::auth::TenantContext;
use crate::db::{self, DbRegistry};
use crate::finance::clock;
use crate::finance::commercial::master_data::validate::check_identity;
use crate::tax::pack::{into_code_with_provenance, materialize, PackDescriptor, PackType};
use crate::tax::provider::{provider_for, ResolveContext, ResolvedCode, TaxProvider};
use crate::tax::service::{db_err, validate_tax_code};
use crate::tax::several;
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
    /// `tax`, or `withholding` for a pack of withholding sections.
    pub pack_type: &'static str,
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
    /// What the names of its tax codes end with; empty for the first
    /// registration of a pack and jurisdiction.
    pub code_suffix: String,
    /// The one a document uses when nothing on it says otherwise.
    pub is_default: bool,
    /// role → account_number chosen at enable time.
    pub account_map: HashMap<String, String>,
    pub is_active: bool,
    /// Display name of the pack's family, when its pack is active.
    pub display_name: Option<String>,
    /// What the registration number is called here (`GSTIN`, `VAT ID`).
    pub registration_label: Option<String>,
    /// `tax` or `withholding`, when its pack is active.
    pub pack_type: Option<&'static str>,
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
    /// The workspace's own scheme as a supplier (`regular`, `composition`),
    /// when known: determination passes it for outward supplies only.
    pub home_scheme: Option<String>,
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
        pack_type: d.pack_type.as_str(),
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
    let today = clock::tenant_today(tx).await.map_err(db_err)?.to_string();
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
        pack_type: current.map(|d| d.pack_type.as_str()),
        active_code_count: get!("active_codes")?,
        pack_id,
        pack_version,
        jurisdiction,
        registration_number: get!("registration_number")?,
        code_suffix: get!("code_suffix")?,
        is_default: get!("is_default")?,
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
    r.code_suffix, r.is_default, \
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
        format!(
            "{REGISTRATION_SELECT} ORDER BY r.is_active DESC, r.pack_id, r.jurisdiction, \
             r.is_default DESC, r.enabled_at, r.id"
        )
    } else {
        format!(
            "{REGISTRATION_SELECT} WHERE r.is_active ORDER BY r.pack_id, r.jurisdiction, \
             r.is_default DESC, r.enabled_at, r.id"
        )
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
/// pack's `suggested_number` with the registration's suffix.
fn resolve_account_map(
    pack: &PackDescriptor,
    overrides: &HashMap<String, String>,
    suffix: &str,
) -> HashMap<String, String> {
    pack.account_roles
        .iter()
        .map(|role| {
            (
                role.role.clone(),
                overrides
                    .get(&role.role)
                    .cloned()
                    .unwrap_or_else(|| format!("{}{suffix}", role.suggested_number)),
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
    place: Option<&str>,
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
                        account_name: several::placed_name(&role.suggested_name, place, 127),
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
    // A withholding registration is the workspace's TAN, which every return and
    // certificate names, so it is never saved without one that reads as a TAN.
    let registration_number = match pack.pack_type {
        PackType::Tax => req.registration_number.trim().to_string(),
        PackType::Withholding => check_identity("IN", "TAN", &req.registration_number)
            .map_err(|reason| TaxError::validation("registration_number", reason))?,
    };

    // The registration this request means, if the workspace has it. Saving the
    // tax profile keeps to the default one unless the number names another.
    let can_be_several = several::allows_several(&req.pack_id, &req.jurisdiction);
    let held = several::held(tx, &req.pack_id, &req.jurisdiction).await?;
    let found = several::target(&held, &registration_number, can_be_several)
        .or_else(|| (mode == EnableMode::Ensure && !held.is_empty()).then_some(0));
    if found.is_none() {
        several::check_same_pan(&held, &registration_number)?;
    }
    let suffix = match found {
        Some(i) => held[i].code_suffix.clone(),
        None => several::suffix_for(&held, &registration_number),
    };
    let existing = found.map(|i| held[i].clone());
    if let Some(row) = &existing {
        let id = row.id.clone();
        if row.is_active {
            if mode == EnableMode::Explicit {
                return Err(TaxError::Conflict(format!(
                    "pack '{}' is already enabled for '{}'",
                    req.pack_id, req.jurisdiction
                )));
            }
            if !registration_number.is_empty() && registration_number != row.number {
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

    // A disabled registration stays pinned to the version it held: turning it
    // back on must not move it to a newer pack, since an upgrade is a person's
    // decision made through the Update dialog (requirement 6.4). Only a
    // pinned version the registry no longer holds falls back to the current
    // one, as it could not be resolved otherwise.
    let pack = match &existing {
        Some(row) => {
            let pinned = row.pack_version.clone();
            if pinned == pack.version {
                pack
            } else {
                match store::load_pinned_tx(tx, entity_id, &req.pack_id, &req.jurisdiction, &pinned)
                    .await?
                {
                    Some(old) => {
                        let declared: HashSet<&str> =
                            old.account_roles.iter().map(|r| r.role.as_str()).collect();
                        if let Some(k) = req
                            .account_map
                            .keys()
                            .find(|k| !declared.contains(k.as_str()))
                        {
                            return Err(TaxError::validation(
                                "account_map",
                                format!(
                                    "'{k}' is not a role declared by pack '{}' version {pinned}",
                                    req.pack_id
                                ),
                            ));
                        }
                        old
                    }
                    None => pack,
                }
            }
        }
        None => pack,
    };
    let account_map = resolve_account_map(&pack, &req.account_map, &suffix);
    let place = several::place_label(&suffix, &registration_number);
    let specs = materialize(&pack, &req.jurisdiction, &account_map, None)
        .map_err(|e| TaxError::validation("jurisdiction", e.to_string()))?;
    let specs = several::suffixed(specs, &suffix, place.as_deref());
    let accounts_created =
        ensure_role_accounts_tx(tx, tenant_id, &pack, &account_map, place.as_deref()).await?;
    let map_json = serde_json::to_string(&account_map).map_err(|e| {
        TaxError::Persistence(crate::errors::PersistenceError::Storage(format!(
            "account_map: {e}"
        )))
    })?;
    let pack_version = pack.version.clone();

    let (reg_id, action) = match existing {
        Some(row) => {
            let id = row.id;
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
                     (pack_id, pack_version, jurisdiction, registration_number, account_map, \
                      code_suffix, is_default) \
                     VALUES ($1::varchar, $2::varchar, $3::varchar, $4::varchar, $5::jsonb, \
                             $6::varchar, $7) \
                     RETURNING id::text AS id",
                    [
                        req.pack_id.clone().into(),
                        pack_version.clone().into(),
                        req.jurisdiction.clone().into(),
                        registration_number.clone().into(),
                        map_json.clone().into(),
                        suffix.clone().into(),
                        held.is_empty().into(),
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
    let account_map = resolve_account_map(&pack, &reg.account_map, &reg.code_suffix);
    let specs = materialize(&pack, &reg.jurisdiction, &account_map, None)
        .map_err(|e| TaxError::validation("jurisdiction", e.to_string()))?;
    let place = several::place_label(&reg.code_suffix, &reg.registration_number);
    let specs = several::suffixed(specs, &reg.code_suffix, place.as_deref());
    // Existing mappings stand; unmapped roles fall back to the suggestions.
    let accounts_created =
        ensure_role_accounts_tx(tx, tenant_id, &pack, &account_map, place.as_deref()).await?;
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

/// Who owns an active `tax_codes` row: the pack it was materialized from and
/// the registration that owns it. A hand-authored code has neither.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeOwner {
    pub pack_id: Option<String>,
    pub registration_id: Option<String>,
}

/// Which registrations a [`Resolver`] loads. Both absent: every active
/// registration.
#[derive(Debug, Clone, Copy, Default)]
pub struct RegistrationSelector<'a> {
    pub registration_id: Option<&'a str>,
    pub jurisdiction: Option<&'a str>,
}

impl RegistrationSelector<'_> {
    fn admits(&self, reg: &TaxRegistration) -> bool {
        self.registration_id.map(|id| id == reg.id).unwrap_or(true)
            && self
                .jurisdiction
                .map(|j| j == reg.jurisdiction)
                .unwrap_or(true)
    }
}

struct ResolverEntry {
    registration: TaxRegistration,
    provider: Arc<dyn TaxProvider>,
}

/// The registrations of one tenant with the pack version each is pinned to,
/// and the active codes they own: everything `resolve` needs, loaded once so
/// a caller can ask about one registration at a time with that
/// registration's own regions (determination on documents) or about all of
/// them with one shared context (the `tax/resolve` read).
pub struct Resolver {
    entries: Vec<ResolverEntry>,
    code_owners: HashMap<String, CodeOwner>,
}

fn parse_direction(req: &ResolveRequest) -> Result<Option<TaxDirection>, TaxError> {
    match &req.direction {
        None => Ok(None),
        Some(d) => TaxDirection::parse(d)
            .map(Some)
            .ok_or_else(|| TaxError::validation("direction", format!("'{d}' is not OUTPUT|INPUT"))),
    }
}

fn validate_request(req: &ResolveRequest) -> Result<Option<TaxDirection>, TaxError> {
    let direction = parse_direction(req)?;
    if let Some(d) = &req.document_date {
        crate::accounting::reports::parse_date_bound(d, false)
            .map_err(|e| TaxError::validation("document_date", e))?;
    }
    Ok(direction)
}

impl Resolver {
    /// A resolver over `registrations`, each paired with the descriptor of
    /// the version it is pinned to, and the owners of the active codes.
    pub fn new(
        registrations: Vec<(TaxRegistration, PackDescriptor)>,
        code_owners: HashMap<String, CodeOwner>,
    ) -> Self {
        Self {
            entries: registrations
                .into_iter()
                .map(|(registration, descriptor)| ResolverEntry {
                    registration,
                    provider: provider_for(descriptor),
                })
                .collect(),
            code_owners,
        }
    }

    /// Load the active registrations `selector` admits, the descriptor each
    /// is pinned to, and the active codes relevant to them.
    ///
    /// The code owners cover the selected registrations' packs and
    /// registrations plus the hand-authored codes (never a scan of every
    /// code row): a suggestion is available only when the active row is owned
    /// by its registration (or its pack), so a shared code name can't point a
    /// posting at another registration's ledger.
    pub async fn load_tx(
        tx: &DatabaseTransaction,
        entity_id: Option<Uuid>,
        selector: RegistrationSelector<'_>,
    ) -> Result<Self, TaxError> {
        let catalog = store::load_catalog_tx(tx, entity_id).await?;
        let regs = list_registrations_with(tx, &catalog, false).await?;
        let selected: Vec<TaxRegistration> =
            regs.into_iter().filter(|r| selector.admits(r)).collect();
        if let (Some(id), true) = (selector.registration_id, selected.is_empty()) {
            return Err(TaxError::NotFound(format!("no active registration '{id}'")));
        }

        let code_owners = if selected.is_empty() {
            HashMap::new()
        } else {
            let reg_ids: Vec<String> = selected.iter().map(|r| r.id.clone()).collect();
            let pack_ids: Vec<String> = selected.iter().map(|r| r.pack_id.clone()).collect();
            let rows = crate::db::observe::query_all(
                tx,
                Statement::from_sql_and_values(
                    DbBackend::Postgres,
                    "SELECT code, pack_id, registration_id::text AS registration_id \
                     FROM tax_codes WHERE is_active AND ( \
                       pack_id = ANY($1::varchar[]) OR \
                       registration_id::text = ANY($2::varchar[]) OR \
                       (pack_id IS NULL AND registration_id IS NULL))",
                    [pack_ids.into(), reg_ids.into()],
                ),
            )
            .await
            .map_err(db_err)?;
            let mut owners = HashMap::with_capacity(rows.len());
            for row in &rows {
                let code: String = row.try_get("", "code").map_err(db_err)?;
                let pack_id: Option<String> = row.try_get("", "pack_id").map_err(db_err)?;
                let registration_id: Option<String> =
                    row.try_get("", "registration_id").map_err(db_err)?;
                owners.insert(
                    code,
                    CodeOwner {
                        pack_id,
                        registration_id,
                    },
                );
            }
            owners
        };

        let mut pinned = Vec::with_capacity(selected.len());
        for reg in selected {
            // The registration resolves against the version it was
            // materialized from — the current one when it still is, else the
            // pinned rows.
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
            pinned.push((reg, descriptor));
        }
        Ok(Self::new(pinned, code_owners))
    }

    /// The active registrations whose pinned pack version chooses a rate from
    /// the item's category (`pack::declares_rate_selection`). Document tax is
    /// determined only for these.
    pub fn determining(&self) -> Vec<&TaxRegistration> {
        self.entries
            .iter()
            .filter(|e| crate::tax::pack::declares_rate_selection(e.provider.descriptor()))
            .map(|e| &e.registration)
            .collect()
    }

    /// The active codes this resolver knows (those owned by its
    /// registrations' packs and registrations, and the hand-authored ones),
    /// by code, with who owns each.
    pub fn active_codes(&self) -> &HashMap<String, CodeOwner> {
        &self.code_owners
    }

    /// This resolver without the other registrations of the same pack and
    /// jurisdiction, and without the codes they own: a document is taxed under
    /// one GSTIN, and the others' codes do not apply to it.
    pub fn only(mut self, registration_id: &str) -> Self {
        let Some((pack, place)) = self
            .entries
            .iter()
            .find(|e| e.registration.id == registration_id)
            .map(|e| {
                let r = &e.registration;
                (r.pack_id.clone(), r.jurisdiction.clone())
            })
        else {
            return self;
        };
        let (kept, others): (Vec<_>, Vec<_>) = self.entries.into_iter().partition(|e| {
            let r = &e.registration;
            r.id == registration_id || r.pack_id != pack || r.jurisdiction != place
        });
        self.entries = kept;
        let others: HashSet<String> = others.into_iter().map(|e| e.registration.id).collect();
        self.code_owners.retain(|_, owner| {
            owner
                .registration_id
                .as_ref()
                .is_none_or(|id| !others.contains(id))
        });
        self
    }

    fn entry(&self, registration_id: &str) -> Result<&ResolverEntry, TaxError> {
        self.entries
            .iter()
            .find(|e| e.registration.id == registration_id)
            .ok_or_else(|| {
                TaxError::NotFound(format!("no active registration '{registration_id}'"))
            })
    }

    /// The context one registration resolves against. `derive_home` fills a
    /// missing home region from the registration number in the provider's
    /// own representation (the `tax/resolve` read); determination passes
    /// both regions itself, in one representation, and derives nothing.
    fn context(
        entry: &ResolverEntry,
        req: &ResolveRequest,
        direction: Option<TaxDirection>,
        derive_home: bool,
    ) -> ResolveContext {
        let reg = &entry.registration;
        let home_region = req.home_region.clone().or_else(|| {
            derive_home
                .then(|| {
                    entry
                        .provider
                        .home_region_from_registration(&reg.registration_number)
                })
                .flatten()
        });
        ResolveContext {
            home_country: Some(registration_country(&reg.jurisdiction)),
            home_region,
            counterparty_country: req.counterparty_country.clone(),
            counterparty_region: req.counterparty_region.clone(),
            direction,
            document_date: req.document_date.clone(),
            item_category: req.item_category.clone(),
            party_treatment: req.party_treatment.clone(),
            reverse_charge: req.reverse_charge,
            home_scheme: req.home_scheme.clone(),
        }
    }

    /// The descriptor of the version a registration is pinned to, when the
    /// resolver holds that registration.
    pub fn descriptor_for(&self, registration_id: &str) -> Option<&PackDescriptor> {
        self.entry(registration_id)
            .ok()
            .map(|e| e.provider.descriptor())
    }

    fn rows(
        &self,
        entry: &ResolverEntry,
        req: &ResolveRequest,
        direction: Option<TaxDirection>,
        derive_home: bool,
    ) -> Vec<ResolveRow> {
        let reg = &entry.registration;
        let rctx = Self::context(entry, req, direction, derive_home);
        entry
            .provider
            .resolve(&reg.jurisdiction, &rctx)
            .into_iter()
            .map(|mut code| {
                // The template's name is the first registration's own.
                code.code.push_str(&reg.code_suffix);
                code.available = match self.code_owners.get(&code.code) {
                    Some(owner) => owns_resolved_code(
                        owner.pack_id.as_deref(),
                        owner.registration_id.as_deref(),
                        &reg.pack_id,
                        &reg.id,
                    ),
                    None => false,
                };
                ResolveRow {
                    registration_id: reg.id.clone(),
                    pack_id: reg.pack_id.clone(),
                    code,
                }
            })
            .collect()
    }

    /// Which of the tenant's materialized codes apply to a supply — asks each
    /// registration `req` selects (`registration_id`, `jurisdiction`; both
    /// absent: all of them) with ONE shared context, the caller's regions
    /// applying to every registration. A missing home region falls back to
    /// the one the registration number encodes.
    pub fn resolve(&self, req: &ResolveRequest) -> Result<Vec<ResolveRow>, TaxError> {
        let direction = validate_request(req)?;
        let selector = RegistrationSelector {
            registration_id: req.registration_id.as_deref(),
            jurisdiction: req.jurisdiction.as_deref(),
        };
        let selected: Vec<&ResolverEntry> = self
            .entries
            .iter()
            .filter(|e| selector.admits(&e.registration))
            .collect();
        if let (Some(id), true) = (&req.registration_id, selected.is_empty()) {
            return Err(TaxError::NotFound(format!("no active registration '{id}'")));
        }
        Ok(selected
            .into_iter()
            .flat_map(|e| self.rows(e, req, direction, true))
            .collect())
    }

    /// Resolve ONE registration with the regions in `req` as that
    /// registration's own (`registration_id` and `jurisdiction` of the
    /// request are ignored). Nothing is derived: a home region left out stays
    /// unknown, so a caller that computes regions in the registration's own
    /// representation (India: two-digit GST state codes) never has them
    /// compared with a region in another one.
    pub fn resolve_for(
        &self,
        registration_id: &str,
        req: &ResolveRequest,
    ) -> Result<Vec<ResolveRow>, TaxError> {
        let direction = validate_request(req)?;
        let entry = self.entry(registration_id)?;
        Ok(self.rows(entry, req, direction, false))
    }

    /// Why the supply `req` describes is outside the document tax of one
    /// registration (its provider's reason token), when it is. Built from
    /// the same context as [`Resolver::resolve_for`]; an unknown registration
    /// or an unparseable direction is not outside the scope.
    pub fn outside_scope_for(
        &self,
        registration_id: &str,
        req: &ResolveRequest,
    ) -> Option<&'static str> {
        let entry = self.entry(registration_id).ok()?;
        let direction = req.direction.as_deref().and_then(TaxDirection::parse);
        let rctx = Self::context(entry, req, direction, false);
        entry
            .provider
            .outside_scope(&entry.registration.jurisdiction, &rctx)
    }
}

/// Resolve which of the tenant's materialized codes apply to a supply —
/// asks each active registration's provider. `registration_id`/`jurisdiction`
/// narrow the set; both absent ⇒ all active registrations answer. A request
/// with no document date is answered for the workspace's today.
pub async fn resolve_tx(
    tx: &DatabaseTransaction,
    entity_id: Option<Uuid>,
    req: &ResolveRequest,
) -> Result<Vec<ResolveRow>, TaxError> {
    validate_request(req)?;
    let mut req = req.clone();
    if req.document_date.is_none() {
        let today = clock::tenant_today(tx).await.map_err(db_err)?;
        req.document_date = Some(today.to_string());
    }
    let selector = RegistrationSelector {
        registration_id: req.registration_id.as_deref(),
        jurisdiction: req.jurisdiction.as_deref(),
    };
    Resolver::load_tx(tx, entity_id, selector)
        .await?
        .resolve(&req)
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
        let map = resolve_account_map(&pack, &overrides, "-29");
        assert_eq!(map["CGST_PAYABLE"], "2150");
        assert_eq!(map["SGST_PAYABLE"], "2120-29");
        let map = resolve_account_map(&pack, &overrides, "");
        // Unmapped roles fall back to the suggested number.
        assert_eq!(map["SGST_PAYABLE"], "2120");
        assert_eq!(map["IGST_PAYABLE"], "2130");
    }

    const IN_REG: &str = "11111111-1111-1111-1111-111111111111";
    const DE_REG: &str = "22222222-2222-2222-2222-222222222222";

    fn registration(
        id: &str,
        pack: &PackDescriptor,
        jurisdiction: &str,
        number: &str,
    ) -> TaxRegistration {
        TaxRegistration {
            id: id.to_string(),
            pack_id: pack.pack_id.clone(),
            pack_version: pack.version.clone(),
            jurisdiction: jurisdiction.to_string(),
            registration_number: number.to_string(),
            code_suffix: String::new(),
            is_default: true,
            account_map: HashMap::new(),
            is_active: true,
            display_name: None,
            registration_label: None,
            pack_type: None,
            active_code_count: 0,
            enabled_at: "2026-11-19T00:00:00+00:00".to_string(),
            disabled_at: None,
            upgraded_from_version: None,
            update_available: false,
        }
    }

    fn owned_by(pack: &PackDescriptor, registration_id: &str) -> HashMap<String, CodeOwner> {
        pack.jurisdictions
            .iter()
            .flat_map(|j| j.codes.iter().map(move |c| c.code.replace("{j}", &j.id)))
            .map(|code| {
                (
                    code,
                    CodeOwner {
                        pack_id: Some(pack.pack_id.clone()),
                        registration_id: Some(registration_id.to_string()),
                    },
                )
            })
            .collect()
    }

    fn descriptor(pack_id: &str) -> PackDescriptor {
        crate::tax::provider::provider(pack_id)
            .unwrap()
            .descriptor()
            .clone()
    }

    /// An India registration (a Maharashtra GSTIN) and a German VAT one.
    fn two_registrations() -> Resolver {
        let india = descriptor("in-gst");
        let germany = descriptor("eu-vat");
        let mut owners = owned_by(&india, IN_REG);
        owners.extend(owned_by(&germany, DE_REG));
        Resolver::new(
            vec![
                (registration(IN_REG, &india, "IN", "27AAACM5586C1Z6"), india),
                (registration(DE_REG, &germany, "DE", "DE123456789"), germany),
            ],
            owners,
        )
    }

    fn codes(rows: &[ResolveRow]) -> Vec<(&str, &str)> {
        rows.iter()
            .map(|r| (r.registration_id.as_str(), r.code.code.as_str()))
            .collect()
    }

    #[test]
    fn resolve_answers_for_every_registration_with_one_shared_context() {
        let resolver = two_registrations();
        let req = ResolveRequest {
            counterparty_country: Some("FR".into()),
            direction: Some("OUTPUT".into()),
            document_date: Some("2026-11-19".into()),
            // An ordinary sale by a regular seller: left unknown, these
            // facts would offer India's zero-rate reverse-charge and
            // bill-of-supply codes as well.
            reverse_charge: Some(false),
            home_scheme: Some("regular".into()),
            ..Default::default()
        };
        let rows = resolver.resolve(&req).unwrap();
        let by_registration = |id: &str| -> Vec<&str> {
            rows.iter()
                .filter(|r| r.registration_id == id)
                .map(|r| r.code.code.as_str())
                .collect()
        };
        // France is abroad for India (export) and for Germany (reverse charge).
        assert_eq!(by_registration(IN_REG), ["EXP0"]);
        assert!(!by_registration(DE_REG).is_empty());
        assert!(rows.iter().all(|r| r.code.available));

        // The selection narrows by registration and by jurisdiction.
        let only_india = ResolveRequest {
            registration_id: Some(IN_REG.into()),
            ..req.clone()
        };
        assert_eq!(
            codes(&resolver.resolve(&only_india).unwrap()),
            [(IN_REG, "EXP0")]
        );
        let only_germany = ResolveRequest {
            jurisdiction: Some("DE".into()),
            ..req.clone()
        };
        assert!(resolver
            .resolve(&only_germany)
            .unwrap()
            .iter()
            .all(|r| r.registration_id == DE_REG));
        let unknown = ResolveRequest {
            registration_id: Some("33333333-3333-3333-3333-333333333333".into()),
            ..req
        };
        assert!(matches!(
            resolver.resolve(&unknown),
            Err(TaxError::NotFound(_))
        ));
    }

    #[test]
    fn resolve_rejects_a_bad_direction_or_date() {
        let resolver = two_registrations();
        for req in [
            ResolveRequest {
                direction: Some("SIDEWAYS".into()),
                ..Default::default()
            },
            ResolveRequest {
                document_date: Some("2026-13-40".into()),
                ..Default::default()
            },
        ] {
            assert!(matches!(
                resolver.resolve(&req),
                Err(TaxError::Validation { .. })
            ));
            assert!(matches!(
                resolver.resolve_for(IN_REG, &req),
                Err(TaxError::Validation { .. })
            ));
        }
    }

    #[test]
    fn resolve_derives_the_home_region_and_resolve_for_never_does() {
        let resolver = two_registrations();
        // The registration number says Maharashtra, in the provider's own
        // letter representation: `resolve` fills the missing home with it.
        let letters = ResolveRequest {
            registration_id: Some(IN_REG.into()),
            counterparty_country: Some("IN".into()),
            counterparty_region: Some("MH".into()),
            ..Default::default()
        };
        let derived = resolver.resolve(&letters).unwrap();
        assert!(derived.iter().all(|r| r.code.supply == "intra_state"));
        // `resolve_for` takes the regions it is given as the registration's
        // own and derives nothing: with the home left out, nothing is
        // compared, so a region in another representation is never matched
        // against a derived one.
        let digits = ResolveRequest {
            counterparty_country: Some("IN".into()),
            counterparty_region: Some("27".into()),
            ..Default::default()
        };
        let unknown = resolver.resolve_for(IN_REG, &digits).unwrap();
        assert!(unknown.iter().all(|r| r.code.supply == "unknown"));
        let known = ResolveRequest {
            home_region: Some("27".into()),
            ..digits
        };
        let intra = resolver.resolve_for(IN_REG, &known).unwrap();
        assert!(intra.iter().all(|r| r.code.supply == "intra_state"));
        assert!(intra.iter().all(|r| r.registration_id == IN_REG));
    }

    #[test]
    fn resolve_for_answers_for_one_registration_in_its_own_country() {
        let resolver = two_registrations();
        let req = ResolveRequest {
            // The request's own selection is ignored: the argument decides.
            registration_id: Some(DE_REG.into()),
            jurisdiction: Some("DE".into()),
            counterparty_country: Some("DE".into()),
            direction: Some("OUTPUT".into()),
            document_date: Some("2026-11-19".into()),
            reverse_charge: Some(false),
            home_scheme: Some("regular".into()),
            ..Default::default()
        };
        // Germany is abroad for the India registration and home for the
        // German one: each classifies against its own country.
        assert_eq!(
            codes(&resolver.resolve_for(IN_REG, &req).unwrap()),
            [(IN_REG, "EXP0")]
        );
        let german = resolver.resolve_for(DE_REG, &req).unwrap();
        assert!(!german.is_empty());
        assert!(german
            .iter()
            .all(|r| r.registration_id == DE_REG && r.code.supply == "domestic"));
        assert!(matches!(
            resolver.resolve_for("33333333-3333-3333-3333-333333333333", &req),
            Err(TaxError::NotFound(_))
        ));
    }

    #[test]
    fn a_code_owned_by_another_registration_is_not_available() {
        let india = descriptor("in-gst");
        let owners = owned_by(&india, DE_REG);
        let resolver = Resolver::new(
            vec![(registration(IN_REG, &india, "IN", "27AAACM5586C1Z6"), india)],
            owners,
        );
        let req = ResolveRequest {
            counterparty_country: Some("DE".into()),
            ..Default::default()
        };
        assert!(resolver
            .resolve_for(IN_REG, &req)
            .unwrap()
            .iter()
            .all(|r| !r.code.available));
        let hand_made = HashMap::from([(
            "EXP0".to_string(),
            CodeOwner {
                pack_id: None,
                registration_id: None,
            },
        )]);
        let resolver = Resolver::new(
            vec![(
                registration(IN_REG, &descriptor("in-gst"), "IN", "27AAACM5586C1Z6"),
                descriptor("in-gst"),
            )],
            hand_made,
        );
        assert!(resolver
            .resolve_for(IN_REG, &req)
            .unwrap()
            .iter()
            .all(|r| !r.code.available));
        assert!(resolver.active_codes().contains_key("EXP0"));
    }

    #[test]
    fn only_registrations_that_choose_rates_are_determining() {
        // The revision before the rate-selection one, as shipped.
        let previous = crate::tax::pack::parse_pack(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/in-gst-2026.1.0.json"
        )))
        .unwrap();
        assert_eq!(previous.version, "2026.1.0");
        let germany = descriptor("eu-vat");
        let resolver = Resolver::new(
            vec![
                (
                    registration(IN_REG, &previous, "IN", "27AAACM5586C1Z6"),
                    previous,
                ),
                (
                    registration(DE_REG, &germany, "DE", "DE123456789"),
                    germany.clone(),
                ),
            ],
            HashMap::new(),
        );
        assert!(resolver.determining().is_empty());

        let bundled = descriptor("in-gst");
        assert_eq!(bundled.version, "2026.4.0");
        let resolver = Resolver::new(
            vec![
                (
                    registration(IN_REG, &bundled, "IN", "27AAACM5586C1Z6"),
                    bundled,
                ),
                (registration(DE_REG, &germany, "DE", "DE123456789"), germany),
            ],
            HashMap::new(),
        );
        let determining = resolver.determining();
        assert_eq!(determining.len(), 1);
        assert_eq!(determining[0].id, IN_REG);
    }

    /// Requirement 6.6: no other bundled pack chooses a rate, so a
    /// registration on any of them leaves the document's tax code to the
    /// caller, and `us-sales-tax` offers nothing for a purchase.
    #[test]
    fn no_other_bundled_pack_is_determining_and_us_sales_tax_offers_no_purchase_codes() {
        let packs = [
            ("eu-vat", "DE", "DE", "DE123456789"),
            ("uk-vat", "GB", "GB", "GB123456789"),
            ("gcc-vat", "AE", "AE", "100000000000003"),
            ("au-nz-gst", "AU", "AU", "51824753556"),
            ("us-sales-tax", "US-CA", "US", "CA-123"),
        ];
        for (pack, jurisdiction, country, number) in packs {
            let d = descriptor(pack);
            assert_eq!(d.version, "2026.2.0", "{pack}");
            let resolver = Resolver::new(
                vec![(registration(DE_REG, &d, jurisdiction, number), d)],
                HashMap::new(),
            );
            assert!(resolver.determining().is_empty(), "{pack}");
            let ask = |direction: Option<&str>| {
                let req = ResolveRequest {
                    counterparty_country: Some(country.into()),
                    direction: direction.map(str::to_string),
                    document_date: Some("2026-11-19".into()),
                    ..Default::default()
                };
                resolver.resolve_for(DE_REG, &req).unwrap()
            };
            let sales = ask(Some("OUTPUT"));
            assert!(!sales.is_empty(), "{pack} offers codes for a sale");
            assert!(
                !ask(None).is_empty(),
                "{pack}: an unknown direction removes nothing"
            );
            let purchases = ask(Some("INPUT"));
            if pack == "us-sales-tax" {
                assert!(
                    purchases.is_empty(),
                    "vendor-charged sales tax is part of the cost"
                );
            } else {
                assert_eq!(
                    codes(&purchases),
                    codes(&sales),
                    "{pack} offers the same codes both ways"
                );
            }
        }
    }

    #[test]
    fn outside_scope_is_asked_of_one_registration_with_the_same_context() {
        let resolver = two_registrations();
        let purchase = ResolveRequest {
            direction: Some("INPUT".into()),
            party_treatment: Some("unregistered".into()),
            counterparty_country: Some("IN".into()),
            ..Default::default()
        };
        assert_eq!(
            resolver.outside_scope_for(IN_REG, &purchase),
            Some("supplier_not_charging_gst")
        );
        assert_eq!(resolver.outside_scope_for(DE_REG, &purchase), None);
        assert_eq!(
            resolver.outside_scope_for("33333333-3333-3333-3333-333333333333", &purchase),
            None
        );
        let sale = ResolveRequest {
            direction: Some("OUTPUT".into()),
            ..purchase.clone()
        };
        assert_eq!(resolver.outside_scope_for(IN_REG, &sale), None);
        let undirected = ResolveRequest {
            direction: None,
            ..purchase
        };
        assert_eq!(resolver.outside_scope_for(IN_REG, &undirected), None);
    }
}
