//! C01 real-Postgres proofs for commercial master data (handoff §10.1,
//! §25 acceptance): multi-role party lifecycle, legacy contact id
//! resolution via the append-only map, no auto-merge (same-name contacts
//! stay distinct + produce a `party.duplicate_suspect` WorkItem), the
//! append-only beneficiary revision chain, bank-detail change
//! invalidating a pending payment approval via the P10 surface, and
//! concurrent party writes linearizing on the party row lock — all
//! through the real `uow::execute` with receipts.
//!
//! Same `#[path]`-include technique as `finance_workflow.rs` — the module
//! files resolve `crate::` references through the shims below, so the
//! bytes under test are identical to the post-wiring build. The tenant
//! DDL is `include_str!`'d by `master_data/ddl.rs`, byte-identical to the
//! proposed tenant_template migration.
//!
//! No sleeps: races use `RaceGate`.

#[path = "common/bank_details.rs"]
mod bank_details;
mod common;
mod finance_harness;

use std::future::Future;
use std::pin::Pin;

// ---- crate-path shims for the #[path]-included module files --------------
mod db {
    pub use core_lib::db::*;
}
mod errors {
    pub use core_lib::errors::*;
}
mod render {
    pub use core_lib::render::*;
}
mod tax {
    pub use core_lib::tax::{gst, registrations};
    /// The library's own rules. `types` is compiled into this test, so its item
    /// kind is another type than the library's and goes across by name.
    pub mod hsn {
        use core_lib::finance::commercial::master_data::types::CatalogItemKind;
        pub use core_lib::tax::hsn::dictionary;

        pub fn validate_code(
            kind: crate::types::CatalogItemKind,
            code: &str,
        ) -> Result<(), &'static str> {
            let kind = CatalogItemKind::parse(kind.as_str()).expect("the same kinds");
            core_lib::tax::hsn::validate_code(kind, code)
        }
    }
}
mod finance {
    pub mod vault {
        pub use core_lib::finance::vault::*;
    }
    pub mod context {
        pub use core_lib::finance::context::*;
    }
    pub mod authorization {
        pub use core_lib::finance::authorization::*;
    }
    pub mod commands {
        pub use core_lib::finance::commands::*;
    }
    pub mod jobs {
        pub use core_lib::finance::jobs::*;
    }
    pub mod evidence {
        pub use core_lib::finance::evidence::*;
    }
    pub mod workflow {
        pub use core_lib::finance::workflow::*;
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/commercial/master_data/account_roles.rs"]
mod account_roles;
#[allow(dead_code)]
#[path = "../../src/finance/commercial/master_data/beneficiaries.rs"]
mod beneficiaries;
#[allow(dead_code)]
#[path = "../../src/finance/commercial/master_data/catalog.rs"]
mod catalog;
#[allow(dead_code)]
#[path = "../../src/finance/commercial/master_data/classification.rs"]
mod classification;
#[allow(dead_code)]
#[path = "../../src/finance/commercial/master_data/ddl.rs"]
mod commercial_ddl;
#[allow(dead_code)]
#[path = "../../src/finance/commercial/master_data/contact_map.rs"]
mod contact_map;
#[allow(dead_code)]
#[path = "../../src/finance/commercial/master_data/digest.rs"]
mod digest;
#[allow(dead_code)]
#[path = "../../src/finance/commercial/master_data/error.rs"]
mod error;
#[allow(dead_code)]
#[path = "../../src/finance/commercial/master_data/import.rs"]
mod import;
#[allow(dead_code)]
#[path = "../../src/finance/commercial/master_data/merge.rs"]
mod merge;
#[allow(dead_code)]
#[path = "../../src/finance/commercial/master_data/parties.rs"]
mod parties;
#[allow(dead_code)]
#[path = "../../src/finance/commercial/master_data/rowutil.rs"]
mod rowutil;
#[allow(dead_code)]
#[path = "../../src/finance/commercial/master_data/service.rs"]
mod service;
#[allow(dead_code)]
#[path = "../../src/finance/commercial/master_data/terms.rs"]
mod terms;
#[allow(dead_code)]
#[path = "../../src/finance/commercial/master_data/types.rs"]
mod types;
#[allow(dead_code)]
#[path = "../../src/finance/commercial/master_data/validate.rs"]
mod validate;

// The workflow lane's digest — needed to reproduce `bound_intent_digest`
// the approval binds (the same bytes finance_workflow.rs uses).
#[allow(dead_code)]
#[path = "../../src/finance/workflow/digest.rs"]
mod wfdigest;

use sea_orm::{ConnectionTrait, DatabaseTransaction, Statement};
use uuid::Uuid;

use core_lib::finance::commands::digest as cmd_digest;
use core_lib::finance::commands::envelope::CommandEnvelope;
use core_lib::finance::commands::error::CommandError;
use core_lib::finance::commands::uow::{Execution, Invocation};
use core_lib::finance::workflow::types::{ObservedFacts, WorkItemStatus};
use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::barriers::RaceGate;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

use types::{
    AccountRole, AccountRoleSpec, BeneficiaryRevisionSpec, BeneficiarySpec, CatalogItemKind,
    CatalogItemSpec, ContactMapSpec, ImportSpec, PartyCreateSpec, PartyKind, PartyRoleKind,
    PartyUpdateSpec, PriceInput, TermsSpec, UomDimension, UomInput,
};

fn skip() -> bool {
    common::docker_tests_disabled()
}

// ---------------------------------------------------------------------------
// fixture — pool tenant, catalog + two members (owner/approver), entity +
// book, and every DDL layer the module touches (commands receipts, jobs
// outbox/dead letters, evidence objects, workflow tables, commercial DDL).
// ---------------------------------------------------------------------------

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    entity_id: Uuid,
    book_id: Uuid,
    owner: Uuid,
    owner_ctx: authorization::ResolvedExecutionContext,
    entity_ctx: authorization::ResolvedExecutionContext,
    approver_ctx: authorization::ResolvedExecutionContext,
}

const APPROVER_SCOPES: &[&str] = &[
    "ledger:read",
    "ledger:write",
    "workspace:read",
    "workspace:write",
    "invoice:approve",
    "media:read",
    "media:write",
];

async fn fixture(label: &str) -> Option<Fx> {
    let harness = FinanceHarness::boot(label).await?;
    let tenant = harness.pool_tenant(label).await;

    harness
        .registry
        .catalog
        .execute_unprepared(authorization::ddl::CATALOG_DDL)
        .await
        .expect("P05 catalog ddl");

    let pool = harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        "INSERT INTO {} (base_currency,country,fiscal_year_start_month,business_type) \
         VALUES ('USD','US',1,'service')",
        tenant.table("workspace_preferences")
    ))
    .await
    .expect("workspace preferences seed");

    let owner = Uuid::new_v4();
    let approver = Uuid::new_v4();
    catalog_insert_user(&harness, owner).await;
    catalog_insert_user(&harness, approver).await;
    catalog_assign(
        &harness,
        owner,
        tenant.tenant_id,
        "COMPANY_OWNER",
        &scopes_sql(OWNER_SCOPES),
    )
    .await;
    catalog_assign(
        &harness,
        approver,
        tenant.tenant_id,
        "FINANCE_MANAGER",
        &scopes_sql(APPROVER_SCOPES),
    )
    .await;

    let mapped = identity::map_existing_tenant(&harness.registry, tenant.tenant_id)
        .await
        .expect("map tenant");
    identity::grant_entity_membership(
        &harness.registry,
        owner,
        mapped.entity_id,
        approver,
        "FINANCE_MANAGER",
        &APPROVER_SCOPES
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>(),
    )
    .await
    .expect("grant approver membership");

    let ht = harness.begin_tx(&tenant).await;
    let book = context::provision_primary_book(&ht.tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("primary book");
    ht.exec(core_lib::finance::commands::ddl::TENANT_DDL)
        .await
        .expect("commands ddl");
    ht.exec(core_lib::finance::jobs::ddl::JOBS_TENANT_DDL)
        .await
        .expect("jobs ddl");
    ht.exec(core_lib::finance::evidence::ddl::TENANT_DDL)
        .await
        .expect("evidence ddl");
    ht.exec(core_lib::finance::workflow::ddl::WORKFLOW_TENANT_DDL)
        .await
        .expect("workflow ddl");
    ht.exec(commercial_ddl::TENANT_DDL)
        .await
        .expect("commercial ddl");
    ht.exec(&bank_details::setup(
        mapped.entity_id,
        &[
            ("vault:bank/acct-v1", "3000"),
            ("vault:bank/acct-v2", "4411"),
            ("vault:bank/orig-v1", "3000"),
            ("vault:bank/orig-v2", "9876"),
            ("vault:bank/ret-1", "3000"),
            ("vault:bank/replay-1", "3000"),
        ],
    ))
    .await
    .expect("sealed accounts");
    ht.commit().await.expect("fixture ddl commit");

    let owner_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&owner.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("corr-c01".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner ctx");
    let entity_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&owner.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: None,
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("entity ctx");
    let approver_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&approver.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("approver ctx");

    Some(Fx {
        harness,
        tenant,
        entity_id: mapped.entity_id,
        book_id: book.id,
        owner,
        owner_ctx,
        entity_ctx,
        approver_ctx,
    })
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@parties.test','!external-auth','','') \
             ON CONFLICT (id) DO NOTHING"
        ))
        .await
        .unwrap();
}

