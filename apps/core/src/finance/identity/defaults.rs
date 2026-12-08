//! Workspace defaults: what a workspace needs before it can raise its first
//! document, namely a numbering series per document kind and an account behind
//! each posting role (spec `standard-layout`, requirement 5).
//!
//! Only what is missing is added. A kind that has any series, active or not,
//! and a role that has any mapping, in any currency, are the workspace's own
//! choice and are left alone. An account number in use by something else is
//! never repurposed. No series asks for approval.
//!
//! The write is one command (`workspace.defaults.apply`) run by the system
//! principal, so it carries a receipt and an audit row. It runs when a company
//! is provisioned and, for existing canonical workspaces, at start-up.

use std::collections::HashSet;

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::accounting::canonical::{self, LaneScope};
use crate::accounting::AccountSpec;
use crate::db::routing::with_tenant_connection;
use crate::db::DbRegistry;
use crate::finance::authorization::{
    capability, open_routing_target, system, ResolvedExecutionContext, ResolvedRoute,
};
use crate::finance::commands::digest;
use crate::finance::commands::envelope::CommandEnvelope;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::types::BusinessId;
use crate::finance::commands::uow::{self, Execution, Invocation};
use crate::finance::commercial::documents::rows as document_rows;
use crate::finance::commercial::documents::types::{
    DocumentKind, FiscalProfile, NumberingScope, SeriesUpsertSpec,
};
use crate::finance::commercial::master_data::account_roles;
use crate::finance::commercial::master_data::types::{AccountRole, AccountRoleSpec};
use crate::workspaces::sql;

use super::types::IdentityError;

/// `workspace.defaults.apply`.
pub const OP_APPLY: &str = "workspace.defaults.apply";

/// The account a role posts to when the workspace has not chosen one.
struct RoleDefault {
    role: AccountRole,
    number: u32,
    name: &'static str,
    kind: &'static str,
    /// An account the starter chart does not have: when its number is taken the
    /// next free one is used. A starter account that was renamed or replaced is
    /// the workspace's own, so its role is left unmapped instead.
    movable: bool,
}

const fn role(
    role: AccountRole,
    number: u32,
    name: &'static str,
    kind: &'static str,
    movable: bool,
) -> RoleDefault {
    RoleDefault {
        role,
        number,
        name,
        kind,
        movable,
    }
}

const ROLES: [RoleDefault; 8] = [
    role(
        AccountRole::ArControl,
        1100,
        "Accounts receivable",
        "ASSET",
        false,
    ),
    role(
        AccountRole::ApControl,
        2000,
        "Accounts payable",
        "LIABILITY",
        false,
    ),
    role(
        AccountRole::RevenueDefault,
        4000,
        "Sales revenue",
        "REVENUE",
        false,
    ),
    role(
        AccountRole::ExpenseDefault,
        6000,
        "Operating expenses",
        "EXPENSE",
        false,
    ),
    role(
        AccountRole::TaxPayable,
        2100,
        "Tax payable",
        "LIABILITY",
        false,
    ),
    role(
        AccountRole::TaxReceivable,
        1400,
        "Recoverable tax",
        "ASSET",
        false,
    ),
    role(
        AccountRole::CustomerAdvance,
        2200,
        "Customer advances",
        "LIABILITY",
        true,
    ),
    role(
        AccountRole::VendorAdvance,
        1450,
        "Vendor advances",
        "ASSET",
        true,
    ),
];

/// (kind, series code, label). The prefix is the code and a separator; with
/// one continuous counter a number is never reused and stays well inside the
/// sixteen characters an Indian GST invoice number allows.
const SERIES: [(DocumentKind, &str, &str); 5] = [
    (DocumentKind::Invoice, "INV", "Invoices"),
    (DocumentKind::Bill, "BIL", "Bills"),
    (DocumentKind::Quote, "QUO", "Quotes"),
    (DocumentKind::CreditNote, "CRN", "Credit notes"),
    (DocumentKind::DebitNote, "DBN", "Debit notes"),
];

