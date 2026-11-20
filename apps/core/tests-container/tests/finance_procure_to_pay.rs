//! O04 real-Postgres proofs for the procure-to-pay matching lane
//! (handoff §13.2/§13.3 + §25 O04 acceptance): two-way (PO↔bill) and
//! three-way (PO↔receipt↔bill) matching over the O02 commitment rails
//! and the C04 payables intake. A bill line binds its PO line and the
//! received quantity that funds it — the match ledger is the billed-qty
//! truth: the same receipt cannot be billed twice beyond permitted
//! quantity, partial bills consume partial quantity, returns shrink the
//! billable remainder, price/quantity variance inside policy tolerance
//! proceeds WITH an audit record while outside tolerance parks a
//! required WorkItem for an explicit approve/reject decision, and the
//! goods-receipt stock fold ties receipt inventory value to the AP
//! liability the posted bill creates (GRNI clears to the unbilled
//! accrual).
//!
//! `#[path]`-include of the modules' own `mod.rs` — identical bytes to
//! the post-wiring build (`super::` inside `matching` resolves under a
//! scope that re-exports the procurement parent's public vocabulary,
//! `crate::` through the shims). The tenant DDL the tests apply is the
//! same byte-identical `matching::ddl::TENANT_DDL` proposed for the
//! tenant_template migration.

mod common;
mod finance_harness;

use std::sync::Arc;

// ---- crate-path shims for the #[path]-included modules --------------------
mod db {
    pub use core_lib::db::*;
}
mod errors {
    pub use core_lib::errors::*;
}
mod render {
    pub use core_lib::render::*;
}
mod finance {
    pub mod context {
        pub use core_lib::finance::context::*;
    }
    pub mod authorization {
        pub use core_lib::finance::authorization::*;
    }
    pub mod commands {
        pub use core_lib::finance::commands::*;
    }
    pub mod posting {
        #[allow(unused_imports)]
        pub use core_lib::finance::posting::*;
    }
    pub mod workflow {
        pub use core_lib::finance::workflow::*;
    }
    pub mod payables {
        pub use core_lib::finance::payables::*;
    }
    pub mod inventory {
        pub use core_lib::finance::inventory::*;
    }
    pub mod commercial {
        pub mod master_data {
            pub use core_lib::finance::commercial::master_data::*;
        }
        pub mod documents {
            #[allow(unused_imports)]
            pub use core_lib::finance::commercial::documents::*;
        }
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/procurement/mod.rs"]
pub mod procurement;

/// The matching subtree compiles as a child of `procurement`; inside it,
/// `super::super::X` is the parent module. The `procurement` include
/// already loads it (post-wiring `pub mod matching;`), so it is
/// re-exported at the crate root — `matching::X` paths and the files'
/// `super::super::*` paths both resolve to the post-wiring positions.
#[allow(unused_imports)]
pub use procurement::{billing, error, matching, types};

use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, Statement};
use uuid::Uuid;

use core_lib::finance::commands::uow::Execution;
use core_lib::finance::commercial::documents::service as docs;
use core_lib::finance::commercial::documents::types as dty;
use core_lib::finance::inventory::service as inv_svc;
use core_lib::finance::inventory::types as ity;
use core_lib::finance::payables::service as payables;
use core_lib::finance::payables::types as pty;
use core_lib::finance::{authorization, context, identity};
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::barriers::RaceGate;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

use matching::service as msvc;
use matching::types as mty;
use procurement::error::ProcurementError;
use procurement::service;
use procurement::types::*;

fn skip() -> bool {
    common::docker_tests_disabled()
}

fn money(v: &str) -> Decimal {
    Decimal::from_str_exact(v).expect("decimal literal")
}

const POST_DATE: &str = "2026-06-15";
const BILL_DATE: &str = "2026-06-01";
const GRNI: &str = "2999";

// ---------------------------------------------------------------------------
// fixture — kernel stack + procurement + payables + inventory + matching
// DDL, a VENDOR party, a stock chart (inventory asset / GRNI / AP /
// expense), an inventory item + warehouse, and two principals (owner +
// approver for SoD).
// ---------------------------------------------------------------------------

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    book_id: Uuid,
    party_id: Uuid,
    terms_id: Uuid,
    owner_ctx: authorization::ResolvedExecutionContext,
    approver_ctx: authorization::ResolvedExecutionContext,
    /// account ids keyed by account_number.
    accts: std::collections::HashMap<String, Uuid>,
    item_id: Uuid,
    warehouse_id: Uuid,
}

fn acct(fx: &Fx, number: &str) -> Uuid {
    fx.accts[number]
}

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
    for u in [owner, approver] {
        catalog_insert_user(&harness, u).await;
        catalog_assign(
            &harness,
            u,
            tenant.tenant_id,
            "COMPANY_OWNER",
            &scopes_sql(&[OWNER_SCOPES, &["invoice:approve"]].concat()),
        )
        .await;
    }

    let mapped = identity::map_existing_tenant(&harness.registry, tenant.tenant_id)
        .await
        .expect("map tenant");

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
    ht.exec(core_lib::finance::commercial::master_data::TENANT_DDL)
        .await
        .expect("master_data ddl");
    ht.exec(core_lib::finance::posting::ddl::TENANT_DDL)
        .await
        .expect("posting ddl");
    ht.exec(core_lib::finance::commercial::documents::ddl::TENANT_DDL)
        .await
        .expect("documents ddl");
    ht.exec(procurement::ddl::TENANT_DDL)
        .await
        .expect("procurement ddl");
    ht.exec(core_lib::finance::payables::ddl::TENANT_DDL)
        .await
        .expect("payables ddl");
    ht.exec(core_lib::finance::inventory::ddl::TENANT_DDL)
        .await
        .expect("inventory ddl");
    // The O04 bytes-under-test — same file as the proposed migration.
    ht.exec(matching::ddl::TENANT_DDL)
        .await
        .expect("matching ddl");

    let year = context::create_fiscal_year(
        &ht.tx,
        &context::NewFiscalYear {
            book_id: book.id,
            code: "FY26".into(),
            start_date: context::AccountingDate::parse("2026-01-01").unwrap(),
            end_date: context::AccountingDate::parse("2027-01-01").unwrap(),
        },
    )
    .await
    .expect("fiscal year");
    for (seq, name, s, e) in [
        (6, "2026-06", "2026-06-01", "2026-07-01"),
        (7, "2026-07", "2026-07-01", "2026-08-01"),
    ] {
        context::create_fiscal_period(
            &ht.tx,
            &context::NewFiscalPeriod {
                fiscal_year_id: year.id,
                book_id: book.id,
                seq,
                name: name.into(),
                start_date: context::AccountingDate::parse(s).unwrap(),
                end_date: context::AccountingDate::parse(e).unwrap(),
            },
        )
        .await
        .expect("fiscal period");
    }

    ht.exec(
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) \
         VALUES \
         ('1300','Inventory','ASSET',0,true), \
         ('2999','Goods received not invoiced','LIABILITY',0,true), \
         ('2100','Accounts payable','LIABILITY',0,true), \
         ('5000','Purchases expense','EXPENSE',0,true), \
         ('5100','Cost of goods sold','EXPENSE',0,true), \
         ('5999','Inventory adjustments','EXPENSE',0,true)",
    )
    .await
    .expect("chart seed");

    let cmd = Uuid::new_v4();
    let party_id = Uuid::new_v4();
    let party2_id = Uuid::new_v4();
    for (pid, name) in [(party_id, "Vendor Corp"), (party2_id, "Second Supplier")] {
        ht.exec(&format!(
            "INSERT INTO parties (party_id, entity_id, display_name, party_kind, \
             created_command_id, created_by_kind, created_by_id) \
             VALUES ('{pid}', '{}', '{name}', 'ORGANIZATION', '{cmd}', 'USER', '{owner}')",
            mapped.entity_id
        ))
        .await
        .expect("party seed");
        ht.exec(&format!(
            "INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) \
             VALUES ('{}', '{}', '{pid}', 'VENDOR', '{cmd}')",
            Uuid::new_v4(),
            mapped.entity_id
        ))
        .await
        .expect("party role seed");
    }

    let terms_id = Uuid::new_v4();
    ht.exec(&format!(
        "INSERT INTO payment_terms (payment_terms_id, entity_id, code, label, due_days, \
         discount_percent, discount_days) \
         VALUES ('{terms_id}', '{}', 'N30', 'Net 30', 30, '0.000000', 0)",
        mapped.entity_id
    ))
    .await
    .expect("payment terms seed");
    ht.commit().await.expect("fixture commit");

    // Control-account role mappings (P07 resolves AP_CONTROL at post).
    let pool2 = harness.pool_conn().await;
    for (role, number) in [("AP_CONTROL", "2100"), ("EXPENSE_DEFAULT", "5000")] {
        pool2
            .execute_unprepared(&format!(
                "INSERT INTO {} (account_role_mapping_id, entity_id, book_id, account_role, \
                 account_id) \
                 SELECT '{}', '{}', '{}', '{role}', id FROM {} \
                 WHERE account_number = '{number}'",
                tenant.table("account_role_mappings"),
                Uuid::new_v4(),
                mapped.entity_id,
                book.id,
                tenant.table("chart_of_accounts"),
            ))
            .await
            .expect("role mapping");
    }

    let rows = pool2
        .query_all(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT account_number, id::text FROM {}",
                tenant.table("chart_of_accounts")
            ),
        ))
        .await
        .expect("chart lookup");
    let mut accts = std::collections::HashMap::new();
    for r in &rows {
        accts.insert(
            r.try_get::<String>("", "account_number").unwrap(),
            r.try_get::<String>("", "id")
                .unwrap()
                .parse::<Uuid>()
                .unwrap(),
        );
    }

    let owner_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&owner.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("corr-o04".into()),
            causation_id: None,
        },
    )
    .await
    .expect("owner ctx");
    let approver_ctx = authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&approver.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(mapped.entity_id),
            book_id: Some(book.id),
            correlation_id: Some("corr-o04-approver".into()),
            causation_id: None,
        },
    )
    .await
    .expect("approver ctx");

    // One stocked item in one warehouse under weighted-average costing.
    let item = inv_svc::create_item(
        &harness.registry,
        &owner_ctx,
        "item-1",
        ity::ItemCreateSpec {
            sku: "WIDGET-1".into(),
            name: "Widget".into(),
            base_uom: "EA".into(),
            inventory_account_id: accts["1300"],
            cogs_account_id: accts["5100"],
            adjustment_account_id: accts["5999"],
            stock_policy: None,
            uom_conversions: vec![],
        },
    )
    .await
    .expect("create item");
    let item_id: Uuid = committed_of(&item)["item_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let wh = inv_svc::create_warehouse(
        &harness.registry,
        &owner_ctx,
        "wh-1",
        ity::WarehouseCreateSpec {
            code: "MAIN".into(),
            name: "Main warehouse".into(),
        },
    )
    .await
    .expect("create warehouse");
    let warehouse_id: Uuid = committed_of(&wh)["warehouse_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    inv_svc::set_costing_policy(
        &harness.registry,
        &owner_ctx,
        "costing-1",
        ity::CostingPolicySetSpec {
            book_id: book.id,
            method: None,
            effective_from: context::AccountingDate::parse("2026-01-01").unwrap(),
        },
    )
    .await
    .expect("costing policy");

    Some(Fx {
        harness,
        tenant,
        book_id: book.id,
        party_id,
        terms_id,
        owner_ctx,
        approver_ctx,
        accts,
        item_id,
        warehouse_id,
    })
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@p2p.test','!external-auth','','') \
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