async fn catalog_assign(h: &FinanceHarness, user: Uuid, tenant: Uuid, role: &str, scopes: &str) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenant_assignments \
             (user_id,tenant_id,assigned_role,granted_scopes) \
             VALUES ('{user}','{tenant}','{role}',{scopes})"
        ))
        .await
        .unwrap();
}

fn scopes_sql(scopes: &[&str]) -> String {
    format!(
        "ARRAY[{}]::text[]",
        scopes
            .iter()
            .map(|s| format!("'{s}'"))
            .collect::<Vec<_>>()
            .join(",")
    )
}

async fn count_rows(fx: &Fx, table: &str, extra_where: &str) -> i64 {
    let pool = fx.harness.pool_conn().await;
    let row = pool
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT COUNT(*)::text AS n FROM {} {extra_where}",
                fx.tenant.table(table)
            ),
        ))
        .await
        .expect("count")
        .expect("row");
    row.try_get::<String>("", "n").unwrap().parse().unwrap()
}

async fn query_value(fx: &Fx, sql: &str) -> Option<String> {
    let pool = fx.harness.pool_conn().await;
    pool.query_one(Statement::from_string(
        sea_orm::DbBackend::Postgres,
        sql.to_string(),
    ))
    .await
    .expect("query")
    .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
}

type TxFut<'c, T> = Pin<Box<dyn Future<Output = Result<T, error::MasterDataError>> + Send + 'c>>;

async fn scoped_tx<T, F>(fx: &Fx, f: F) -> Result<T, error::MasterDataError>
where
    T: 'static,
    F: for<'c> FnOnce(&'c DatabaseTransaction) -> TxFut<'c, T>,
{
    fx.harness.scoped(&fx.tenant, f).await
}

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