const SEPARATORS: [char; 2] = ['-', '/'];

#[derive(Debug, Clone)]
struct Account {
    id: Uuid,
    number: String,
    name: String,
    kind: String,
    active: bool,
}

/// What the workspace already has.
#[derive(Debug, Clone, Default)]
struct Existing {
    accounts: Vec<Account>,
    /// (role, account) for every mapping of the primary book.
    mappings: Vec<(String, Uuid)>,
    /// (document kind, prefix) of every series, active or not.
    series: Vec<(String, String)>,
    /// Default prefixes that already appear on a numbered document.
    used_prefixes: HashSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    Use(Uuid),
    Create(String),
}

#[derive(Debug, Default)]
struct Plan {
    roles: Vec<(AccountRole, Target, &'static str, &'static str)>,
    series: Vec<(DocumentKind, &'static str, &'static str, String)>,
    /// Defaults that could not be added safely, as `what:why`.
    skipped: Vec<String>,
}

impl Plan {
    fn is_empty(&self) -> bool {
        self.roles.is_empty() && self.series.is_empty()
    }

    fn payload(&self, book_id: Uuid) -> Value {
        json!({
            "book_id": book_id.to_string(),
            "account_roles": self.roles.iter().map(|(role, target, ..)| match target {
                Target::Use(id) => json!({"role": role.as_str(), "account_id": id.to_string()}),
                Target::Create(number) => {
                    json!({"role": role.as_str(), "new_account_number": number})
                }
            }).collect::<Vec<_>>(),
            "series": self.series.iter().map(|(kind, code, _, prefix)| json!({
                "kind": kind.as_str(), "code": code, "prefix": prefix,
            })).collect::<Vec<_>>(),
        })
    }
}

fn account_for(existing: &Existing, wanted: &RoleDefault) -> Result<Target, &'static str> {
    // An account already behind another role is spoken for.
    let free = |a: &&Account| !existing.mappings.iter().any(|(_, id)| *id == a.id);
    let number = wanted.number.to_string();
    let same: Vec<&Account> = existing
        .accounts
        .iter()
        .filter(|a| a.kind == wanted.kind && a.name.trim().eq_ignore_ascii_case(wanted.name))
        .collect();
    let usable = same
        .iter()
        .copied()
        .filter(|a| a.active)
        .filter(free)
        .min_by_key(|a| (a.number != number, a.number.clone()));
    if let Some(account) = usable {
        return Ok(Target::Use(account.id));
    }
    if !same.is_empty() {
        return Err("account_inactive_or_used_by_another_role");
    }
    let taken = |n: &str| existing.accounts.iter().any(|a| a.number == n);
    if !taken(&number) {
        return Ok(Target::Create(number));
    }
    if !wanted.movable {
        return Err("account_number_in_use");
    }
    (wanted.number + 1..wanted.number + 50)
        .map(|n| n.to_string())
        .find(|n| !taken(n))
        .map(Target::Create)
        .ok_or("account_number_in_use")
}

fn plan(existing: &Existing) -> Plan {
    let mut plan = Plan::default();
    for wanted in &ROLES {
        if existing
            .mappings
            .iter()
            .any(|(mapped, _)| mapped == wanted.role.as_str())
        {
            continue;
        }
        match account_for(existing, wanted) {
            Ok(target) => plan
                .roles
                .push((wanted.role, target, wanted.name, wanted.kind)),
            Err(why) => plan.skipped.push(format!("{}:{why}", wanted.role.as_str())),
        }
    }
    for (kind, code, label) in SERIES {
        if existing.series.iter().any(|(k, _)| k == kind.as_str()) {
            continue;
        }
        // Document numbers are unique across kinds, so a shared prefix would
        // make a later issue collide.
        let prefix = SEPARATORS
            .iter()
            .map(|separator| format!("{code}{separator}"))
            .find(|p| {
                !existing.series.iter().any(|(_, used)| used == p)
                    && !existing.used_prefixes.contains(p)
            });
        match prefix {
            Some(prefix) => plan.series.push((kind, code, label, prefix)),
            None => plan
                .skipped
                .push(format!("{}:number_prefix_in_use", kind.as_str())),
        }
    }
    plan
}