async fn query_value(fx: &Fx, sql: &str) -> Option<String> {
    fx.harness
        .pool_conn()
        .await
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            sql.to_string(),
        ))
        .await
        .expect("query")
        .and_then(|r| r.try_get::<Option<String>>("", "v").ok().flatten())
}

async fn count_where(fx: &Fx, table: &str, w: &str) -> i64 {
    query_value(
        fx,
        &format!(
            "SELECT COUNT(*)::text AS v FROM {} {w}",
            fx.tenant.table(table)
        ),
    )
    .await
    .and_then(|s| s.parse().ok())
    .unwrap_or(-1)
}

async fn sum_where(fx: &Fx, expr: &str, table: &str, w: &str) -> Decimal {
    query_value(
        fx,
        &format!(
            "SELECT COALESCE(SUM({expr}),0)::text AS v FROM {} {w}",
            fx.tenant.table(table)
        ),
    )
    .await
    .map(|s| s.parse().unwrap())
    .unwrap()
}

async fn teardown(fx: &Fx) {
    let t = fx.tenant.tenant_id;
    fx.harness
        .catalog_exec(&format!(
            "DELETE FROM global_catalog.authorization_claims WHERE tenant_id = '{t}'"
        ))
        .await;
    fx.harness
        .catalog_exec(&format!(
            "DELETE FROM global_catalog.entity_memberships WHERE entity_id IN \
             (SELECT entity_id FROM global_catalog.legal_entity_directory WHERE tenant_id = '{t}')"
        ))
        .await;
    for table in [
        "service_principals",
        "workspace_invitations",
        "tenant_assignments",
        "legal_entity_directory",
    ] {
        fx.harness
            .catalog_exec(&format!(
                "DELETE FROM global_catalog.{table} WHERE tenant_id = '{t}'"
            ))
            .await;
    }
    fx.harness.teardown_tenant(&fx.tenant).await;
}

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

fn committed(exec: &Result<Execution, ProcurementError>) -> serde_json::Value {
    let exec = exec.as_ref().expect("execution");
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    receipt.result.clone().expect("result json")
}

fn committed_of(exec: &Execution) -> serde_json::Value {
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    receipt.result.clone().expect("result json")
}

fn receipt_of(
    exec: &Result<Execution, ProcurementError>,
) -> (String, Option<String>, Option<serde_json::Value>) {
    let exec = exec.as_ref().expect("execution");
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    (
        receipt.state.as_str().to_string(),
        receipt.error_code.clone(),
        receipt.result.clone(),
    )
}

fn denied(exec: &Result<Execution, ProcurementError>) -> String {
    match exec {
        Ok(Execution::Committed { receipt, .. }) | Ok(Execution::Replay { receipt, .. }) => {
            assert_eq!(receipt.state.as_str(), "DENIED", "{receipt:?}");
            receipt.error_reason.clone().unwrap_or_default()
        }
        Err(e) => e.reason().to_string(),
    }
}

fn get_uuid(v: &serde_json::Value, path: &[&str]) -> Uuid {
    let mut cur = v;
    for p in path {
        cur = &cur[*p];
    }
    cur.as_str().unwrap().parse().unwrap()
}

// -- O02 chain: budget → requisition → PO -----------------------------------

fn req_line(desc: &str, qty: &str, price: &str) -> RequisitionLineSpec {
    RequisitionLineSpec {
        line_kind: "GOODS".into(),
        description: desc.into(),
        catalog_item_id: None,
        uom_code: None,
        quantity: qty.parse().unwrap(),
        estimated_unit_price: price.parse().unwrap(),
        account_id: None,
        dimension_set_id: None,
    }
}

fn po_line(qty: &str, price: &str, tol: &str) -> PoLineSpec {
    PoLineSpec {
        requisition_line_id: None,
        line_kind: "GOODS".into(),
        description: "widget".into(),
        catalog_item_id: None,
        uom_code: None,
        ordered_qty: qty.parse().unwrap(),
        unit_price: price.parse().unwrap(),
        over_tolerance_pct: tol.parse().unwrap(),
        account_id: None,
        dimension_set_id: None,
    }
}