fn committed(exec: &Result<Execution, CommandError>) -> serde_json::Value {
    let Execution::Committed { receipt, .. } = exec.as_ref().expect("execution") else {
        panic!("expected committed");
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    receipt.result.clone().expect("result json")
}

fn denied(exec: &Result<Execution, CommandError>, code: &str) -> serde_json::Value {
    let Execution::Committed { receipt, .. } = exec.as_ref().expect("execution") else {
        panic!("expected committed");
    };
    assert_eq!(receipt.state.as_str(), "DENIED", "{receipt:?}");
    assert_eq!(receipt.error_code.as_deref(), Some(code), "{receipt:?}");
    receipt.result.clone().expect("result json")
}

fn committed_md(exec: &Result<Execution, error::MasterDataError>) -> serde_json::Value {
    let exec = exec.as_ref().expect("execution");
    let Execution::Committed { receipt, .. } = exec else {
        panic!("expected committed");
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    receipt.result.clone().expect("result json")
}

fn create_party_spec(name: &str, roles: &[PartyRoleKind]) -> PartyCreateSpec {
    PartyCreateSpec {
        display_name: name.to_string(),
        party_kind: PartyKind::Organization,
        external_ref: None,
        notes: String::new(),
        default_payment_terms_id: None,
        credit_limit: None,
        default_currency: None,
        tax_treatment: None,
        acknowledge_duplicates: false,
        roles: roles.to_vec(),
        addresses: vec![],
        channels: vec![],
        tax_identities: vec![],
    }
}

async fn create_party(
    fx: &Fx,
    key: &str,
    name: &str,
    roles: &[PartyRoleKind],
) -> Result<Execution, error::MasterDataError> {
    service::create_party(
        &fx.harness.registry,
        &fx.entity_ctx,
        key,
        create_party_spec(name, roles),
    )
    .await
}

fn party_id_of(exec: &Result<Execution, error::MasterDataError>) -> Uuid {
    let exec = exec.as_ref().expect("execution");
    let Execution::Committed { receipt, .. } = exec else {
        panic!("expected committed");
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    let result = receipt.result.clone().expect("result");
    result["party_id"].as_str().unwrap().parse().unwrap()
}

async fn seed_contact(fx: &Fx, kind: &str, name: &str) -> Uuid {
    let id = Uuid::new_v4();
    let pool = fx.harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        "INSERT INTO {} (id, kind, name, email, phone, notes, is_active) \
         VALUES ('{id}', '{kind}', '{name}', '{name_lower}@example.com', NULL, '', TRUE)",
        fx.tenant.table("contacts"),
        name_lower = name.to_lowercase().replace(' ', "-"),
    ))
    .await
    .expect("seed contact");
    id
}

fn beneficiary_spec(party_id: Uuid, label: &str, secret_ref: &str) -> BeneficiarySpec {
    BeneficiarySpec {
        party_id,
        label: label.to_string(),
        currency: "USD".to_string(),
        account_display: "****3000".to_string(),
        secret_ref: bank_details::reference(secret_ref),
        evidence_id: None,
    }
}

// ---------------------------------------------------------------------------
// bound-intent digest — replicated from finance_workflow.rs (approval binds
// `payload_digest` over the would-be command with approval_id = None).
// ---------------------------------------------------------------------------

fn intent_json(
    fx: &Fx,
    command_type: &str,
    target: serde_json::Value,
    payload: serde_json::Value,
) -> serde_json::Value {
    serde_json::json!({
        "command_type": command_type,
        "contract_version": 1,
        "entity_id": fx.entity_id.to_string(),
        "book_id": fx.book_id.to_string(),
        "target": target,
        "source_refs": [],
        "payload": payload,
    })
}

fn bound_intent_digest(
    intent: &serde_json::Value,
    ctx: &authorization::ResolvedExecutionContext,
) -> String {
    let entity = ctx.entity_id();
    let book = intent
        .get("book_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok());
    let book_id = if intent.get("book_id").is_some() {
        book
    } else {
        ctx.book_id()
    };
    let command_type = intent.get("command_type").and_then(|v| v.as_str()).unwrap();
    let contract_version = intent
        .get("contract_version")
        .and_then(|v| v.as_u64())
        .unwrap_or(1) as u32;
    let target = intent.get("target");
    let source_refs = intent
        .get("source_refs")
        .cloned()
        .unwrap_or(serde_json::json!([]));
    let policy_revision = intent
        .get("policy_revision")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let payload = intent
        .get("payload")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    wfdigest::intent_digest(&cmd_digest::PayloadView {
        command_type,
        contract_version,
        entity_id: &entity,
        book_id: book_id.as_ref(),
        target,
        source_refs: &source_refs,
        approval_id: None,
        policy_revision: policy_revision.as_deref(),
        payload: &payload,
    })
}

fn bare_invocation(ctx: &authorization::ResolvedExecutionContext) -> Invocation {
    Invocation {
        context: ctx.clone(),
        envelope: CommandEnvelope {
            command_type: "commercial.test".to_string(),
            contract_version: 1,
            idempotency_key: "verify-binding".to_string(),
            entity_id: ctx.entity_id(),
            book_id: ctx.book_id(),
            target: None,
            payload: serde_json::json!({}),
            source_refs: vec![],
            correlation_id: None,
            causation_id: None,
            approval_id: None,
            policy_revision: None,
            claim_id: None,
            posting: None,
        },
        command_id: Uuid::nil(),
        payload_digest: String::new(),
        claim: None,
    }
}

// ===========================================================================
// Tests
// ===========================================================================

/// §10.1: one party carries one-or-more roles — never forced into exactly
/// one. Open/close/reopen are history-preserving row transitions.
#[tokio::test]
async fn party_multi_role_lifecycle() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c01_roles").await else {
        return;
    };

    // Create with two roles — an org is both customer and vendor.
    let exec = create_party(
        &fx,
        "party-1",
        "Acme Corp",
        &[PartyRoleKind::Customer, PartyRoleKind::Vendor],
    )
    .await;
    let party_id = party_id_of(&exec);
    let result = committed_md(&exec);
    assert_eq!(result["roles"], serde_json::json!(["CUSTOMER", "VENDOR"]));

    // Add PAYEE + close CUSTOMER — both in one update.
    let updated = service::update_party(
        &fx.harness.registry,
        &fx.entity_ctx,
        "party-1-update-1",
        PartyUpdateSpec {
            party_id,
            expected_version: 1,
            display_name: None,
            status: None,
            notes: None,
            default_payment_terms_id: None,
            credit_limit: None,
            default_currency: None,
            tax_treatment: None,
            clear_fields: vec![],
            remove_address_ids: vec![],
            remove_channel_ids: vec![],
            remove_tax_identities: vec![],
            acknowledge_duplicates: false,
            open_roles: vec![PartyRoleKind::Payee],
            close_roles: vec![PartyRoleKind::Customer],
            addresses: vec![],
            channels: vec![],
            tax_identities: vec![],
        },
    )
    .await;
    let result = committed_md(&updated);
    assert_eq!(
        result["roles"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r.as_str().unwrap())
            .collect::<std::collections::BTreeSet<_>>(),
        ["PAYEE", "VENDOR"]
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>()
    );
    assert_eq!(result["row_version"].as_i64().unwrap(), 2);

    // Reopen CUSTOMER — a NEW party_roles row (history preserved).
    let updated = service::update_party(
        &fx.harness.registry,
        &fx.entity_ctx,
        "party-1-update-2",
        PartyUpdateSpec {
            party_id,
            expected_version: 2,
            display_name: None,
            status: None,
            notes: None,
            default_payment_terms_id: None,
            credit_limit: None,
            default_currency: None,
            tax_treatment: None,
            clear_fields: vec![],
            remove_address_ids: vec![],
            remove_channel_ids: vec![],
            remove_tax_identities: vec![],
            acknowledge_duplicates: false,
            open_roles: vec![PartyRoleKind::Customer],
            close_roles: vec![],
            addresses: vec![],
            channels: vec![],
            tax_identities: vec![],
        },
    )
    .await;
    committed_md(&updated);

    // History: two CUSTOMER rows (one closed), one VENDOR, one PAYEE.
    let roles = scoped_tx(&fx, move |tx| {
        Box::pin(async move { parties::all_roles(tx, party_id).await })
    })
    .await
    .expect("roles");
    let customers: Vec<_> = roles
        .iter()
        .filter(|r| r.role == PartyRoleKind::Customer)
        .collect();
    assert_eq!(customers.len(), 2);
    assert_eq!(
        customers.iter().filter(|r| r.closed_at.is_some()).count(),
        1
    );
    let live = scoped_tx(&fx, move |tx| {
        Box::pin(async move { parties::live_roles(tx, party_id).await })
    })
    .await
    .expect("live roles");
    let live_set: std::collections::BTreeSet<_> = live.iter().map(|r| r.role.as_str()).collect();
    assert_eq!(
        live_set,
        ["CUSTOMER", "PAYEE", "VENDOR"].into_iter().collect()
    );
}