async fn load(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Uuid,
) -> Result<Existing, sea_orm::DbErr> {
    let mut existing = Existing::default();
    for row in tx
        .query_all(sql(
            "SELECT id, account_number, account_name, account_type::text AS account_type, \
             COALESCE(is_active, TRUE) AS is_active FROM chart_of_accounts",
            vec![],
        ))
        .await?
    {
        existing.accounts.push(Account {
            id: row.try_get("", "id")?,
            number: row.try_get("", "account_number")?,
            name: row.try_get("", "account_name")?,
            kind: row.try_get("", "account_type")?,
            active: row.try_get("", "is_active")?,
        });
    }
    for row in tx
        .query_all(sql(
            "SELECT account_role::text AS account_role, account_id \
             FROM account_role_mappings WHERE book_id = $1::uuid",
            vec![book_id.to_string().into()],
        ))
        .await?
    {
        existing.mappings.push((
            row.try_get("", "account_role")?,
            row.try_get("", "account_id")?,
        ));
    }
    for row in tx
        .query_all(sql(
            "SELECT document_kind::text AS document_kind, prefix::text AS prefix \
             FROM commercial_document_series WHERE entity_id = $1::uuid",
            vec![entity_id.to_string().into()],
        ))
        .await?
    {
        existing.series.push((
            row.try_get("", "document_kind")?,
            row.try_get("", "prefix")?,
        ));
    }
    for (_, code, _) in SERIES {
        for separator in SEPARATORS {
            let prefix = format!("{code}{separator}");
            let used = tx
                .query_one(sql(
                    "SELECT 1 AS used FROM commercial_headers_v2 \
                     WHERE entity_id = $1::uuid AND starts_with(document_number, $2) LIMIT 1",
                    vec![entity_id.to_string().into(), prefix.clone().into()],
                ))
                .await?;
            if used.is_some() {
                existing.used_prefixes.insert(prefix);
            }
        }
    }
    Ok(existing)
}

async fn write(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    book_id: Uuid,
) -> Result<(Value, Vec<BusinessId>), CommandError> {
    let entity_id = inv.context.entity_id();
    let tenant_id = inv.context.tenant_id().to_string();
    // Hold every writer off, then look again: nothing a person adds meanwhile
    // can be overwritten or doubled.
    tx.execute_unprepared(
        "LOCK TABLE chart_of_accounts, account_role_mappings, commercial_document_series \
         IN SHARE ROW EXCLUSIVE MODE",
    )
    .await?;
    let plan = plan(&load(tx, entity_id, book_id).await?);
    let mut ids = Vec::new();
    let mut accounts = Vec::new();
    let mut roles = Vec::new();
    let mut series = Vec::new();
    for (role, target, name, kind) in &plan.roles {
        let account_id = match target {
            Target::Use(id) => *id,
            Target::Create(number) => {
                let id = crate::accounting::insert_chart_account(
                    tx,
                    &tenant_id,
                    &AccountSpec {
                        account_number: number.clone(),
                        account_name: (*name).to_string(),
                        account_type: (*kind).to_string(),
                        is_active: Some(true),
                    },
                )
                .await?;
                accounts.push(number.clone());
                ids.push(BusinessId {
                    kind: "CHART_OF_ACCOUNTS".into(),
                    id: id.to_string(),
                });
                id
            }
        };
        let mapping = account_roles::upsert(
            tx,
            inv,
            &AccountRoleSpec {
                book_id,
                account_role: *role,
                account_id,
                currency: None,
                priority: None,
            },
        )
        .await
        .map_err(|e| e.into_command())?;
        roles.push(role.as_str());
        ids.push(BusinessId {
            kind: "ACCOUNT_ROLE_MAPPING".into(),
            id: mapping.account_role_mapping_id.to_string(),
        });
    }
    for (kind, code, label, prefix) in &plan.series {
        let row = document_rows::upsert_series(
            tx,
            &entity_id,
            &SeriesUpsertSpec {
                kind: *kind,
                code: (*code).to_string(),
                label: (*label).to_string(),
                prefix: prefix.clone(),
                fiscal_profile: FiscalProfile::Strict,
                numbering_scope: NumberingScope::Continuous,
                next_number_start: 1,
                requires_approval: false,
                is_active: true,
            },
        )
        .await
        .map_err(|e| e.into_command())?;
        series.push(kind.as_str());
        ids.push(BusinessId {
            kind: "DOCUMENT_SERIES".into(),
            id: row.series_id.to_string(),
        });
    }
    Ok((
        json!({
            "accounts_created": accounts,
            "roles_mapped": roles,
            "series_created": series,
            "skipped": plan.skipped,
        }),
        ids,
    ))
}