/// The full upstream chain: budget → requisition → submit → approve →
/// convert → submit → approve. Returns (po_id, po_lines result rows).
async fn approved_po(
    fx: &Fx,
    tag: &str,
    lines: Vec<(&str, &str, &str)>,
) -> (Uuid, Vec<serde_json::Value>) {
    let b = committed(
        &service::create_budget(
            &fx.harness.registry,
            &fx.owner_ctx,
            &format!("{tag}-b"),
            BudgetCreateSpec {
                name: format!("budget-{tag}"),
                book_id: Some(fx.book_id),
                currency: "USD".into(),
                enforcement: "HARD".into(),
                period_start: context::AccountingDate::parse("2026-01-01").unwrap(),
                period_end: context::AccountingDate::parse("2026-12-31").unwrap(),
                limit_amount: money("1000000.0000"),
            },
        )
        .await,
    );
    let budget_id = get_uuid(&b, &["budget", "budget_id"]);

    let rl: Vec<RequisitionLineSpec> = lines.iter().map(|(d, q, p)| req_line(d, q, p)).collect();
    let r = committed(
        &service::create_requisition(
            &fx.harness.registry,
            &fx.owner_ctx,
            &format!("{tag}-rc"),
            RequisitionCreateSpec {
                book_id: Some(fx.book_id),
                budget_id: Some(budget_id),
                party_id: Some(fx.party_id),
                currency: "USD".into(),
                needed_by: None,
                justification: Some("need".into()),
                lines: rl,
            },
        )
        .await,
    );
    let req_id = get_uuid(&r, &["requisition", "requisition_id"]);
    let req_lines = r["lines"].as_array().unwrap().clone();
    committed(
        &service::submit_requisition(
            &fx.harness.registry,
            &fx.owner_ctx,
            &format!("{tag}-rs"),
            RequisitionSubmitSpec {
                requisition_id: req_id,
            },
        )
        .await,
    );
    committed(
        &service::decide_requisition(
            &fx.harness.registry,
            &fx.approver_ctx,
            &format!("{tag}-rd"),
            RequisitionDecideSpec {
                requisition_id: req_id,
                decision: "APPROVE".into(),
                reason: None,
            },
        )
        .await,
    );

    let pl: Vec<PoLineSpec> = lines
        .iter()
        .zip(req_lines.iter())
        .map(|((_, q, p), rl)| {
            let mut l = po_line(q, p, "0");
            l.requisition_line_id = Some(get_uuid(rl, &["requisition_line_id"]));
            l
        })
        .collect();
    let c = committed(
        &service::convert_requisition(
            &fx.harness.registry,
            &fx.owner_ctx,
            &format!("{tag}-cv"),
            RequisitionConvertSpec {
                requisition_id: req_id,
                party_id: fx.party_id,
                lines: pl,
            },
        )
        .await,
    );
    let po_id = get_uuid(&c, &["po", "po_id"]);
    let po_lines = c["po_lines"].as_array().unwrap().clone();
    committed(
        &service::submit_po(
            &fx.harness.registry,
            &fx.owner_ctx,
            &format!("{tag}-ps"),
            PoSubmitSpec { po_id },
        )
        .await,
    );
    committed(
        &service::decide_po(
            &fx.harness.registry,
            &fx.approver_ctx,
            &format!("{tag}-pd"),
            PoDecideSpec {
                po_id,
                decision: "APPROVE".into(),
                reason: None,
            },
        )
        .await,
    );
    (po_id, po_lines)
}

/// Record a posted RECEIPT document (or a RETURN doc) against a PO.
async fn record_receipt(
    fx: &Fx,
    key: &str,
    po_id: Uuid,
    doc_kind: &str,
    ref_: &str,
    lines: Vec<(Uuid, &str)>,
) -> Result<Execution, ProcurementError> {
    service::record_receipt(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        ReceiptRecordSpec {
            po_id,
            doc_kind: doc_kind.into(),
            receipt_ref: ref_.into(),
            doc_date: context::AccountingDate::parse(BILL_DATE).unwrap(),
            evidence_id: None,
            lines: lines
                .iter()
                .map(|(pl, q)| ReceiptLineSpec {
                    po_line_id: *pl,
                    quantity: q.parse().unwrap(),
                })
                .collect(),
        },
    )
    .await
}

/// Receipt lines of a receipt document (db order).
async fn receipt_lines(fx: &Fx, receipt_id: Uuid) -> Vec<(Uuid, Uuid, Decimal)> {
    let pool = fx.harness.pool_conn().await;
    pool.query_all(Statement::from_string(
        sea_orm::DbBackend::Postgres,
        format!(
            "SELECT receipt_line_id::text, po_line_id::text, quantity::text \
             FROM {} WHERE receipt_id = '{receipt_id}' ORDER BY seq",
            fx.tenant.table("proc_receipt_lines")
        ),
    ))
    .await
    .expect("receipt lines")
    .iter()
    .map(|r| {
        (
            r.try_get::<String>("", "receipt_line_id")
                .unwrap()
                .parse()
                .unwrap(),
            r.try_get::<String>("", "po_line_id")
                .unwrap()
                .parse()
                .unwrap(),
            r.try_get::<String>("", "quantity")
                .unwrap()
                .parse()
                .unwrap(),
        )
    })
    .collect()
}

async fn po_line_row(fx: &Fx, po_line_id: Uuid) -> (Decimal, Decimal, Decimal) {
    let pool = fx.harness.pool_conn().await;
    let r = pool
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT received_qty::text, returned_qty::text, billed_qty::text \
                 FROM {} WHERE po_line_id = '{po_line_id}'",
                fx.tenant.table("proc_po_lines")
            ),
        ))
        .await
        .expect("po line")
        .expect("row");
    (
        r.try_get::<String>("", "received_qty")
            .unwrap()
            .parse()
            .unwrap(),
        r.try_get::<String>("", "returned_qty")
            .unwrap()
            .parse()
            .unwrap(),
        r.try_get::<String>("", "billed_qty")
            .unwrap()
            .parse()
            .unwrap(),
    )
}

// -- C04 chain: draft commercial BILL → register ----------------------------

fn bill_line(desc: &str, qty: &str, price: &str, acct: Option<Uuid>) -> dty::DraftLineSpec {
    dty::DraftLineSpec {
        tax: Default::default(),
        catalog_item_id: None,
        description: desc.into(),
        quantity: qty.into(),
        unit_price: price.into(),
        uom_code: None,
        discount_percent: None,
        tax_code: None,
        tax_mode: None,
        account_id: acct,
        dimension_set_id: None,
        source_line_ref: None,
    }
}

/// Draft a one-or-more-line vendor bill document, then register it —
/// returns (bill_id, header_id, header_version, bill line ids in
/// ordinal order).
async fn registered_bill(
    fx: &Fx,
    tag: &str,
    party: Uuid,
    lines: Vec<(&str, &str, &str, Option<Uuid>)>,
) -> (Uuid, Uuid, i64, Vec<Uuid>) {
    let exec = docs::draft_document(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("d-{tag}"),
        dty::DraftSpec {
            tax: Default::default(),
            kind: dty::DocumentKind::Bill,
            party_id: party,
            book_id: fx.book_id,
            series_id: None,
            currency: "USD".into(),
            payment_terms_id: Some(fx.terms_id),
            due_date: None,
            original_header_id: None,
            independent_credit_reason: None,
            doc_discount_percent: None,
            doc_discount_amount: None,
            memo: "vendor bill".into(),
            source_channel: "API".into(),
            lines: lines
                .iter()
                .map(|(d, q, p, a)| bill_line(d, q, p, *a))
                .collect(),
        },
    )
    .await
    .expect("draft command");
    let receipt = match &exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    assert_eq!(receipt.state.as_str(), "SUCCEEDED");
    let r = receipt.result.clone().unwrap();
    let header_id: Uuid = r["header_id"].as_str().unwrap().parse().unwrap();
    let hv = r["row_version"].as_i64().unwrap();

    let reg = payables::register_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        &format!("r-{tag}"),
        pty::RegisterSpec {
            header_id,
            vendor_reference: format!("VND-{tag}"),
            vendor_invoice_date: context::AccountingDate::parse(BILL_DATE).unwrap(),
            evidence_id: None,
            beneficiary_id: None,
            allow_ref_collision: false,
        },
    )
    .await
    .expect("register command");
    let rr = committed_of(&reg);
    let bill_id: Uuid = rr["bill"]["bill_id"].as_str().unwrap().parse().unwrap();

    let pool = fx.harness.pool_conn().await;
    let line_rows = pool
        .query_all(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            format!(
                "SELECT line_id::text FROM {} WHERE header_id = '{header_id}' ORDER BY ordinal",
                fx.tenant.table("commercial_lines_v2")
            ),
        ))
        .await
        .expect("bill lines");
    let line_ids = line_rows
        .iter()
        .map(|row| {
            row.try_get::<String>("", "line_id")
                .unwrap()
                .parse()
                .unwrap()
        })
        .collect();
    (bill_id, header_id, hv, line_ids)
}