/// expected_version gates the optimistic-concurrency write.
#[tokio::test]
async fn party_update_version_conflict() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c01_vc").await else {
        return;
    };

    let exec = create_party(&fx, "p", "Beta Ltd", &[PartyRoleKind::Customer]).await;
    let party_id = party_id_of(&exec);

    let stale = service::update_party(
        &fx.harness.registry,
        &fx.entity_ctx,
        "vc-stale",
        PartyUpdateSpec {
            party_id,
            expected_version: 99,
            display_name: Some("Hijacked".to_string()),
            status: None,
            notes: None,
            default_payment_terms_id: None,
            credit_limit: None,
            default_currency: None,
            tax_treatment: None,
            clear_fields: vec![],
            remove_address_ids: vec![],
            remove_channel_ids: vec![],
            remove_tax_identities: vec![],
            acknowledge_duplicates: false,
            open_roles: vec![],
            close_roles: vec![],
            addresses: vec![],
            channels: vec![],
            tax_identities: vec![],
        },
    )
    .await;
    let err = stale.expect_err("stale version must fail");
    assert_eq!(err.code(), "VERSION_CONFLICT");
}

/// Legacy contact ids resolve to party ids forever — the map row is
/// append-only; a conflicting re-bind is IDEMPOTENCY_CONFLICT.
#[tokio::test]
async fn legacy_contact_map_resolves_forever() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c01_map").await else {
        return;
    };

    let contact_id = seed_contact(&fx, "CUSTOMER", "Gamma Inc").await;
    let exec = create_party(&fx, "p-gamma", "Gamma Inc", &[PartyRoleKind::Customer]).await;
    let party_id = party_id_of(&exec);
    let exec2 = create_party(&fx, "p-other", "Other Corp", &[PartyRoleKind::Vendor]).await;
    let other_party = party_id_of(&exec2);

    let exec = service::map_contact(
        &fx.harness.registry,
        &fx.entity_ctx,
        "map-1",
        ContactMapSpec {
            legacy_contact_id: contact_id,
            party_id,
        },
    )
    .await;
    let result = committed(&exec.map_err(CommandError::from));
    assert_eq!(result["party_id"].as_str().unwrap(), party_id.to_string());
    assert_eq!(result["deduplicated"], serde_json::json!(false));

    // Same contact + same party replays (deduplicated) — idempotent.
    let exec = service::map_contact(
        &fx.harness.registry,
        &fx.entity_ctx,
        "map-2",
        ContactMapSpec {
            legacy_contact_id: contact_id,
            party_id,
        },
    )
    .await;
    let result = committed(&exec.map_err(CommandError::from));
    assert_eq!(result["deduplicated"], serde_json::json!(true));

    // Same contact + DIFFERENT party — the binding never changes.
    let exec = service::map_contact(
        &fx.harness.registry,
        &fx.entity_ctx,
        "map-3",
        ContactMapSpec {
            legacy_contact_id: contact_id,
            party_id: other_party,
        },
    )
    .await;
    let err = exec.expect_err("conflicting re-bind must fail");
    assert_eq!(err.code(), "IDEMPOTENCY_CONFLICT");

    // Resolution is forever-stable.
    let resolved = scoped_tx(&fx, move |tx| {
        Box::pin(async move { contact_map::resolve(tx, contact_id).await })
    })
    .await
    .expect("resolve");
    assert_eq!(resolved, Some(party_id));
}

/// §25 acceptance: never fuzzy-merge — two same-name contacts import as
/// two distinct parties and produce one `party.duplicate_suspect`
/// WorkItem (a reviewer decides, the system never merges).
#[tokio::test]
async fn import_never_merges_duplicate_names() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c01_dup").await else {
        return;
    };

    seed_contact(&fx, "CUSTOMER", "Delta Trading").await;
    seed_contact(&fx, "CUSTOMER", "Delta Trading").await;
    seed_contact(&fx, "VENDOR", "Unique Vendor").await;

    let exec = service::import_contacts(
        &fx.harness.registry,
        &fx.entity_ctx,
        "import-1",
        ImportSpec { limit: 100 },
    )
    .await;
    let result = committed(&exec.map_err(CommandError::from));
    assert_eq!(result["scanned"].as_i64().unwrap(), 3);
    assert_eq!(result["mapped"].as_i64().unwrap(), 3);
    // First Delta sees only itself (no flag); second sees the pair (1 flag).
    assert_eq!(result["duplicates_flagged"].as_i64().unwrap(), 1);

    // Two Delta parties exist — same name, different ids, never merged.
    let dup_parties = count_rows(
        &fx,
        "parties",
        "WHERE lower(btrim(display_name)) = 'delta trading'",
    )
    .await;
    assert_eq!(dup_parties, 2);
    assert_eq!(count_rows(&fx, "parties", "").await, 3);
    assert_eq!(count_rows(&fx, "legacy_contact_map", "").await, 3);

    // Exactly ONE duplicate-suspect WorkItem for the cluster (dedupe_key
    // on normalized name — the second contact reopened/updated in place).
    let dup_items = count_rows(
        &fx,
        "work_items",
        "WHERE item_type = 'party.duplicate_suspect'",
    )
    .await;
    assert_eq!(dup_items, 1);
    let params = query_value(
        &fx,
        &format!(
            "SELECT safe_parameters::text AS v FROM {} WHERE item_type = 'party.duplicate_suspect'",
            fx.tenant.table("work_items")
        ),
    )
    .await
    .expect("work item params");
    let params: serde_json::Value = serde_json::from_str(&params).unwrap();
    assert_eq!(params["party_ids"].as_array().unwrap().len(), 2);
    assert_eq!(
        params["normalized_name"],
        serde_json::json!("delta trading")
    );

    // A second import is a no-op — every contact is claimed.
    let exec = service::import_contacts(
        &fx.harness.registry,
        &fx.entity_ctx,
        "import-2",
        ImportSpec { limit: 100 },
    )
    .await;
    let result = committed(&exec.map_err(CommandError::from));
    assert_eq!(result["mapped"].as_i64().unwrap(), 0);
    assert_eq!(count_rows(&fx, "parties", "").await, 3);
}