/// The system context for a canonical workspace with an active primary book.
/// `None` for a workspace still on the legacy lane or without a book: its books
/// are not ours to configure.
async fn context_for(
    registry: &DbRegistry,
    tenant_id: Uuid,
) -> Result<Option<ResolvedExecutionContext>, IdentityError> {
    let Some(row) = registry
        .catalog
        .query_one(sql(
            "SELECT t.target_schema_name, t.db_connection_string, e.entity_id, e.organization_id \
             FROM global_catalog.tenants t \
             JOIN global_catalog.legal_entity_directory e ON e.tenant_id = t.id \
             WHERE t.id = $1",
            vec![tenant_id.into()],
        ))
        .await?
    else {
        return Ok(None);
    };
    let route = match row.try_get::<Option<String>>("", "db_connection_string")? {
        Some(dsn) => ResolvedRoute::SiloDsn(dsn),
        None => {
            let schema: String = row.try_get("", "target_schema_name")?;
            ResolvedRoute::PoolSchema(
                crate::identifiers::assert_safe_schema_name(&schema)
                    .map_err(|_| {
                        IdentityError::dependency("stored schema name rejected by the safety gate")
                    })?
                    .to_string(),
            )
        }
    };
    let entity_id: Uuid = row.try_get("", "entity_id")?;
    let organization_id: Uuid = row.try_get("", "organization_id")?;
    let target = open_routing_target(registry, &route)
        .await
        .map_err(|_| IdentityError::dependency("tenant routing unavailable"))?;
    let scope = with_tenant_connection::<LaneScope, IdentityError, _>(registry, target, |tx| {
        Box::pin(async move { Ok(canonical::scope(tx).await?) })
    })
    .await?;
    Ok(match scope {
        LaneScope::Canonical {
            entity_id: local,
            book_id: Some(book_id),
        } if local == entity_id => Some(system::system_context(
            tenant_id,
            entity_id,
            organization_id,
            route,
            book_id,
            &[capability::POLICY_MANAGE],
            "workspace-defaults",
        )),
        _ => None,
    })
}