// -- O04 commands ------------------------------------------------------------

async fn set_policy(
    fx: &Fx,
    key: &str,
    price_tol: &str,
    qty_tol: &str,
) -> Result<Execution, ProcurementError> {
    msvc::set_match_policy(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        mty::MatchPolicySpec {
            book_id: Some(fx.book_id),
            price_tolerance_pct: price_tol.parse().unwrap(),
            qty_tolerance_pct: qty_tol.parse().unwrap(),
        },
    )
    .await
}

async fn apply(
    fx: &Fx,
    key: &str,
    bill_id: Uuid,
    lines: Vec<mty::MatchApplyLineSpec>,
) -> Result<Execution, ProcurementError> {
    msvc::apply_match(
        &fx.harness.registry,
        &fx.owner_ctx,
        key,
        mty::MatchApplySpec { bill_id, lines },
    )
    .await
}

fn two_way(bill_line_id: Uuid, po_line_id: Uuid) -> mty::MatchApplyLineSpec {
    mty::MatchApplyLineSpec {
        bill_line_id,
        po_line_id,
        mode: mty::MatchMode::TwoWay,
        allocations: vec![],
    }
}

fn three_way(
    bill_line_id: Uuid,
    po_line_id: Uuid,
    allocations: Vec<(Uuid, &str)>,
) -> mty::MatchApplyLineSpec {
    mty::MatchApplyLineSpec {
        bill_line_id,
        po_line_id,
        mode: mty::MatchMode::ThreeWay,
        allocations: allocations
            .iter()
            .map(|(rl, q)| mty::ReceiptAllocSpec {
                receipt_line_id: *rl,
                qty: q.parse().unwrap(),
            })
            .collect(),
    }
}

async fn decide(
    fx: &Fx,
    key: &str,
    match_id: Uuid,
    decision: &str,
) -> Result<Execution, ProcurementError> {
    msvc::decide_match(
        &fx.harness.registry,
        &fx.approver_ctx,
        key,
        mty::MatchDecideSpec {
            match_id,
            decision: decision.into(),
            reason: Some("reviewed".into()),
        },
    )
    .await
}

async fn open_work_item(fx: &Fx, source_id: Uuid) -> Option<String> {
    query_value(
        fx,
        &format!(
            "SELECT status::text AS v FROM {} WHERE source_id = '{source_id}' AND item_type = 'procurement.match_tolerance'",
            fx.tenant.table("work_items")
        ),
    )
    .await
}

// ===========================================================================
// Tests
// ===========================================================================

/// Two-way happy path: a bill at the PO's price binds the PO line and
/// FIFO-consumes the posted receipt quantity — billed_qty moves,
/// consumptions name the funding receipt lines, budget moves
/// accrued→invoiced.
#[tokio::test]
async fn two_way_match_consumes_received_quantity() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o04-2way").await else {
        return;
    };
    committed(&set_policy(&fx, "pol", "2.000000", "0.000000").await);

    let (po_id, po_lines) = approved_po(&fx, "tw", vec![("w", "10.0", "100.00")]).await;
    let pl: Uuid = po_lines[0]["po_line_id"].as_str().unwrap().parse().unwrap();
    let r = committed(
        &record_receipt(&fx, "tw-rc1", po_id, "RECEIPT", "GRN-1", vec![(pl, "10.0")]).await,
    );
    let receipt_id = get_uuid(&r, &["receipt", "receipt_id"]);

    let (bill_id, _hid, _hv, bl) = registered_bill(
        &fx,
        "tw",
        fx.party_id,
        vec![("widget", "10.00000000", "100.0000", Some(acct(&fx, GRNI)))],
    )
    .await;

    let out = committed(&apply(&fx, "tw-m1", bill_id, vec![two_way(bl[0], pl)]).await);
    assert_eq!(out["match"]["status"].as_str().unwrap(), "APPLIED");
    let match_id = get_uuid(&out, &["match", "match_id"]);

    // The consumption names the single receipt line, full quantity.
    let rl = receipt_lines(&fx, receipt_id).await;
    assert_eq!(
        count_where(
            &fx,
            "proc_match_consumptions",
            &format!("WHERE receipt_line_id = '{}' AND qty = 10.0", rl[0].0)
        )
        .await,
        1
    );
    let (_, _, billed) = po_line_row(&fx, pl).await;
    assert_eq!(billed, money("10.0"));
    // Applied event + no open tolerance WorkItem.
    assert_eq!(
        count_where(
            &fx,
            "proc_match_events",
            &format!("WHERE match_id = '{match_id}' AND kind = 'APPLIED'")
        )
        .await,
        1
    );
    assert!(open_work_item(&fx, match_id).await.is_none());
    teardown(&fx).await;
}

/// Three-way: explicit receipt lines across two deliveries fund the
/// bill line exactly.
#[tokio::test]
async fn three_way_binds_explicit_receipt_lines() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o04-3way").await else {
        return;
    };
    committed(&set_policy(&fx, "pol", "2.000000", "0.000000").await);

    let (po_id, po_lines) = approved_po(&fx, "th", vec![("w", "10.0", "100.00")]).await;
    let pl: Uuid = po_lines[0]["po_line_id"].as_str().unwrap().parse().unwrap();
    let r1 = committed(
        &record_receipt(&fx, "th-rc1", po_id, "RECEIPT", "GRN-1", vec![(pl, "6.0")]).await,
    );
    let r2 = committed(
        &record_receipt(&fx, "th-rc2", po_id, "RECEIPT", "GRN-2", vec![(pl, "4.0")]).await,
    );
    let rl1 = receipt_lines(&fx, get_uuid(&r1, &["receipt", "receipt_id"])).await;
    let rl2 = receipt_lines(&fx, get_uuid(&r2, &["receipt", "receipt_id"])).await;

    let (bill_id, _h, _v, bl) = registered_bill(
        &fx,
        "th",
        fx.party_id,
        vec![("widget", "10.00000000", "100.0000", Some(acct(&fx, GRNI)))],
    )
    .await;

    let out = committed(
        &apply(
            &fx,
            "th-m1",
            bill_id,
            vec![three_way(
                bl[0],
                pl,
                vec![(rl1[0].0, "6.0"), (rl2[0].0, "4.0")],
            )],
        )
        .await,
    );
    assert_eq!(out["match"]["status"].as_str().unwrap(), "APPLIED");
    assert_eq!(
        count_where(
            &fx,
            "proc_match_consumptions",
            &format!("WHERE receipt_line_id = '{}' AND qty = 6.0", rl1[0].0)
        )
        .await,
        1
    );
    assert_eq!(
        count_where(
            &fx,
            "proc_match_consumptions",
            &format!("WHERE receipt_line_id = '{}' AND qty = 4.0", rl2[0].0)
        )
        .await,
        1
    );
    teardown(&fx).await;
}

/// The same receipt cannot fund a second bill past its quantity — the
/// second apply is denied, nothing is consumed, no double billing.
#[tokio::test]
async fn same_receipt_not_billed_twice_beyond_qty() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o04-dbl").await else {
        return;
    };
    committed(&set_policy(&fx, "pol", "2.000000", "0.000000").await);

    let (po_id, po_lines) = approved_po(&fx, "db", vec![("w", "10.0", "100.00")]).await;
    let pl: Uuid = po_lines[0]["po_line_id"].as_str().unwrap().parse().unwrap();
    committed(&record_receipt(&fx, "db-rc1", po_id, "RECEIPT", "GRN-1", vec![(pl, "10.0")]).await);

    let (b1, _h1, _v1, bl1) = registered_bill(
        &fx,
        "db1",
        fx.party_id,
        vec![("w", "10.00000000", "100.0000", Some(acct(&fx, GRNI)))],
    )
    .await;
    committed(&apply(&fx, "db-m1", b1, vec![two_way(bl1[0], pl)]).await);

    let (b2, _h2, _v2, bl2) = registered_bill(
        &fx,
        "db2",
        fx.party_id,
        vec![("w", "10.00000000", "100.0000", Some(acct(&fx, GRNI)))],
    )
    .await;
    let r = apply(&fx, "db-m2", b2, vec![two_way(bl2[0], pl)]).await;
    let reason = denied(&r);
    assert!(
        reason.contains("billable_exceeded"),
        "expected billable_exceeded, got {reason}"
    );
    // Exactly one match link row exists; the second bill has none.
    assert_eq!(
        count_where(&fx, "proc_match_links", &format!("WHERE bill_id = '{b2}'")).await,
        0
    );
    teardown(&fx).await;
}