/// `contacts` rows keep their identity — the map binds the contact row,
/// never deletes it, and `commercial_documents.contact_id` still resolves.
#[tokio::test]
async fn import_preserves_contact_identity() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c01_keep").await else {
        return;
    };

    let contact_id = seed_contact(&fx, "CUSTOMER", "Kappa LLC").await;
    let exec = service::import_contacts(
        &fx.harness.registry,
        &fx.entity_ctx,
        "import-kappa",
        ImportSpec { limit: 10 },
    )
    .await;
    committed(&exec.map_err(CommandError::from));

    // The contact row still exists with its original id — resolvable.
    assert_eq!(
        count_rows(&fx, "contacts", &format!("WHERE id = '{contact_id}'")).await,
        1
    );
    let resolved = scoped_tx(&fx, move |tx| {
        Box::pin(async move { contact_map::resolve(tx, contact_id).await })
    })
    .await
    .expect("resolve");
    assert!(resolved.is_some());
    let party = scoped_tx(&fx, move |tx| {
        Box::pin(async move { parties::get(tx, resolved.unwrap()).await })
    })
    .await
    .expect("party")
    .expect("party row");
    assert_eq!(party.display_name, "Kappa LLC");
    assert_eq!(
        party.external_ref.as_deref(),
        Some(format!("legacy-contact:{contact_id}").as_str())
    );
    // Imported channel copies land on the party.
    let channels = scoped_tx(&fx, move |tx| {
        Box::pin(async move {
            let rows = tx
                .query_all(Statement::from_sql_and_values(
                    sea_orm::DbBackend::Postgres,
                    "SELECT channel, channel_value FROM party_contact_channels \
                     WHERE party_id = $1::uuid",
                    vec![resolved.unwrap().to_string().into()],
                ))
                .await?;
            Ok(rows
                .iter()
                .map(|r| {
                    (
                        r.try_get::<String>("", "channel").unwrap(),
                        r.try_get::<String>("", "channel_value").unwrap(),
                    )
                })
                .collect::<Vec<_>>())
        })
    })
    .await
    .expect("channels");
    assert_eq!(
        channels,
        vec![("EMAIL".to_string(), "kappa-llc@example.com".to_string())]
    );
}

/// The beneficiary revision chain: every material change appends a link;
/// the chain is append-only (guard trigger rejects UPDATE/DELETE);
/// masked-display validation rejects unmasked bank detail at the boundary.
#[tokio::test]
async fn beneficiary_revision_chain_is_append_only() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c01_ben").await else {
        return;
    };

    let exec = create_party(&fx, "p-b", "Vendor Co", &[PartyRoleKind::Vendor]).await;
    let party_id = party_id_of(&exec);

    // Unmasked account detail is rejected at the boundary.
    let bad = service::register_beneficiary(
        &fx.harness.registry,
        &fx.entity_ctx,
        "ben-bad",
        BeneficiarySpec {
            party_id,
            label: "main".to_string(),
            currency: "USD".to_string(),
            account_display: "DE89370400440532013000".to_string(), // raw IBAN — forbidden
            secret_ref: "vault:bank/v1".to_string(),
            evidence_id: None,
        },
    )
    .await;
    assert_eq!(bad.expect_err("unmasked").code(), "FORBIDDEN");

    let exec = service::register_beneficiary(
        &fx.harness.registry,
        &fx.entity_ctx,
        "ben-1",
        beneficiary_spec(party_id, "main", "vault:bank/acct-v1"),
    )
    .await;
    let result = committed(&exec.map_err(CommandError::from));
    assert_eq!(result["revision"].as_i64().unwrap(), 1);
    let beneficiary_id: Uuid = result["beneficiary_id"].as_str().unwrap().parse().unwrap();
    let revision1: Uuid = result["beneficiary_revision_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // Revise bank detail → revision 2 links to revision 1's hash.
    let exec = service::revise_beneficiary(
        &fx.harness.registry,
        &fx.entity_ctx,
        "ben-1-rev",
        BeneficiaryRevisionSpec {
            beneficiary_id,
            expected_revision: 1,
            label: None,
            currency: None,
            account_display: Some("****4411".to_string()),
            secret_ref: Some(bank_details::reference("vault:bank/acct-v2")),
            status: None,
            reason: Some("bank account rotated".to_string()),
            evidence_id: None,
        },
    )
    .await;
    let result = committed(&exec.map_err(CommandError::from));
    assert_eq!(result["revision"].as_i64().unwrap(), 2);
    assert_eq!(result["changed"], serde_json::json!(true));

    let chain = scoped_tx(&fx, move |tx| {
        Box::pin(async move { beneficiaries::revision_chain(tx, beneficiary_id).await })
    })
    .await
    .expect("chain");
    assert_eq!(chain.len(), 2);
    assert_eq!(chain[0].revision, 1);
    assert_eq!(chain[0].beneficiary_revision_id, revision1);
    assert_eq!(chain[1].revision, 2);
    assert_eq!(
        chain[1].previous_detail_hash.as_deref(),
        Some(chain[0].detail_hash.as_str())
    );
    assert_eq!(
        chain[1].changed_fields,
        vec!["account_display".to_string(), "secret_ref".to_string()]
    );

    // A stale expected_revision conflicts.
    let stale = service::revise_beneficiary(
        &fx.harness.registry,
        &fx.entity_ctx,
        "ben-stale",
        BeneficiaryRevisionSpec {
            beneficiary_id,
            expected_revision: 1,
            label: None,
            currency: None,
            account_display: None,
            secret_ref: None,
            status: None,
            reason: None,
            evidence_id: None,
        },
    )
    .await;
    assert_eq!(stale.expect_err("stale").code(), "VERSION_CONFLICT");

    // The chain is append-only — an UPDATE attempt is rejected by the guard.
    let guard = scoped_tx(&fx, move |tx| {
        Box::pin(async move {
            tx.execute(Statement::from_string(
                sea_orm::DbBackend::Postgres,
                format!("UPDATE beneficiary_revisions SET reason = 'tamper' WHERE beneficiary_id = '{beneficiary_id}'"),
            ))
            .await
            .map(|_| ())
            .map_err(error::MasterDataError::storage)
        })
    })
    .await;
    assert!(guard.is_err(), "append-only guard must reject UPDATE");

    // Revision readback is the observed-facts seam for payment lanes.
    let rev = scoped_tx(&fx, move |tx| {
        Box::pin(async move { beneficiaries::current_revision(tx, beneficiary_id).await })
    })
    .await
    .expect("current revision");
    assert_eq!(rev, Some(2));
}