/// Add whatever defaults the workspace is missing. Returns whether anything was
/// written now; a complete workspace records nothing.
pub async fn apply(registry: &DbRegistry, tenant_id: Uuid) -> Result<bool, IdentityError> {
    let Some(ctx) = context_for(registry, tenant_id).await? else {
        return Ok(false);
    };
    let entity_id = ctx.entity_id();
    let Some(book_id) = ctx.book_id() else {
        return Ok(false);
    };
    let target = open_routing_target(registry, ctx.route())
        .await
        .map_err(|_| IdentityError::dependency("tenant routing unavailable"))?;
    let seen = with_tenant_connection::<Plan, IdentityError, _>(registry, target, move |tx| {
        Box::pin(async move { Ok(plan(&load(tx, entity_id, book_id).await?)) })
    })
    .await?;
    if !seen.skipped.is_empty() {
        tracing::debug!(%tenant_id, skipped = ?seen.skipped, "workspace defaults left to the workspace");
    }
    if seen.is_empty() {
        return Ok(false);
    }
    let payload = seen.payload(book_id);
    let key = format!(
        "workspace-defaults:{}",
        &digest::sha256_hex(&digest::canonical_json(&payload))[..32]
    );
    let envelope = CommandEnvelope {
        command_type: OP_APPLY.to_string(),
        contract_version: 1,
        idempotency_key: key,
        entity_id,
        book_id: Some(book_id),
        target: None,
        payload,
        source_refs: vec![],
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: None,
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    };
    let execution = uow::execute(registry, &ctx, envelope, move |tx, inv| {
        Box::pin(async move {
            let (result, ids) = write(tx, &inv, book_id).await?;
            Ok(uow::succeeded(result, ids, vec![]))
        })
    })
    .await
    .map_err(|error| {
        tracing::warn!(%tenant_id, ?error, "workspace defaults were not applied");
        IdentityError::dependency("workspace defaults were not applied")
    })?;
    Ok(matches!(execution, Execution::Committed { .. }))
}