/// Partial bills consume partial matched quantity; the unbilled
/// remainder funds the next bill until the received quantity is spent.
#[tokio::test]
async fn partial_bills_consume_partial_quantity() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o04-part").await else {
        return;
    };
    committed(&set_policy(&fx, "pol", "2.000000", "0.000000").await);

    let (po_id, po_lines) = approved_po(&fx, "pt", vec![("w", "10.0", "100.00")]).await;
    let pl: Uuid = po_lines[0]["po_line_id"].as_str().unwrap().parse().unwrap();
    committed(&record_receipt(&fx, "pt-rc1", po_id, "RECEIPT", "GRN-1", vec![(pl, "10.0")]).await);

    let (b1, _h1, _v1, bl1) = registered_bill(
        &fx,
        "pt1",
        fx.party_id,
        vec![("w", "4.00000000", "100.0000", Some(acct(&fx, GRNI)))],
    )
    .await;
    let out = committed(&apply(&fx, "pt-m1", b1, vec![two_way(bl1[0], pl)]).await);
    assert_eq!(out["match"]["status"].as_str().unwrap(), "APPLIED");
    let (_, _, billed) = po_line_row(&fx, pl).await;
    assert_eq!(billed, money("4.0"));

    let (b2, _h2, _v2, bl2) = registered_bill(
        &fx,
        "pt2",
        fx.party_id,
        vec![("w", "6.00000000", "100.0000", Some(acct(&fx, GRNI)))],
    )
    .await;
    committed(&apply(&fx, "pt-m2", b2, vec![two_way(bl2[0], pl)]).await);
    let (_, _, billed) = po_line_row(&fx, pl).await;
    assert_eq!(billed, money("10.0"));

    // Nothing left — the next bill is denied.
    let (b3, _h3, _v3, bl3) = registered_bill(
        &fx,
        "pt3",
        fx.party_id,
        vec![("w", "1.00000000", "100.0000", Some(acct(&fx, GRNI)))],
    )
    .await;
    let r = apply(&fx, "pt-m3", b3, vec![two_way(bl3[0], pl)]).await;
    assert!(denied(&r).contains("billable_exceeded"));
    teardown(&fx).await;
}

/// A price variance beyond the match policy's tolerance parks the
/// apply as PENDING_TOLERANCE behind a required WorkItem — nothing is
/// consumed until an approver decides; APPROVE applies it.
#[tokio::test]
async fn outside_price_tolerance_parks_then_approves() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o04-tol").await else {
        return;
    };
    committed(&set_policy(&fx, "pol", "2.000000", "0.000000").await);

    let (po_id, po_lines) = approved_po(&fx, "tl", vec![("w", "10.0", "100.00")]).await;
    let pl: Uuid = po_lines[0]["po_line_id"].as_str().unwrap().parse().unwrap();
    committed(&record_receipt(&fx, "tl-rc1", po_id, "RECEIPT", "GRN-1", vec![(pl, "10.0")]).await);

    // 105 vs 100 → +5% price variance > 2% policy.
    let (b1, _h, _v, bl) = registered_bill(
        &fx,
        "tl",
        fx.party_id,
        vec![("w", "10.00000000", "105.0000", Some(acct(&fx, GRNI)))],
    )
    .await;
    let out = committed(&apply(&fx, "tl-m1", b1, vec![two_way(bl[0], pl)]).await);
    assert_eq!(
        out["match"]["status"].as_str().unwrap(),
        "PENDING_TOLERANCE"
    );
    let match_id = get_uuid(&out, &["match", "match_id"]);
    assert!(out["match"]["work_item_id"].as_str().is_some());
    assert_eq!(open_work_item(&fx, match_id).await.as_deref(), Some("OPEN"));

    // Nothing consumed while parked.
    let (_, _, billed) = po_line_row(&fx, pl).await;
    assert_eq!(billed, money("0.0"));

    // Approver decision applies the parked match.
    let d = committed(&decide(&fx, "tl-d1", match_id, "APPROVE").await);
    assert_eq!(d["match"]["status"].as_str().unwrap(), "APPLIED");
    let (_, _, billed) = po_line_row(&fx, pl).await;
    assert_eq!(billed, money("10.0"));
    assert_eq!(
        open_work_item(&fx, match_id).await.as_deref(),
        Some("RESOLVED")
    );
    teardown(&fx).await;
}

/// REJECT terminalizes the parked match — no consumption, no billed
/// move, the WorkItem resolves.
#[tokio::test]
async fn outside_tolerance_reject_is_terminal() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o04-rej").await else {
        return;
    };
    committed(&set_policy(&fx, "pol", "2.000000", "0.000000").await);

    let (po_id, po_lines) = approved_po(&fx, "rj", vec![("w", "10.0", "100.00")]).await;
    let pl: Uuid = po_lines[0]["po_line_id"].as_str().unwrap().parse().unwrap();
    committed(&record_receipt(&fx, "rj-rc1", po_id, "RECEIPT", "GRN-1", vec![(pl, "10.0")]).await);

    let (b1, _h, _v, bl) = registered_bill(
        &fx,
        "rj",
        fx.party_id,
        vec![("w", "10.00000000", "110.0000", Some(acct(&fx, GRNI)))],
    )
    .await;
    let out = committed(&apply(&fx, "rj-m1", b1, vec![two_way(bl[0], pl)]).await);
    assert_eq!(
        out["match"]["status"].as_str().unwrap(),
        "PENDING_TOLERANCE"
    );
    let match_id = get_uuid(&out, &["match", "match_id"]);

    let d = committed(&decide(&fx, "rj-d1", match_id, "REJECT").await);
    assert_eq!(d["match"]["status"].as_str().unwrap(), "REJECTED");
    assert_eq!(
        count_where(
            &fx,
            "proc_match_consumptions",
            &format!("WHERE match_id = '{match_id}'")
        )
        .await,
        0
    );
    let (_, _, billed) = po_line_row(&fx, pl).await;
    assert_eq!(billed, money("0.0"));
    assert_eq!(
        open_work_item(&fx, match_id).await.as_deref(),
        Some("RESOLVED")
    );
    // Terminal: a second decide is denied.
    let again = decide(&fx, "rj-d2", match_id, "APPROVE").await;
    assert!(denied(&again).contains("match_not_pending"));
    teardown(&fx).await;
}

/// A price variance inside policy tolerance applies immediately —
/// WITH the variance recorded on the match line and in the audit
/// event (audited pass, never silent).
#[tokio::test]
async fn inside_tolerance_audited_pass() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o04-in").await else {
        return;
    };
    committed(&set_policy(&fx, "pol", "2.000000", "0.000000").await);

    let (po_id, po_lines) = approved_po(&fx, "in", vec![("w", "10.0", "100.00")]).await;
    let pl: Uuid = po_lines[0]["po_line_id"].as_str().unwrap().parse().unwrap();
    committed(&record_receipt(&fx, "in-rc1", po_id, "RECEIPT", "GRN-1", vec![(pl, "10.0")]).await);

    // 101 vs 100 → +1% ≤ 2% tolerance.
    let (b1, _h, _v, bl) = registered_bill(
        &fx,
        "in",
        fx.party_id,
        vec![("w", "10.00000000", "101.0000", Some(acct(&fx, GRNI)))],
    )
    .await;
    let out = committed(&apply(&fx, "in-m1", b1, vec![two_way(bl[0], pl)]).await);
    assert_eq!(out["match"]["status"].as_str().unwrap(), "APPLIED");
    let match_id = get_uuid(&out, &["match", "match_id"]);
    // The variance is a fact on the match line — audited, not silent.
    let pv = query_value(
        &fx,
        &format!(
            "SELECT price_variance_pct::text AS v FROM {} WHERE match_id = '{match_id}'",
            fx.tenant.table("proc_match_lines")
        ),
    )
    .await
    .unwrap();
    assert_eq!(pv.parse::<Decimal>().unwrap(), money("1.000000"));
    assert!(open_work_item(&fx, match_id).await.is_none());
    teardown(&fx).await;
}