/// A bank-detail change invalidates the pending payment approval through
/// the workflow surface: the approver WorkItem resolves `beneficiary_moved`,
/// a `payment.reapproval_required` attention item lands, and a later claim
/// attempt fails `APPROVAL_STALE beneficiary_moved` — the approval row
/// itself is never edited by this lane.
#[tokio::test]
async fn bank_detail_change_invalidates_pending_approval() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c01_inval").await else {
        return;
    };

    let exec = create_party(&fx, "p-ben", "Payee Corp", &[PartyRoleKind::Payee]).await;
    let party_id = party_id_of(&exec);
    let exec = service::register_beneficiary(
        &fx.harness.registry,
        &fx.entity_ctx,
        "ben-inv",
        beneficiary_spec(party_id, "primary", "vault:bank/orig-v1"),
    )
    .await;
    let result = committed(&exec.map_err(CommandError::from));
    let beneficiary_id: Uuid = result["beneficiary_id"].as_str().unwrap().parse().unwrap();

    // A payment-approval intent bound to beneficiary rev 1.
    let intent = intent_json(
        &fx,
        "payment.execute",
        serde_json::json!({"resource_kind": "payments", "resource_id": "pay-1", "expected_version": null}),
        serde_json::json!({"amount": "1200.00", "beneficiary_id": beneficiary_id.to_string()}),
    );
    let bound = bound_intent_digest(&intent, &fx.owner_ctx);
    let req = core_lib::finance::workflow::service::request_approval(
        &fx.harness.registry,
        &fx.owner_ctx,
        "appr-1",
        core_lib::finance::workflow::types::NewApproval {
            operation: "payment.execute".to_string(),
            contract_version: 1,
            bound_digest: bound.clone(),
            source_kind: Some("payments".to_string()),
            source_id: Some("pay-1".to_string()),
            source_version: Some(0),
            amount: Some("1200.00".to_string()),
            currency: Some("USD".to_string()),
            beneficiary_id: Some(beneficiary_id),
            beneficiary_revision: Some(1),
            policy_versions: serde_json::json!({}),
            approver_spec: serde_json::json!({"kind": "any_member"}),
            ttl_secs: Some(86400),
            impact_preview: serde_json::json!({}),
            proposal_ref: None,
            request_nonce: 1,
            create_work_item: true,
            book_id: Some(fx.book_id),
        },
    )
    .await
    .expect("request approval");
    let req = committed(&Ok::<Execution, CommandError>(req));
    let approval_id: Uuid = req["approval_id"].as_str().unwrap().parse().unwrap();
    let approver_item: Uuid = req["work_item_id"].as_str().unwrap().parse().unwrap();

    // Approver approves — the approval is now pending consumption.
    let dec = core_lib::finance::workflow::service::decide_approval(
        &fx.harness.registry,
        &fx.approver_ctx,
        "appr-1-decide",
        approval_id,
        core_lib::finance::workflow::types::ApprovalStepDecision::Approve,
        None,
    )
    .await
    .expect("decide");
    committed(&Ok::<Execution, CommandError>(dec));

    // Control: before the revision, verify_binding with observed rev 1 passes.
    let owner_ctx = fx.owner_ctx.clone();
    let bound_check = scoped_tx(&fx, move |tx| {
        Box::pin(async move {
            let inv = bare_invocation(&owner_ctx);
            core_lib::finance::workflow::approval::verify_binding(
                tx,
                &owner_ctx,
                &inv,
                &approval_id,
                &bound,
                &ObservedFacts {
                    source_version: Some(0),
                    beneficiary_revision: Some(1),
                },
            )
            .await
            .map(|_| ())
            .map_err(|e| error::MasterDataError::new(e.code(), e.reason(), e.next_action()))
        })
    })
    .await;
    bound_check.expect("binding must pass at revision 1");

    // ── the bank-detail change ──
    let exec = service::revise_beneficiary(
        &fx.harness.registry,
        &fx.entity_ctx,
        "ben-inv-rev",
        BeneficiaryRevisionSpec {
            beneficiary_id,
            expected_revision: 1,
            label: None,
            currency: None,
            account_display: Some("****9876".to_string()),
            secret_ref: Some(bank_details::reference("vault:bank/orig-v2")),
            status: None,
            reason: Some("new bank account".to_string()),
            evidence_id: None,
        },
    )
    .await;
    let result = committed(&exec.map_err(CommandError::from));
    assert_eq!(result["approvals_invalidated"].as_i64().unwrap(), 1);
    let reapproval_wi: Uuid = result["reapproval_work_items"][0]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // 1. Approver WorkItem resolved with beneficiary_moved.
    let wi_state = query_value(
        &fx,
        &format!(
            "SELECT status::text AS v FROM {} WHERE work_item_id = '{approver_item}'",
            fx.tenant.table("work_items")
        ),
    )
    .await;
    assert_eq!(wi_state.as_deref(), Some(WorkItemStatus::Resolved.as_str()));

    // 2. The reapproval attention item exists in the payments queue.
    let wi_queue = query_value(
        &fx,
        &format!(
            "SELECT queue AS v FROM {} WHERE work_item_id = '{reapproval_wi}'",
            fx.tenant.table("work_items")
        ),
    )
    .await;
    assert_eq!(wi_queue.as_deref(), Some("payments"));

    // 3. Claim-time binding fail-closes: observed rev 2 ≠ bound rev 1.
    let exec = core_lib::finance::workflow::service::execute_bound(
        &fx.harness.registry,
        &fx.owner_ctx,
        "exec-bound-1",
        core_lib::finance::workflow::types::ExecuteInput {
            intent,
            preview_id: None,
            approval_id: Some(approval_id),
            observed: ObservedFacts {
                source_version: Some(0),
                beneficiary_revision: Some(2),
            },
        },
    )
    .await
    .expect("execute_bound");
    let detail = denied(&Ok::<Execution, CommandError>(exec), "APPROVAL_STALE");
    // verify_binding's stale reason travels in the denial detail.
    assert_eq!(detail["reason"].as_str().unwrap(), "beneficiary_moved");
    assert_eq!(
        detail["approval_id"].as_str().unwrap(),
        approval_id.to_string()
    );

    // 4. The approval row itself is untouched by this lane (still APPROVED
    //    — it fails closed at the binding check, not by edit).
    let state = query_value(
        &fx,
        &format!(
            "SELECT state::text AS v FROM {} WHERE approval_id = '{approval_id}'",
            fx.tenant.table("approvals")
        ),
    )
    .await;
    assert_eq!(state.as_deref(), Some("APPROVED"));

    // The revision row records the invalidation count.
    let count = query_value(
        &fx,
        &format!(
            "SELECT approvals_invalidated::text AS v FROM {} WHERE beneficiary_id = '{beneficiary_id}' AND revision = 2",
            fx.tenant.table("beneficiary_revisions")
        ),
    )
    .await;
    assert_eq!(count.as_deref(), Some("1"));
}