/// Bring existing workspaces up to date (best effort, at start-up). A workspace
/// that fails is logged and tried again on the next start.
pub async fn sweep(registry: &DbRegistry) {
    let rows = match registry
        .catalog
        .query_all(sql(
            "SELECT t.id FROM global_catalog.tenants t \
             JOIN global_catalog.legal_entity_directory e ON e.tenant_id = t.id \
             WHERE t.db_connection_string IS NULL AND t.status = 'ACTIVE' \
               AND e.status = 'ACTIVE' \
             ORDER BY t.id",
            vec![],
        ))
        .await
    {
        Ok(rows) => rows,
        Err(error) => {
            tracing::warn!(%error, "workspace defaults: could not list workspaces");
            return;
        }
    };
    for row in rows {
        let Ok(tenant_id) = row.try_get::<Uuid>("", "id") else {
            continue;
        };
        if let Err(error) = apply(registry, tenant_id).await {
            tracing::warn!(%tenant_id, %error, "workspace defaults failed; will retry next start");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn account(number: &str, name: &str, kind: &str) -> Account {
        Account {
            id: Uuid::new_v4(),
            number: number.into(),
            name: name.into(),
            kind: kind.into(),
            active: true,
        }
    }

    /// What `write` would leave behind.
    fn applied(mut existing: Existing, plan: &Plan) -> Existing {
        for (role, target, name, kind) in &plan.roles {
            let id = match target {
                Target::Use(id) => *id,
                Target::Create(number) => {
                    let new = account(number, name, kind);
                    let id = new.id;
                    existing.accounts.push(new);
                    id
                }
            };
            existing.mappings.push((role.as_str().to_string(), id));
        }
        for (kind, _, _, prefix) in &plan.series {
            existing
                .series
                .push((kind.as_str().to_string(), prefix.clone()));
        }
        existing
    }

    #[test]
    fn starter_chart_gets_every_role_and_series() {
        let existing = Existing {
            accounts: vec![
                account("1100", "Accounts receivable", "ASSET"),
                account("1300", "Inventory", "ASSET"),
                account("1400", "Recoverable tax", "ASSET"),
                account("2000", "Accounts payable", "LIABILITY"),
                account("2100", "Tax payable", "LIABILITY"),
                account("4000", "Sales revenue", "REVENUE"),
                account("6000", "Operating expenses", "EXPENSE"),
            ],
            ..Existing::default()
        };
        let first = plan(&existing);
        assert_eq!(first.roles.len(), 8);
        assert_eq!(first.series.len(), 5);
        assert!(first.skipped.is_empty());
        assert!(plan(&applied(existing, &first)).is_empty());
    }

    #[test]
    fn a_number_in_use_is_never_repurposed() {
        let theirs = account("1100", "Fixed deposits", "ASSET");
        let advances = account("1450", "Prepaid rent", "ASSET");
        let existing = Existing {
            accounts: vec![theirs.clone(), advances.clone()],
            series: vec![("QUOTE".into(), "INV-".into())],
            ..Existing::default()
        };
        let plan = plan(&existing);
        assert!(!plan
            .roles
            .iter()
            .any(|(r, ..)| *r == AccountRole::ArControl));
        assert!(plan.roles.iter().any(|(r, target, ..)| {
            *r == AccountRole::VendorAdvance && *target == Target::Create("1451".into())
        }));
        assert!(plan
            .series
            .iter()
            .any(|(kind, _, _, prefix)| *kind == DocumentKind::Invoice && prefix == "INV/"));
        assert!(!plan.series.iter().any(|(k, ..)| *k == DocumentKind::Quote));
    }

    fn any_existing() -> impl Strategy<Value = Existing> {
        let names = prop::sample::select(
            ROLES
                .iter()
                .map(|r| (r.name, r.kind))
                .chain([("Something else", "ASSET")])
                .collect::<Vec<_>>(),
        );
        let numbers = prop::sample::select(vec![
            1100u32, 1400, 1450, 1451, 2000, 2100, 2200, 4000, 6000, 7000,
        ]);
        (
            prop::collection::vec((numbers, names, any::<bool>()), 0..12),
            prop::collection::vec((0usize..ROLES.len(), 0usize..12), 0..4),
            prop::collection::vec((0usize..SERIES.len(), 0usize..SERIES.len()), 0..4),
        )
            .prop_map(|(accounts, mappings, series)| {
                let mut existing = Existing::default();
                for (number, (name, kind), active) in accounts {
                    let number = number.to_string();
                    if existing.accounts.iter().any(|a| a.number == number) {
                        continue;
                    }
                    let mut new = account(&number, name, kind);
                    new.active = active;
                    existing.accounts.push(new);
                }
                for (role, at) in mappings {
                    if let Some(a) = existing.accounts.get(at) {
                        existing
                            .mappings
                            .push((ROLES[role].role.as_str().to_string(), a.id));
                    }
                }
                for (kind, prefix) in series {
                    existing.series.push((
                        SERIES[kind].0.as_str().to_string(),
                        format!("{}-", SERIES[prefix].1),
                    ));
                }
                existing
            })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        /// Whatever a workspace has: nothing of its own is replaced or doubled,
        /// no account number is reused, and a second pass adds nothing.
        /// Validates: Requirement 5.1.
        #[test]
        fn only_what_is_missing_is_added_once(existing in any_existing()) {
            let first = plan(&existing);
            for (role, target, name, kind) in &first.roles {
                prop_assert!(!existing.mappings.iter().any(|(m, _)| m == role.as_str()));
                match target {
                    Target::Create(number) => {
                        prop_assert!(!existing.accounts.iter().any(|a| &a.number == number));
                    }
                    Target::Use(id) => {
                        let account = existing.accounts.iter().find(|a| a.id == *id).unwrap();
                        prop_assert!(account.active);
                        prop_assert_eq!(&account.name, name);
                        prop_assert_eq!(&account.kind, kind);
                    }
                }
            }
            for (kind, _, _, prefix) in &first.series {
                prop_assert!(!existing
                    .series
                    .iter()
                    .any(|(k, p)| k == kind.as_str() || p == prefix));
                prop_assert!(prefix.len() + 12 <= 16);
            }
            prop_assert!(plan(&applied(existing, &first)).is_empty());
        }
    }
}