/// An over-received receipt pending the O02 tolerance decision funds
/// nothing: the parked apply re-derives availability at decide time,
/// so approving the receipt and then approving the match bills the
/// full declared quantity.
#[tokio::test]
async fn over_receipt_breach_frees_only_after_approval() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o04-over").await else {
        return;
    };
    committed(&set_policy(&fx, "pol", "2.000000", "25.000000").await);

    let (po_id, po_lines) = approved_po(&fx, "ov", vec![("w", "10.0", "100.00")]).await;
    let pl: Uuid = po_lines[0]["po_line_id"].as_str().unwrap().parse().unwrap();
    committed(&record_receipt(&fx, "ov-rc1", po_id, "RECEIPT", "GRN-1", vec![(pl, "8.0")]).await);
    // +4 pushes cumulative 12 > ceiling 10 → PENDING_TOLERANCE.
    let r2 = committed(
        &record_receipt(&fx, "ov-rc2", po_id, "RECEIPT", "GRN-2", vec![(pl, "4.0")]).await,
    );
    assert_eq!(
        r2["receipt"]["lifecycle"].as_str().unwrap(),
        "PENDING_TOLERANCE"
    );
    let pending_receipt_id = get_uuid(&r2, &["receipt", "receipt_id"]);

    // Bill 1 consumes 4 of the 8 posted — leaves the PO partially
    // billed so the receipt decision can still move billing_state.
    let (b1, _h, _v, bl) = registered_bill(
        &fx,
        "ov",
        fx.party_id,
        vec![("w", "4.00000000", "100.0000", Some(acct(&fx, GRNI)))],
    )
    .await;
    let out = committed(&apply(&fx, "ov-m1", b1, vec![two_way(bl[0], pl)]).await);
    assert_eq!(out["match"]["status"].as_str().unwrap(), "APPLIED");
    let (_, _, billed) = po_line_row(&fx, pl).await;
    assert_eq!(billed, money("4.0"));

    // Now approve the over-receipt (O02's own decision lane) — the
    // newly-posted quantity becomes billable.
    committed(
        &service::decide_receipt_tolerance(
            &fx.harness.registry,
            &fx.approver_ctx,
            "ov-td",
            ReceiptToleranceDecideSpec {
                receipt_id: pending_receipt_id,
                decision: "APPROVE".into(),
                reason: None,
            },
        )
        .await,
    );

    // Bill 2 declares 8 — FIFO funds 4 from GRN-1's remainder plus all
    // 4 of the just-freed GRN-2: over-received quantity only bills
    // after its own approval.
    let (b2, _h2, _v2, bl2) = registered_bill(
        &fx,
        "ov2",
        fx.party_id,
        vec![("w", "8.00000000", "100.0000", Some(acct(&fx, GRNI)))],
    )
    .await;
    let out2 = committed(&apply(&fx, "ov-m2", b2, vec![two_way(bl2[0], pl)]).await);
    assert_eq!(out2["match"]["status"].as_str().unwrap(), "APPLIED");
    let m2_id = get_uuid(&out2, &["match", "match_id"]);
    let (received, _, billed) = po_line_row(&fx, pl).await;
    assert_eq!(received, money("12.0"));
    assert_eq!(billed, money("12.0"));
    assert_eq!(
        query_value(
            &fx,
            &format!(
                "SELECT COUNT(*)::text AS v FROM {} \
                 WHERE match_id = '{m2_id}'",
                fx.tenant.table("proc_match_consumptions"),
            ),
        )
        .await
        .unwrap()
        .as_str(),
        "2",
        "m2 consumed across both receipts — including the freed over-receipt"
    );
    teardown(&fx).await;
}

/// A vendor return reduces the billable remainder — the next bill can
/// only consume what remains net of billed and returned quantity; a
/// shortfall inside qty tolerance is an audited partial bind.
#[tokio::test]
async fn return_reduces_billable_remainder() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o04-ret").await else {
        return;
    };
    committed(&set_policy(&fx, "pol", "0.000000", "50.000000").await);

    let (po_id, po_lines) = approved_po(&fx, "rt", vec![("w", "10.0", "100.00")]).await;
    let pl: Uuid = po_lines[0]["po_line_id"].as_str().unwrap().parse().unwrap();
    committed(&record_receipt(&fx, "rt-rc1", po_id, "RECEIPT", "GRN-1", vec![(pl, "10.0")]).await);

    let (b1, _h, _v, bl) = registered_bill(
        &fx,
        "rt1",
        fx.party_id,
        vec![("w", "4.00000000", "100.0000", Some(acct(&fx, GRNI)))],
    )
    .await;
    committed(&apply(&fx, "rt-m1", b1, vec![two_way(bl[0], pl)]).await);

    // Return 3 — billable drops from 6 to 3.
    committed(&record_receipt(&fx, "rt-ret", po_id, "RETURN", "RET-1", vec![(pl, "3.0")]).await);
    let (received, returned, billed) = po_line_row(&fx, pl).await;
    assert_eq!(returned, money("3.0"));

    // Bill declares 5; only 3 billable → 40% qty shortfall ≤ 50% tol
    // → audited partial apply of 3.
    let (b2, _h2, _v2, bl2) = registered_bill(
        &fx,
        "rt2",
        fx.party_id,
        vec![("w", "5.00000000", "100.0000", Some(acct(&fx, GRNI)))],
    )
    .await;
    let out = committed(&apply(&fx, "rt-m2", b2, vec![two_way(bl2[0], pl)]).await);
    assert_eq!(out["match"]["status"].as_str().unwrap(), "APPLIED");
    let match_id = get_uuid(&out, &["match", "match_id"]);
    let billed_qty = query_value(
        &fx,
        &format!(
            "SELECT billed_qty::text AS v FROM {} WHERE match_id = '{match_id}'",
            fx.tenant.table("proc_match_lines")
        ),
    )
    .await
    .unwrap();
    assert_eq!(billed_qty.parse::<Decimal>().unwrap(), money("3.0"));
    let qv = query_value(
        &fx,
        &format!(
            "SELECT qty_variance_pct::text AS v FROM {} WHERE match_id = '{match_id}'",
            fx.tenant.table("proc_match_lines")
        ),
    )
    .await
    .unwrap();
    assert_eq!(qv.parse::<Decimal>().unwrap(), money("40.000000"));
    let _ = (received, billed);
    teardown(&fx).await;
}