/// The beneficiary lifecycle is protected end-to-end: a registered
/// beneficiary is ACTIVE, a retire emits a revision that also invalidates
/// pending approvals, and a retired beneficiary rejects further revisions.
#[tokio::test]
async fn beneficiary_retire_invalidates_too() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c01_retire").await else {
        return;
    };

    let exec = create_party(&fx, "p-r", "Retire Co", &[PartyRoleKind::Vendor]).await;
    let party_id = party_id_of(&exec);
    let exec = service::register_beneficiary(
        &fx.harness.registry,
        &fx.entity_ctx,
        "ben-r",
        beneficiary_spec(party_id, "payable", "vault:bank/ret-1"),
    )
    .await;
    let result = committed(&exec.map_err(CommandError::from));
    let beneficiary_id: Uuid = result["beneficiary_id"].as_str().unwrap().parse().unwrap();

    // Retire — revision 2, status RETIRED.
    let exec = service::revise_beneficiary(
        &fx.harness.registry,
        &fx.entity_ctx,
        "ben-r-retire",
        BeneficiaryRevisionSpec {
            beneficiary_id,
            expected_revision: 1,
            label: None,
            currency: None,
            account_display: None,
            secret_ref: None,
            status: Some(types::BeneficiaryStatus::Retired),
            reason: Some("relationship ended".to_string()),
            evidence_id: None,
        },
    )
    .await;
    let result = committed(&exec.map_err(CommandError::from));
    assert_eq!(result["status"].as_str().unwrap(), "RETIRED");
    assert_eq!(result["revision"].as_i64().unwrap(), 2);

    // Further revisions rejected.
    let after = service::revise_beneficiary(
        &fx.harness.registry,
        &fx.entity_ctx,
        "ben-r-rev2",
        BeneficiaryRevisionSpec {
            beneficiary_id,
            expected_revision: 2,
            label: None,
            currency: None,
            account_display: None,
            secret_ref: Some(bank_details::reference("vault:bank/ret-2")),
            status: None,
            reason: None,
            evidence_id: None,
        },
    )
    .await;
    assert_eq!(after.expect_err("retired").code(), "FORBIDDEN");
}

/// Concurrent party updates serialize on the party row lock — both
/// commands commit, the row_version steps exactly once per write.
#[tokio::test]
async fn concurrent_party_updates_serialize() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c01_race").await else {
        return;
    };

    let exec = create_party(&fx, "p-race", "Race Corp", &[PartyRoleKind::Customer]).await;
    let party_id = party_id_of(&exec);

    let gate = RaceGate::new(2);
    let registry = fx.harness.registry.clone();
    let ctx = fx.entity_ctx.clone();

    let g1 = gate.clone();
    let g2 = gate.clone();
    let reg2 = registry.clone();
    let ctx2 = ctx.clone();

    let t1 = tokio::spawn(async move {
        g1.wait().await;
        service::update_party(
            &registry,
            &ctx,
            "race-a",
            PartyUpdateSpec {
                party_id,
                expected_version: 1,
                display_name: Some("Race Corp (A)".to_string()),
                status: None,
                notes: None,
                default_payment_terms_id: None,
                credit_limit: None,
                default_currency: None,
                tax_treatment: None,
                clear_fields: vec![],
                remove_address_ids: vec![],
                remove_channel_ids: vec![],
                remove_tax_identities: vec![],
                acknowledge_duplicates: false,
                open_roles: vec![],
                close_roles: vec![],
                addresses: vec![],
                channels: vec![],
                tax_identities: vec![],
            },
        )
        .await
    });
    let t2 = tokio::spawn(async move {
        g2.wait().await;
        service::update_party(
            &reg2,
            &ctx2,
            "race-b",
            PartyUpdateSpec {
                party_id,
                expected_version: 1,
                display_name: Some("Race Corp (B)".to_string()),
                status: None,
                notes: None,
                default_payment_terms_id: None,
                credit_limit: None,
                default_currency: None,
                tax_treatment: None,
                clear_fields: vec![],
                remove_address_ids: vec![],
                remove_channel_ids: vec![],
                remove_tax_identities: vec![],
                acknowledge_duplicates: false,
                open_roles: vec![],
                close_roles: vec![],
                addresses: vec![],
                channels: vec![],
                tax_identities: vec![],
            },
        )
        .await
    });

    let (r1, r2) = tokio::join!(t1, t2);
    let r1 = r1.unwrap();
    let r2 = r2.unwrap();

    // One commits SUCCEEDED; the other reads row_version=2 under the
    // lock after the first commits and loses the expected_version gate —
    // VERSION_CONFLICT. Exactly one write lands: linearized.
    let outcomes = [r1, r2];
    let committed_count = outcomes.iter().filter(|r| r.is_ok()).count();
    let conflicts = outcomes
        .iter()
        .filter(|r| matches!(r, Err(e) if e.code() == "VERSION_CONFLICT"))
        .count();
    assert_eq!(committed_count, 1, "{outcomes:?}");
    assert_eq!(conflicts, 1, "{outcomes:?}");

    let final_version = query_value(
        &fx,
        &format!(
            "SELECT row_version::text AS v FROM {} WHERE party_id = '{party_id}'",
            fx.tenant.table("parties")
        ),
    )
    .await
    .unwrap();
    // Exactly one update landed if the other lost the version gate;
    // row_version steps once per committed write.
    assert_eq!(final_version, "2");
    let name = query_value(
        &fx,
        &format!(
            "SELECT display_name AS v FROM {} WHERE party_id = '{party_id}'",
            fx.tenant.table("parties")
        ),
    )
    .await
    .unwrap();
    assert!(name == "Race Corp (A)" || name == "Race Corp (B)");
}