/// Two bills racing the same receipt serialize on the PO-line locks —
/// exactly one consumes; the loser is denied `billable_exceeded` and
/// no quantity is billed twice (barrier, no sleeps).
#[tokio::test]
async fn racing_bills_never_double_consume() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o04-race").await else {
        return;
    };
    committed(&set_policy(&fx, "pol", "2.000000", "0.000000").await);

    let (po_id, po_lines) = approved_po(&fx, "rc", vec![("w", "10.0", "100.00")]).await;
    let pl: Uuid = po_lines[0]["po_line_id"].as_str().unwrap().parse().unwrap();
    committed(&record_receipt(&fx, "rc-rc1", po_id, "RECEIPT", "GRN-1", vec![(pl, "10.0")]).await);

    let (b1, _h1, _v1, bl1) = registered_bill(
        &fx,
        "rc1",
        fx.party_id,
        vec![("w", "10.00000000", "100.0000", Some(acct(&fx, GRNI)))],
    )
    .await;
    let (b2, _h2, _v2, bl2) = registered_bill(
        &fx,
        "rc2",
        fx.party_id,
        vec![("w", "10.00000000", "100.0000", Some(acct(&fx, GRNI)))],
    )
    .await;

    let gate = RaceGate::new(2);
    let fx = Arc::new(fx);
    let h1 = {
        let fx = fx.clone();
        let gate = gate.clone();
        tokio::spawn(async move {
            gate.wait().await;
            apply(&fx, "rc-m1", b1, vec![two_way(bl1[0], pl)]).await
        })
    };
    let h2 = {
        let fx = fx.clone();
        let gate = gate.clone();
        tokio::spawn(async move {
            gate.wait().await;
            apply(&fx, "rc-m2", b2, vec![two_way(bl2[0], pl)]).await
        })
    };
    let r1 = h1.await.expect("task1");
    let r2 = h2.await.expect("task2");

    let outcome = |e: &Result<Execution, ProcurementError>| -> (String, String) {
        match e {
            Ok(Execution::Committed { receipt, .. }) | Ok(Execution::Replay { receipt, .. }) => (
                receipt.state.as_str().to_string(),
                format!(
                    "{:?}:{}",
                    receipt.error_code,
                    receipt.error_reason.clone().unwrap_or_default()
                ),
            ),
            Err(e) => (
                "ABORTED".to_string(),
                format!("{}:{}", e.code(), e.reason()),
            ),
        }
    };
    let o1 = outcome(&r1);
    let o2 = outcome(&r2);
    let wins = [o1.0.as_str(), o2.0.as_str()]
        .iter()
        .filter(|s| **s == "SUCCEEDED")
        .count();
    assert_eq!(wins, 1, "exactly one apply may succeed: {o1:?} | {o2:?}");
    let loser = if o1.0 == "SUCCEEDED" { o2.1 } else { o1.1 };
    assert!(
        loser.contains("billable_exceeded") || loser.contains("INSUFFICIENT_RESIDUAL"),
        "loser must fail on the residual bound, got {loser}"
    );
    let (_, _, billed) = po_line_row(&fx, pl).await;
    assert_eq!(billed, money("10.0"));
    assert_eq!(
        count_where(&fx, "proc_match_links", "WHERE status = 'APPLIED'").await,
        1
    );
    teardown(&fx).await;
}

/// The stock adapter folds a posted goods receipt into inventory bound
/// to a PURCHASE_RECEIPT source document — DR inventory / CR GRNI —
/// and a re-run under a new key converges without double-folding.
#[tokio::test]
async fn receive_stock_folds_goods_and_binds_source() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o04-stk").await else {
        return;
    };
    let (po_id, po_lines) = approved_po(&fx, "sk", vec![("w", "10.0", "100.00")]).await;
    let pl: Uuid = po_lines[0]["po_line_id"].as_str().unwrap().parse().unwrap();
    let r = committed(
        &record_receipt(&fx, "sk-rc1", po_id, "RECEIPT", "GRN-1", vec![(pl, "10.0")]).await,
    );
    let receipt_id = get_uuid(&r, &["receipt", "receipt_id"]);
    let rl = receipt_lines(&fx, receipt_id).await;

    let registry = &fx.harness.registry;
    let owner_ctx = &fx.owner_ctx;
    let run = |key: &str| {
        let key = key.to_string();
        let spec = mty::StockReceiveSpec {
            receipt_id,
            warehouse_id: Some(fx.warehouse_id),
            book_id: fx.book_id,
            accounting_date: context::AccountingDate::parse(POST_DATE).unwrap(),
            offset_account_number: GRNI.into(),
            lines: vec![mty::StockReceiveLineSpec {
                receipt_line_id: rl[0].0,
                item_id: fx.item_id,
                location_id: None,
                uom: None,
                unit_cost: None,
            }],
            accrue_only: vec![],
        };
        async move { msvc::receive_stock(registry, owner_ctx, &key, spec).await }
    };
    let out = committed(&run("sk-st1").await);
    assert_eq!(out["movements"].as_array().unwrap().len(), 1);

    // Stock balance folded; journal posted DR 1300 / CR 2999 for 1000.
    let on_hand = query_value(
        &fx,
        &format!(
            "SELECT qty_physical::text AS v FROM {} WHERE item_id = '{}'",
            fx.tenant.table("inv_stock_balances"),
            fx.item_id
        ),
    )
    .await
    .unwrap();
    assert_eq!(on_hand.parse::<Decimal>().unwrap(), money("10.0"));
    let grni_credit = query_value(
        &fx,
        &format!(
            "SELECT COALESCE(SUM(credit_amount - debit_amount),0)::text AS v \
             FROM {} WHERE account_number = '{GRNI}'",
            fx.tenant.table("book_journal_lines")
        ),
    )
    .await
    .unwrap();
    assert_eq!(grni_credit.parse::<Decimal>().unwrap(), money("1000.0000"));

    // Re-run under a different key: converged — the same movement id
    // answers again, and no second row lands.
    let out2 = committed(&run("sk-st2").await);
    assert_eq!(
        out2["movements"].as_array().unwrap(),
        out["movements"].as_array().unwrap(),
        "re-drive returns the existing movement"
    );
    assert_eq!(
        count_where(
            &fx,
            "inv_stock_movements",
            &format!("WHERE item_id = '{}'", fx.item_id)
        )
        .await,
        1
    );
    teardown(&fx).await;
}

/// The tie-out: a goods receipt folded into stock (DR inventory / CR
/// GRNI) then billed at PO basis relieves GRNI exactly — GL GRNI
/// equals the match ledger's unbilled accrual and the AP control
/// carries the posted bill's liability.
#[tokio::test]
async fn inventory_ap_tie_out_agrees() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o04-tie").await else {
        return;
    };
    committed(&set_policy(&fx, "pol", "2.000000", "0.000000").await);

    let (po_id, po_lines) = approved_po(&fx, "ti", vec![("w", "10.0", "100.00")]).await;
    let pl: Uuid = po_lines[0]["po_line_id"].as_str().unwrap().parse().unwrap();
    let r = committed(
        &record_receipt(&fx, "ti-rc1", po_id, "RECEIPT", "GRN-1", vec![(pl, "10.0")]).await,
    );
    let receipt_id = get_uuid(&r, &["receipt", "receipt_id"]);
    let rl = receipt_lines(&fx, receipt_id).await;

    // Stock fold at PO basis → GRNI credit 1000.
    committed(
        &msvc::receive_stock(
            &fx.harness.registry,
            &fx.owner_ctx,
            "ti-st",
            mty::StockReceiveSpec {
                receipt_id,
                warehouse_id: Some(fx.warehouse_id),
                book_id: fx.book_id,
                accounting_date: context::AccountingDate::parse(POST_DATE).unwrap(),
                offset_account_number: GRNI.into(),
                lines: vec![mty::StockReceiveLineSpec {
                    receipt_line_id: rl[0].0,
                    item_id: fx.item_id,
                    location_id: None,
                    uom: None,
                    unit_cost: None,
                }],
                accrue_only: vec![],
            },
        )
        .await,
    );

    // Bill at PO price posting its line to GRNI → relieves it fully.
    let (bill_id, header_id, hv, bl) = registered_bill(
        &fx,
        "ti",
        fx.party_id,
        vec![("w", "10.00000000", "100.0000", Some(acct(&fx, GRNI)))],
    )
    .await;
    committed(&apply(&fx, "ti-m1", bill_id, vec![two_way(bl[0], pl)]).await);

    // The bill's post issues its commercial doc — needs an active
    // BILL series (mirrors finance_payables' fixture).
    docs::upsert_series(
        &fx.harness.registry,
        &fx.owner_ctx,
        "ti-series",
        dty::SeriesUpsertSpec {
            kind: dty::DocumentKind::Bill,
            code: "BILL".into(),
            label: "BILL series".into(),
            prefix: "BILL-2026-".into(),
            fiscal_profile: dty::FiscalProfile::Strict,
            numbering_scope: dty::NumberingScope::Continuous,
            next_number_start: 1,
            requires_approval: false,
            is_active: true,
        },
    )
    .await
    .unwrap();

    // submit → approve → post (C04's lifecycle).
    let sub = payables::submit_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        "ti-sub",
        pty::SubmitSpec {
            bill_id,
            accounting_date: context::AccountingDate::parse(POST_DATE).unwrap(),
        },
    )
    .await
    .expect("submit");
    committed_of(&sub);
    let dec = payables::decide_bill(
        &fx.harness.registry,
        &fx.approver_ctx,
        "ti-dec",
        pty::DecideSpec {
            bill_id,
            decision: "APPROVE".into(),
            reason: None,
        },
    )
    .await
    .expect("decide");
    committed_of(&dec);
    let post = payables::post_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        "ti-post",
        pty::PostSpec {
            bill_id,
            header_id,
            book_id: fx.book_id,
            accounting_date: context::AccountingDate::parse(POST_DATE).unwrap(),
            expected_version: hv,
        },
    )
    .await
    .expect("post");
    committed_of(&post);

    // GL GRNI nets to zero; AP control holds 1000 open liability.
    let grni = sum_where(
        &fx,
        "credit_amount - debit_amount",
        "book_journal_lines",
        &format!("WHERE account_number = '{GRNI}'"),
    )
    .await;
    assert_eq!(grni, money("0.0000"));
    let ap = sum_where(
        &fx,
        "credit_amount - debit_amount",
        "book_journal_lines",
        "WHERE account_number = '2100'",
    )
    .await;
    assert_eq!(ap, money("1000.0000"));

    // The match ledger's own tie-out agrees.
    let t = msvc::match_tie_out(&fx.harness.registry, &fx.owner_ctx, fx.book_id, GRNI)
        .await
        .expect("tie out");
    assert_eq!(t.accrued_receipt_value, money("1000.0000"));
    assert_eq!(t.billed_bill_basis, money("1000.0000"));
    assert_eq!(t.unbilled_accrual, money("0.0000"));
    assert_eq!(t.gl_grni_balance, money("0.0000"));
    assert!(t.agrees);
    teardown(&fx).await;
}

/// A replayed apply answers with the recorded receipt — the same
/// consumption rows, no second billed move.
#[tokio::test]
async fn apply_replay_converges_without_double_consume() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o04-rep").await else {
        return;
    };
    committed(&set_policy(&fx, "pol", "2.000000", "0.000000").await);

    let (po_id, po_lines) = approved_po(&fx, "rp", vec![("w", "10.0", "100.00")]).await;
    let pl: Uuid = po_lines[0]["po_line_id"].as_str().unwrap().parse().unwrap();
    committed(&record_receipt(&fx, "rp-rc1", po_id, "RECEIPT", "GRN-1", vec![(pl, "10.0")]).await);

    let (b1, _h, _v, bl) = registered_bill(
        &fx,
        "rp",
        fx.party_id,
        vec![("w", "10.00000000", "100.0000", Some(acct(&fx, GRNI)))],
    )
    .await;
    let e1 = apply(&fx, "rp-m1", b1, vec![two_way(bl[0], pl)]).await;
    let e2 = apply(&fx, "rp-m1", b1, vec![two_way(bl[0], pl)]).await;
    let (s1, ..) = receipt_of(&e1);
    assert_eq!(s1, "SUCCEEDED");
    match &e2 {
        Ok(Execution::Replay { receipt, .. }) => {
            assert_eq!(receipt.state.as_str(), "SUCCEEDED");
        }
        other => panic!("expected replay, got {other:?}"),
    }
    assert_eq!(
        count_where(&fx, "proc_match_consumptions", "").await,
        1,
        "replay wrote a second consumption"
    );
    teardown(&fx).await;
}

/// One apply cannot fund the same received quantity twice: two bill lines
/// on one order line, or one receipt line named twice, are refused before
/// anything is written, and a correct apply on the same bill still works.
#[tokio::test]
async fn apply_refuses_funding_one_order_line_or_receipt_line_twice() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o04-twice").await else {
        return;
    };
    committed(&set_policy(&fx, "pol", "2.000000", "0.000000").await);

    let (po_id, po_lines) = approved_po(&fx, "du", vec![("w", "10.0", "100.00")]).await;
    let pl: Uuid = po_lines[0]["po_line_id"].as_str().unwrap().parse().unwrap();
    let r = committed(
        &record_receipt(&fx, "du-rc1", po_id, "RECEIPT", "GRN-1", vec![(pl, "10.0")]).await,
    );
    let rl = receipt_lines(&fx, get_uuid(&r, &["receipt", "receipt_id"])).await[0].0;

    let (b1, _h, _v, bl) = registered_bill(
        &fx,
        "du",
        fx.party_id,
        vec![
            ("w", "10.00000000", "100.0000", Some(acct(&fx, GRNI))),
            ("w", "10.00000000", "100.0000", Some(acct(&fx, GRNI))),
        ],
    )
    .await;

    let twice_lines = apply(
        &fx,
        "du-m1",
        b1,
        vec![
            three_way(bl[0], pl, vec![(rl, "10.0")]),
            three_way(bl[1], pl, vec![(rl, "10.0")]),
        ],
    )
    .await;
    assert!(
        denied(&twice_lines).contains("po_line_duplicated"),
        "{twice_lines:?}"
    );

    let twice_alloc = apply(
        &fx,
        "du-m2",
        b1,
        vec![three_way(bl[0], pl, vec![(rl, "6.0"), (rl, "6.0")])],
    )
    .await;
    assert!(
        denied(&twice_alloc).contains("receipt_allocation_duplicated"),
        "{twice_alloc:?}"
    );
    assert_eq!(
        count_where(&fx, "proc_match_consumptions", "").await,
        0,
        "a refused apply wrote a consumption"
    );

    committed(&apply(&fx, "du-m3", b1, vec![three_way(bl[0], pl, vec![(rl, "10.0")])]).await);
    assert_eq!(count_where(&fx, "proc_match_consumptions", "").await, 1);
    teardown(&fx).await;
}

/// Foreign-vendor bills and terminal bills are unmatchable.
#[tokio::test]
async fn apply_denies_foreign_and_terminal_bills() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("o04-forbid").await else {
        return;
    };
    committed(&set_policy(&fx, "pol", "2.000000", "0.000000").await);

    let (po_id, po_lines) = approved_po(&fx, "fb", vec![("w", "10.0", "100.00")]).await;
    let pl: Uuid = po_lines[0]["po_line_id"].as_str().unwrap().parse().unwrap();
    committed(&record_receipt(&fx, "fb-rc1", po_id, "RECEIPT", "GRN-1", vec![(pl, "10.0")]).await);

    // A second vendor's bill cannot bind the first vendor's PO.
    let other_party: Uuid = query_value(
        &fx,
        &format!(
            "SELECT party_id::text AS v FROM {} WHERE display_name = 'Second Supplier'",
            fx.tenant.table("parties")
        ),
    )
    .await
    .unwrap()
    .parse()
    .unwrap();
    let (bx, _hx, _vx, blx) = registered_bill(
        &fx,
        "fbx",
        other_party,
        vec![("w", "1.00000000", "100.0000", Some(acct(&fx, GRNI)))],
    )
    .await;
    let r = apply(&fx, "fb-mx", bx, vec![two_way(blx[0], pl)]).await;
    assert!(denied(&r).contains("po_bill_party_mismatch"), "{r:?}");

    // A REJECTED bill is terminal for matching.
    let (b1, _h1, _v1, bl1) = registered_bill(
        &fx,
        "fb1",
        fx.party_id,
        vec![("w", "1.00000000", "100.0000", Some(acct(&fx, GRNI)))],
    )
    .await;
    payables::submit_bill(
        &fx.harness.registry,
        &fx.owner_ctx,
        "fb-s1",
        pty::SubmitSpec {
            bill_id: b1,
            accounting_date: context::AccountingDate::parse(POST_DATE).unwrap(),
        },
    )
    .await
    .expect("submit");
    payables::decide_bill(
        &fx.harness.registry,
        &fx.approver_ctx,
        "fb-d1",
        pty::DecideSpec {
            bill_id: b1,
            decision: "REJECT".into(),
            reason: None,
        },
    )
    .await
    .expect("reject");
    let r2 = apply(&fx, "fb-m1", b1, vec![two_way(bl1[0], pl)]).await;
    assert!(denied(&r2).contains("bill_not_matchable"), "{r2:?}");
    let _ = (po_id,);
    teardown(&fx).await;
}