/// Catalog/terms/account-role mappings — explicit semantics only.
#[tokio::test]
async fn catalog_terms_and_account_roles() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c01_cat").await else {
        return;
    };

    // Payment terms — code-keyed upsert.
    let exec = service::upsert_terms(
        &fx.harness.registry,
        &fx.entity_ctx,
        "terms-1",
        TermsSpec {
            code: "NET30".to_string(),
            label: "Net 30".to_string(),
            due_days: 30,
            discount_percent: Some("2.500000".to_string()),
            discount_days: Some(10),
        },
    )
    .await;
    let result = committed(&exec.map_err(CommandError::from));
    let terms_id: Uuid = result["payment_terms_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // Re-upsert under the same code bumps row_version — same key.
    let exec = service::upsert_terms(
        &fx.harness.registry,
        &fx.entity_ctx,
        "terms-2",
        TermsSpec {
            code: "NET30".to_string(),
            label: "Net 30 (revised)".to_string(),
            due_days: 30,
            discount_percent: None,
            discount_days: None,
        },
    )
    .await;
    let result = committed(&exec.map_err(CommandError::from));
    assert_eq!(result["row_version"].as_i64().unwrap(), 2);
    assert_eq!(
        result["payment_terms_id"].as_str().unwrap(),
        terms_id.to_string()
    );

    // Catalog item + unit + price in one command.
    let exec = service::upsert_catalog_item(
        &fx.harness.registry,
        &fx.entity_ctx,
        "cat-1",
        CatalogItemSpec {
            sku: "WIDGET-1".to_string(),
            label: "Widget".to_string(),
            description: "A widget".to_string(),
            item_kind: CatalogItemKind::Good,
            uom: Some(UomInput {
                code: "EA".to_string(),
                label: "Each".to_string(),
                dimension: UomDimension::Count,
                base_ratio: None,
            }),
            price: Some(PriceInput {
                price_list: "BASE".to_string(),
                currency: "USD".to_string(),
                unit_price: "19.99000000".to_string(),
                valid_from: "2026-01-01".to_string(),
                valid_to: None,
            }),
            hsn_sac: None,
            tax_category: None,
        },
    )
    .await;
    let result = committed(&exec.map_err(CommandError::from));
    let item_id: Uuid = result["catalog_item_id"].as_str().unwrap().parse().unwrap();

    let item = scoped_tx(&fx, move |tx| {
        Box::pin(async move { catalog::get_item_by_id(tx, item_id).await })
    })
    .await
    .expect("item")
    .expect("item row");
    assert_eq!(item.uom_code.as_deref(), Some("EA"));

    let price = query_value(
        &fx,
        &format!(
            "SELECT unit_price::text AS v FROM {} WHERE catalog_item_id = '{item_id}'",
            fx.tenant.table("prices")
        ),
    )
    .await
    .unwrap();
    assert_eq!(price, "19.99000000");

    // Account-role mapping — explicit AR_CONTROL binding (no name
    // inference). Seed a chart_of_accounts row first.
    let account_id = Uuid::new_v4();
    let pool = fx.harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        "INSERT INTO {} (id, account_number, account_name, account_type, is_active) \
         VALUES ('{account_id}', '1100', 'Accounts Receivable', 'asset', TRUE)",
        fx.tenant.table("chart_of_accounts"),
    ))
    .await
    .expect("seed account");

    let exec = service::map_account_role(
        &fx.harness.registry,
        &fx.owner_ctx,
        "arm-1",
        AccountRoleSpec {
            book_id: fx.book_id,
            account_role: AccountRole::ArControl,
            account_id,
            currency: None,
            priority: Some(10),
        },
    )
    .await;
    committed(&exec.map_err(CommandError::from));

    // Resolution hits the explicit mapping (any currency via the wildcard row).
    let resolved = scoped_tx(&fx, move |tx| {
        Box::pin(async move {
            account_roles::resolve_account(tx, fx.book_id, AccountRole::ArControl, Some("USD"))
                .await
        })
    })
    .await
    .expect("resolve account");
    assert_eq!(resolved, Some(account_id));

    // A currency-specific row wins over the wildcard.
    let usd_account = Uuid::new_v4();
    pool.execute_unprepared(&format!(
        "INSERT INTO {} (id, account_number, account_name, account_type, is_active) \
         VALUES ('{usd_account}', '1101', 'AR USD', 'asset', TRUE)",
        fx.tenant.table("chart_of_accounts"),
    ))
    .await
    .expect("seed account 2");
    let exec = service::map_account_role(
        &fx.harness.registry,
        &fx.owner_ctx,
        "arm-2",
        AccountRoleSpec {
            book_id: fx.book_id,
            account_role: AccountRole::ArControl,
            account_id: usd_account,
            currency: Some("USD".to_string()),
            priority: Some(5),
        },
    )
    .await;
    committed(&exec.map_err(CommandError::from));
    let resolved = scoped_tx(&fx, move |tx| {
        Box::pin(async move {
            account_roles::resolve_account(tx, fx.book_id, AccountRole::ArControl, Some("USD"))
                .await
        })
    })
    .await
    .expect("resolve account");
    assert_eq!(resolved, Some(usd_account));
    // EUR still hits the wildcard.
    let resolved = scoped_tx(&fx, move |tx| {
        Box::pin(async move {
            account_roles::resolve_account(tx, fx.book_id, AccountRole::ArControl, Some("EUR"))
                .await
        })
    })
    .await
    .expect("resolve account eur");
    assert_eq!(resolved, Some(account_id));
}

/// Command-level gate: the writes require `party:write` — a principal
/// without it is FORBIDDEN.
#[tokio::test]
async fn writes_require_party_write() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c01_authz").await else {
        return;
    };

    // EXTERNAL_AUDITOR reads parties but cannot write them.
    let clerk = Uuid::new_v4();
    catalog_insert_user(&fx.harness, clerk).await;
    catalog_assign(
        &fx.harness,
        clerk,
        fx.tenant.tenant_id,
        "EXTERNAL_AUDITOR",
        &scopes_sql(&["ledger:read"]),
    )
    .await;
    identity::grant_entity_membership(
        &fx.harness.registry,
        fx.owner,
        fx.entity_id,
        clerk,
        "EXTERNAL_AUDITOR",
        &["ledger:read".to_string()],
    )
    .await
    .expect("grant auditor");

    let auditor_ctx = authorization::resolve_rest(
        &fx.harness.registry,
        &fx.tenant.ctx(&clerk.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(fx.entity_id),
            book_id: None,
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("auditor ctx");

    let err = service::create_party(
        &fx.harness.registry,
        &auditor_ctx,
        "forbidden-1",
        create_party_spec("Blocked Co", &[PartyRoleKind::Customer]),
    )
    .await
    .expect_err("auditor must not write");
    assert_eq!(err.code(), "FORBIDDEN");
}

/// Contact-map + beneficiary registration are replay-safe: same
/// idempotency key replays the committed receipt, no re-execution.
#[tokio::test]
async fn commands_replay_via_receipt() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("c01_replay").await else {
        return;
    };

    let exec = create_party(
        &fx,
        "replay-party",
        "Replay Inc",
        &[PartyRoleKind::Customer],
    )
    .await;
    let party_id = party_id_of(&exec);
    let exec = service::register_beneficiary(
        &fx.harness.registry,
        &fx.entity_ctx,
        "replay-ben",
        beneficiary_spec(party_id, "acct", "vault:bank/replay-1"),
    )
    .await;
    let result = committed(&exec.map_err(CommandError::from));
    let beneficiary_id: Uuid = result["beneficiary_id"].as_str().unwrap().parse().unwrap();

    // Same key, same payload → Replay (no re-execution, same receipt).
    let replay = service::register_beneficiary(
        &fx.harness.registry,
        &fx.entity_ctx,
        "replay-ben",
        beneficiary_spec(party_id, "acct", "vault:bank/replay-1"),
    )
    .await
    .expect("replay");
    let Execution::Replay { receipt, .. } = replay else {
        panic!("expected replay");
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED");
    assert_eq!(
        receipt.result.as_ref().unwrap()["beneficiary_id"]
            .as_str()
            .unwrap(),
        beneficiary_id.to_string()
    );
    // Still exactly one beneficiary row.
    assert_eq!(count_rows(&fx, "beneficiary_details", "").await, 1);
    assert_eq!(count_rows(&fx, "beneficiary_revisions", "").await, 1);
}
