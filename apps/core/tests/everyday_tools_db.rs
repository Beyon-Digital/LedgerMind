//! Database-backed proofs for the everyday Copilot write tools (ADR-0011,
//! 8 December 2026): each one, driven by a real Agent-mode chat run, is staged
//! and held, changes nothing until a person approves, goes stale when the record
//! moved, and on approval runs its command exactly once through the gate.
//!
//! Runs against ANY reachable Postgres, like `usable_core_db.rs`:
//!
//! ```text
//! LEDGERMIND_TEST_PG_HOST=localhost LEDGERMIND_TEST_PG_USER=postgres \
//! LEDGERMIND_TEST_PG_PASSWORD=postgres CARGO_INCREMENTAL=0 \
//! cargo test --test everyday_tools_db
//! ```
//!
//! With the host unset every test prints a notice and passes.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use chrono::{Datelike, NaiveDate};
use core_lib::auth::TenantContext;
use core_lib::config::{DbTarget, Settings};
use core_lib::copilot::conversations::fanout::Fanout;
use core_lib::copilot::conversations::runner::{RunnerEngine, StartRunRequest};
use core_lib::copilot::conversations::store;
use core_lib::copilot::conversations::types::{Run, RunStatus, WriteProposal};
use core_lib::db::{provision_startup_pool_tenant, DbRegistry};
use core_lib::finance::authorization::{self, ResolvedExecutionContext};
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::commercial::documents as docs;
use core_lib::finance::commercial::master_data::{service as master, types as md};
use core_lib::finance::context::{self, AccountingDate};
use core_lib::finance::workflow::service as workflow;
use core_lib::finance::workflow::types::{NewPolicyRule, NewPolicySet, PolicyEffect};
use core_lib::finance::{identity, payables, settlements};
use core_lib::workspaces::OWNER_SCOPES;
use rig::completion::AssistantContent;
use rust_decimal::Decimal;
use sea_orm::{
    ConnectionTrait, Database, DatabaseBackend, DatabaseConnection, Statement, TransactionTrait,
};
use sea_orm_migration::MigratorTrait;
use serde_json::{json, Value};
use uuid::Uuid;

struct World {
    admin: DatabaseConnection,
    name: String,
    registry: Arc<DbRegistry>,
    conn: DatabaseConnection,
    schema: String,
    entity: Uuid,
    book: Uuid,
    chat: TenantContext,
    ctx: ResolvedExecutionContext,
    approver: ResolvedExecutionContext,
    customer: Uuid,
    vendor: Uuid,
    bank: Uuid,
    import: Uuid,
    expense: Uuid,
    income: Uuid,
    seq: AtomicU32,
    today: NaiveDate,
}

fn committed(execution: Execution) -> Value {
    match execution {
        Execution::Committed { receipt, .. } => {
            assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
            receipt.result.expect("result")
        }
        Execution::Replay { .. } => panic!("unexpected replay"),
    }
}

fn id_of(value: &Value) -> Uuid {
    value.as_str().expect("id").parse().expect("uuid")
}

async fn world() -> Option<World> {
    let Ok(host) = std::env::var("LEDGERMIND_TEST_PG_HOST") else {
        eprintln!("everyday_tools_db: LEDGERMIND_TEST_PG_HOST not set, skipping");
        return None;
    };
    let port: u16 = std::env::var("LEDGERMIND_TEST_PG_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(5432);
    let user = std::env::var("LEDGERMIND_TEST_PG_USER").unwrap_or_else(|_| "postgres".into());
    let password = std::env::var("LEDGERMIND_TEST_PG_PASSWORD").unwrap_or_default();
    let target = |db: &str| DbTarget::new(&host, port, db, &user, &password);
    let admin = Database::connect(target("postgres").url())
        .await
        .expect("admin database");
    let name = format!("lm_ev_{}", &Uuid::new_v4().simple().to_string()[..12]);
    admin
        .execute_unprepared(&format!("CREATE DATABASE \"{name}\""))
        .await
        .expect("scratch database");
    let registry = Arc::new(
        DbRegistry::from_settings(&Settings {
            global_catalog: target(&name),
            tenant_pool: target(&name),
        })
        .await
        .expect("registry"),
    );
    registry
        .catalog
        .execute_unprepared(
            "CREATE EXTENSION IF NOT EXISTS \"uuid-ossp\" WITH SCHEMA public; \
             CREATE SCHEMA IF NOT EXISTS global_catalog;",
        )
        .await
        .expect("extension");
    global_catalog_migration::Migrator::up(&registry.catalog, None)
        .await
        .expect("catalog migrates");
    registry
        .catalog
        .execute_unprepared(authorization::ddl::CATALOG_DDL)
        .await
        .expect("authorization ddl");

    let tenant = Uuid::new_v4();
    let schema = format!("tenant_{}", &tenant.simple().to_string()[..10]);
    registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenants (id,name,tier,db_connection_string,target_schema_name) \
             VALUES ('{tenant}','Everyday','STARTUP_POOL',NULL,'{schema}')"
        ))
        .await
        .unwrap();
    assert!(
        provision_startup_pool_tenant(&registry, tenant, &schema)
            .await
            .expect("provision")
            .success
    );
    registry
        .tenant_pool
        .execute_unprepared(&format!(
            "INSERT INTO {schema}.workspace_preferences \
             (base_currency,country,fiscal_year_start_month,business_type) VALUES ('INR','IN',4,'service')"
        ))
        .await
        .unwrap();
    let (owner, second) = (Uuid::new_v4(), Uuid::new_v4());
    let scopes = OWNER_SCOPES
        .iter()
        .map(|s| format!("'{s}'"))
        .collect::<Vec<_>>()
        .join(",");
    for who in [owner, second] {
        registry
            .catalog
            .execute_unprepared(&format!(
                "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
                 VALUES ('{who}','{who}@everyday.test','!external-auth','',''); \
                 INSERT INTO global_catalog.tenant_assignments (user_id,tenant_id,assigned_role,granted_scopes) \
                 VALUES ('{who}','{tenant}','COMPANY_OWNER',ARRAY[{scopes}]::text[])"
            ))
            .await
            .unwrap();
    }
    let entity = identity::map_existing_tenant(&registry, tenant)
        .await
        .expect("map tenant")
        .entity_id;
    let today = chrono::Utc::now().date_naive();

    let conn = registry.dedicated_tenant_pool_connection().await.unwrap();
    let tx = conn.begin().await.unwrap();
    tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{schema}\", public"))
        .await
        .unwrap();
    let book = context::provision_primary_book(&tx, entity, "GL", "General ledger")
        .await
        .expect("book");
    for year in [today.year() - 1, today.year(), today.year() + 1] {
        let start = AccountingDate::parse(&format!("{year}-01-01")).unwrap();
        let end = AccountingDate::parse(&format!("{}-01-01", year + 1)).unwrap();
        let fy = context::create_fiscal_year(
            &tx,
            &context::NewFiscalYear {
                book_id: book.id,
                code: format!("FY{year}"),
                start_date: start,
                end_date: end,
            },
        )
        .await
        .expect("year");
        context::create_fiscal_period(
            &tx,
            &context::NewFiscalPeriod {
                fiscal_year_id: fy.id,
                book_id: book.id,
                seq: year,
                name: format!("{year}"),
                start_date: start,
                end_date: end,
            },
        )
        .await
        .expect("period");
    }
    let mut accounts = std::collections::HashMap::new();
    for (number, label, kind) in [
        ("1000", "Current account", "ASSET"),
        ("1200", "Receivables", "ASSET"),
        ("1210", "Vendor advances", "ASSET"),
        ("1400", "Tax receivable", "ASSET"),
        ("2100", "Payables", "LIABILITY"),
        ("2200", "Customer advances", "LIABILITY"),
        ("2300", "Tax payable", "LIABILITY"),
        ("4000", "Sales", "REVENUE"),
        ("5000", "Office expense", "EXPENSE"),
    ] {
        let id = Uuid::new_v4();
        tx.execute_unprepared(&format!(
            "INSERT INTO chart_of_accounts \
             (id, account_number, account_name, account_type, current_balance, is_active) \
             VALUES ('{id}','{number}','{label}','{kind}',0,true)"
        ))
        .await
        .expect("account");
        accounts.insert(number, id);
    }
    for (role, number) in [
        ("AR_CONTROL", "1200"),
        ("AP_CONTROL", "2100"),
        ("CUSTOMER_ADVANCE", "2200"),
        ("VENDOR_ADVANCE", "1210"),
        ("REVENUE_DEFAULT", "4000"),
        ("EXPENSE_DEFAULT", "5000"),
        ("TAX_PAYABLE", "2300"),
        ("TAX_RECEIVABLE", "1400"),
    ] {
        tx.execute_unprepared(&format!(
            "INSERT INTO account_role_mappings \
             (account_role_mapping_id, entity_id, book_id, account_role, account_id) \
             VALUES ('{}','{entity}','{}','{role}','{}')",
            Uuid::new_v4(),
            book.id,
            accounts[number]
        ))
        .await
        .expect("role");
    }
    let command = Uuid::new_v4();
    let (customer, vendor) = (Uuid::new_v4(), Uuid::new_v4());
    for (party, label, role) in [
        (customer, "Acme Corp", "CUSTOMER"),
        (vendor, "Supply Co", "VENDOR"),
    ] {
        tx.execute_unprepared(&format!(
            "INSERT INTO parties (party_id, entity_id, display_name, party_kind, \
             created_command_id, created_by_kind, created_by_id) \
             VALUES ('{party}','{entity}','{label}','ORGANIZATION','{command}','USER','{owner}'); \
             INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) \
             VALUES ('{}','{entity}','{party}','{role}','{command}')",
            Uuid::new_v4()
        ))
        .await
        .expect("party");
    }
    let (bank, import) = (Uuid::new_v4(), Uuid::new_v4());
    tx.execute_unprepared(&format!(
        "INSERT INTO bank_accounts (bank_account_id, entity_id, account_key, display_name, \
         currency, external_ref_masked, connector, posting_role, ledger_account_id, status, \
         opened_command_id, opened_by_kind, opened_by_id) \
         VALUES ('{bank}','{entity}','Main','Main','INR','xxxx','MANUAL','LEDGER', \
         '{}','ACTIVE','{command}','USER','{owner}'); \
         INSERT INTO bank_imports (import_id, entity_id, bank_account_id, source_kind, \
         source_name, source_sha256, content, content_bytes, parser_name, parser_version, \
         mapping, status, staged_command_id, staged_by_kind, staged_by_id, committed_at) \
         VALUES ('{import}','{entity}','{bank}','CSV','seed','{:064x}','\\x00',1,'csv',1, \
         '{{}}','COMMITTED','{command}','USER','{owner}',NOW())",
        accounts["1000"],
        import.as_u128()
    ))
    .await
    .expect("bank account");
    tx.execute_unprepared("UPDATE legal_entity_profile SET migration_state = 'ACTIVE'")
        .await
        .expect("activate");
    tx.commit().await.unwrap();

    let tenant_context = |who: Uuid, scopes: &[&str]| TenantContext {
        user_id: who.to_string(),
        tenant_id: tenant.to_string(),
        schema_name: schema.clone(),
        scopes: scopes.iter().map(|s| s.to_string()).collect(),
    };
    let selection = authorization::RequestSelection {
        entity_id: Some(entity),
        book_id: Some(book.id),
        correlation_id: Some("everyday".into()),
        causation_id: None,
    };
    let ctx =
        authorization::resolve_rest(&registry, &tenant_context(owner, OWNER_SCOPES), &selection)
            .await
            .expect("owner context");
    let approver =
        authorization::resolve_rest(&registry, &tenant_context(second, OWNER_SCOPES), &selection)
            .await
            .expect("approver context");
    let w = World {
        admin,
        name,
        conn,
        entity,
        book: book.id,
        chat: tenant_context(owner, OWNER_SCOPES),
        schema: schema.clone(),
        ctx,
        approver,
        customer,
        vendor,
        bank,
        import,
        expense: accounts["5000"],
        income: accounts["4000"],
        registry,
        seq: AtomicU32::new(1),
        today,
    };
    w.series("INV", docs::DocumentKind::Invoice, false).await;
    w.series("BIL", docs::DocumentKind::Bill, false).await;
    Some(w)
}

impl World {
    fn next(&self) -> u32 {
        self.seq.fetch_add(1, Ordering::SeqCst)
    }

    async fn finish(self) {
        let World {
            admin,
            name,
            registry,
            conn,
            ..
        } = self;
        drop((registry, conn));
        let _ = admin
            .execute_unprepared(&format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"))
            .await;
    }

    async fn exec(&self, sql: &str) {
        let tx = self.conn.begin().await.unwrap();
        tx.execute_unprepared(&format!(
            "SET LOCAL search_path TO \"{}\", public",
            self.schema
        ))
        .await
        .unwrap();
        tx.execute_unprepared(sql)
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        tx.commit().await.unwrap();
    }

    async fn sql(&self, sql: &str) -> Vec<Value> {
        let tx = self.conn.begin().await.unwrap();
        tx.execute_unprepared(&format!(
            "SET LOCAL search_path TO \"{}\", public",
            self.schema
        ))
        .await
        .unwrap();
        let rows = tx
            .query_all(Statement::from_string(
                DatabaseBackend::Postgres,
                format!("SELECT to_jsonb(t)::text AS j FROM ({sql}) t"),
            ))
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        tx.commit().await.unwrap();
        rows.iter()
            .map(|r| serde_json::from_str(&r.try_get::<String>("", "j").unwrap()).unwrap())
            .collect()
    }

    async fn count(&self, from: &str) -> i64 {
        self.sql(&format!("SELECT COUNT(*) AS n FROM {from}")).await[0]["n"]
            .as_i64()
            .unwrap()
    }

    async fn series(&self, code: &str, kind: docs::DocumentKind, requires_approval: bool) {
        let n = self.next();
        committed(
            docs::upsert_series(
                &self.registry,
                &self.ctx,
                &format!("series-{code}-{n}"),
                docs::SeriesUpsertSpec {
                    kind,
                    code: code.into(),
                    label: code.into(),
                    prefix: format!("{code}-"),
                    fiscal_profile: docs::FiscalProfile::Strict,
                    numbering_scope: docs::NumberingScope::Continuous,
                    next_number_start: 1,
                    requires_approval,
                    is_active: true,
                },
            )
            .await
            .expect("series"),
        );
    }

    async fn draft(&self, kind: docs::DocumentKind, amount: &str) -> Uuid {
        let n = self.next();
        let (party, account) = match kind {
            docs::DocumentKind::Bill => (self.vendor, self.expense),
            _ => (self.customer, self.income),
        };
        let result = committed(
            docs::draft_document(
                &self.registry,
                &self.ctx,
                &format!("draft-{n}"),
                docs::DraftSpec {
                    kind,
                    party_id: party,
                    book_id: self.book,
                    series_id: None,
                    currency: "INR".into(),
                    payment_terms_id: None,
                    due_date: Some(AccountingDate::from_naive(self.today)),
                    original_header_id: None,
                    independent_credit_reason: None,
                    doc_discount_percent: None,
                    doc_discount_amount: None,
                    memo: "work".into(),
                    source_channel: "API".into(),
                    lines: vec![docs::DraftLineSpec {
                        catalog_item_id: None,
                        description: "Consulting work".into(),
                        quantity: "1".into(),
                        unit_price: amount.into(),
                        uom_code: None,
                        discount_percent: None,
                        tax_code: None,
                        tax_mode: None,
                        account_id: Some(account),
                        dimension_set_id: None,
                        source_line_ref: None,
                        tax: Default::default(),
                    }],
                    tax: Default::default(),
                },
            )
            .await
            .expect("draft"),
        );
        id_of(&result["header_id"])
    }

    /// A registered bill submitted by the owner; approved by the second person
    /// when asked.
    async fn bill(&self, amount: &str, approve: bool) -> Uuid {
        let header = self.draft(docs::DocumentKind::Bill, amount).await;
        let n = self.next();
        committed(
            payables::service::register_bill(
                &self.registry,
                &self.ctx,
                &format!("register-{n}"),
                payables::types::RegisterSpec {
                    header_id: header,
                    vendor_reference: format!("SUP-{n}"),
                    vendor_invoice_date: AccountingDate::from_naive(self.today),
                    evidence_id: None,
                    beneficiary_id: None,
                    allow_ref_collision: false,
                },
            )
            .await
            .expect("register"),
        );
        let bill = id_of(
            &self
                .sql(&format!(
                    "SELECT bill_id::text AS id FROM ap_bills WHERE header_id = '{header}'"
                ))
                .await[0]["id"],
        );
        committed(
            payables::service::submit_bill(
                &self.registry,
                &self.ctx,
                &format!("submit-{n}"),
                payables::types::SubmitSpec {
                    bill_id: bill,
                    accounting_date: AccountingDate::from_naive(self.today),
                },
            )
            .await
            .expect("submit"),
        );
        if approve {
            committed(
                payables::service::decide_bill(
                    &self.registry,
                    &self.approver,
                    &format!("decide-{n}"),
                    payables::types::DecideSpec {
                        bill_id: bill,
                        decision: "APPROVE".into(),
                        reason: None,
                    },
                )
                .await
                .expect("decide"),
            );
        }
        bill
    }

    async fn line(&self, amount: &str, money_in: bool) -> Uuid {
        let (line, row, command) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let direction = if money_in { "CREDIT" } else { "DEBIT" };
        let (index, import, bank, entity, today) =
            (self.next(), self.import, self.bank, self.entity, self.today);
        self.exec(&format!(
            "INSERT INTO bank_import_rows (staged_row_id, import_id, entity_id, bank_account_id, \
             row_index, source_row_key, raw, status) \
             VALUES ('{row}','{import}','{entity}','{bank}',{index},'{:064x}','{{}}','COMMITTED'); \
             INSERT INTO bank_statement_lines (bank_line_id, import_id, staged_row_id, entity_id, \
             bank_account_id, source_row_key, line_fingerprint, booking_date, amount, currency, \
             direction, description, raw, commit_command_id) \
             VALUES ('{line}','{import}','{row}','{entity}','{bank}','{:064x}','{:064x}','{today}', \
             {amount},'INR','{direction}','UPI stationery shop','{{}}','{command}')",
            row.as_u128(),
            line.as_u128(),
            line.as_u128(),
        ))
        .await;
        line
    }

    /// An issued invoice and its open item.
    async fn open_invoice(&self, amount: &str) -> Uuid {
        let header = self.draft(docs::DocumentKind::Invoice, amount).await;
        let version = self
            .sql(&format!(
                "SELECT row_version FROM commercial_headers_v2 WHERE header_id = '{header}'"
            ))
            .await[0]["row_version"]
            .as_i64()
            .unwrap();
        let n = self.next();
        committed(
            docs::issue_document(
                &self.registry,
                &self.ctx,
                &format!("issue-{n}"),
                docs::IssueSpec {
                    header_id: header,
                    expected_version: version,
                    series_id: None,
                    book_id: Some(self.book),
                    accounting_date: AccountingDate::from_naive(self.today),
                    issue_date: None,
                    approval_id: None,
                    rate_version_id: None,
                },
            )
            .await
            .expect("issue"),
        );
        id_of(
            &self
                .sql(&format!(
                    "SELECT open_item_id::text AS id FROM ar_open_items WHERE origin_header_id = '{header}'"
                ))
                .await[0]["id"],
        )
    }

    /// Money received and not applied to anything.
    async fn receipt(&self, amount: Decimal) -> Uuid {
        let n = self.next();
        let funding = id_of(
            &self
                .sql("SELECT id::text AS id FROM chart_of_accounts WHERE account_number = '1000'")
                .await[0]["id"],
        );
        committed(
            settlements::service::record_receipt(
                &self.registry,
                &self.ctx,
                &format!("receipt-{n}"),
                settlements::RecordSpec {
                    source_ref: format!("receipt-{n}"),
                    amount,
                    currency: "INR".into(),
                    party_id: self.customer,
                    book_id: self.book,
                    funding_account_id: funding,
                    accounting_date: AccountingDate::from_naive(self.today),
                    channel: settlements::PaymentChannel::Manual,
                    evidence_id: None,
                    provider_source: None,
                    beneficiary_id: None,
                    targets: vec![],
                },
            )
            .await
            .expect("receipt"),
        );
        id_of(
            &self
                .sql(&format!(
                    "SELECT payment_id::text AS id FROM payment_records WHERE source_ref = 'receipt-{n}'"
                ))
                .await[0]["id"],
        )
    }

    /// Money paid to the vendor and not applied to anything.
    async fn paid_in_advance(&self, amount: Decimal) -> Uuid {
        let n = self.next();
        let funding = id_of(
            &self
                .sql("SELECT id::text AS id FROM chart_of_accounts WHERE account_number = '1000'")
                .await[0]["id"],
        );
        committed(
            settlements::service::record_payment(
                &self.registry,
                &self.ctx,
                &format!("paid-{n}"),
                settlements::RecordSpec {
                    source_ref: format!("paid-{n}"),
                    amount,
                    currency: "INR".into(),
                    party_id: self.vendor,
                    book_id: self.book,
                    funding_account_id: funding,
                    accounting_date: AccountingDate::from_naive(self.today),
                    channel: settlements::PaymentChannel::Manual,
                    evidence_id: None,
                    provider_source: None,
                    beneficiary_id: None,
                    targets: vec![],
                },
            )
            .await
            .expect("payment"),
        );
        id_of(
            &self
                .sql(&format!(
                    "SELECT payment_id::text AS id FROM payment_records WHERE source_ref = 'paid-{n}'"
                ))
                .await[0]["id"],
        )
    }

    async fn item(&self) -> Uuid {
        let n = self.next();
        let result = committed(
            master::upsert_catalog_item(
                &self.registry,
                &self.ctx,
                &format!("item-{n}"),
                md::CatalogItemSpec {
                    sku: format!("CONS-{n}"),
                    label: "Consulting".into(),
                    description: "Per hour".into(),
                    item_kind: md::CatalogItemKind::Service,
                    uom: Some(md::UomInput {
                        code: "HR".into(),
                        label: "Hour".into(),
                        dimension: md::UomDimension::Count,
                        base_ratio: None,
                    }),
                    price: Some(md::PriceInput {
                        price_list: "BASE".into(),
                        currency: "INR".into(),
                        unit_price: "1000".into(),
                        valid_from: self.today.pred_opt().unwrap().to_string(),
                        valid_to: None,
                    }),
                    hsn_sac: Some("9983".into()),
                    tax_category: None,
                },
            )
            .await
            .expect("item"),
        );
        id_of(&result["catalog_item_id"])
    }

    /// One Agent-mode chat turn in which the model calls `tool` once.
    async fn turn(&self, tool: &str, args: Value) -> (RunnerEngine, Run) {
        let model = dsir::TestCompletionModel::new(vec![
            AssistantContent::tool_call("call-1", tool, args),
            AssistantContent::text("done."),
        ]);
        let lm = dsir::LM::builder()
            .base_url("http://127.0.0.1:9".to_string())
            .api_key("unused".to_string())
            .build()
            .await
            .expect("base lm")
            .with_client(dsir::LMClient::Test(model))
            .await
            .expect("scripted lm");
        let engine =
            RunnerEngine::new(Arc::clone(&self.registry), None, Fanout::default()).with_lm(lm);
        let conversation = store::create_conversation(&self.registry, &self.chat, None)
            .await
            .expect("conversation");
        let run = engine
            .start_run(
                &self.chat,
                conversation.id,
                StartRunRequest {
                    message: "please do it".into(),
                    mode: Some("act".into()),
                    model_id: None,
                    context_refs: None,
                    attachment_ids: None,
                    idempotency_key: None,
                    step_budget: None,
                    tool_call_budget: None,
                    token_budget: None,
                    profile: Some("agent.copilot".into()),
                },
            )
            .await
            .expect("run starts");
        let run = self.settle(run.id).await;
        (engine, run)
    }

    async fn settle(&self, run_id: Uuid) -> Run {
        for _ in 0..800 {
            let run = store::get_run(&self.registry, &self.chat, run_id)
                .await
                .expect("run");
            if matches!(
                run.status,
                RunStatus::Completed
                    | RunStatus::Failed
                    | RunStatus::Cancelled
                    | RunStatus::AwaitingApproval
            ) {
                return run;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        panic!("run {run_id} never settled")
    }

    async fn tool_result(&self, run: &Run) -> Value {
        let rows = self
            .sql(&format!(
                "SELECT result FROM ai_tool_calls WHERE run_id = '{}'",
                run.id
            ))
            .await;
        rows.first()
            .map(|r| r["result"].clone())
            .unwrap_or(Value::Null)
    }

    /// The tool call parked for a person.
    async fn park(&self, tool: &str, args: &Value) -> (RunnerEngine, Run, WriteProposal) {
        let (engine, run) = self.turn(tool, args.clone()).await;
        assert_eq!(
            run.status,
            RunStatus::AwaitingApproval,
            "{tool}: {}",
            self.tool_result(&run).await
        );
        let proposal = store::pending_proposal_for_run(&self.registry, &self.chat, run.id)
            .await
            .expect("proposal read")
            .expect("pending proposal");
        (engine, run, proposal)
    }

    /// The tool refused the call before it could be parked.
    async fn refused(&self, tool: &str, args: Value, why: &str) {
        let (_, run) = self.turn(tool, args).await;
        assert_eq!(run.status, RunStatus::Completed, "{tool}: parked");
        let result = self.tool_result(&run).await.to_string();
        assert!(result.contains(why), "{tool}: expected {why}, got {result}");
    }

    async fn receipts(&self, op: &str) -> i64 {
        self.count(&format!(
            "command_receipts WHERE operation = '{op}' AND state = 'SUCCEEDED'"
        ))
        .await
    }

    /// The whole contract of one everyday tool. `state` reads what the write
    /// changes (never the version); `moved` bumps the bound record's version.
    /// Returns the preview the person read and the state after the write.
    async fn prove(
        &self,
        tool: &str,
        op: &str,
        args: Value,
        state: &str,
        moved: &str,
    ) -> (Value, Value) {
        let before = self.sql(state).await;
        let ran = self.receipts(op).await;
        let consumed = format!(
            "approvals WHERE operation = '{op}' AND proposal_ref LIKE 'copilot:%' \
             AND consumed_command_id IS NOT NULL"
        );

        // Held: nothing has happened, and nothing does if the person says no.
        let (engine, run, proposal) = self.park(tool, &args).await;
        assert_eq!(
            self.sql(state).await,
            before,
            "{tool}: wrote before a person"
        );
        assert_eq!(self.receipts(op).await, ran, "{tool}: ran before a person");
        let preview = proposal.target.as_ref().expect("target")["preview"].clone();
        let words = preview.to_string();
        for value in args.as_object().expect("arguments").values() {
            if let Some(id) = value.as_str().filter(|v| Uuid::parse_str(v).is_ok()) {
                assert!(
                    !words.contains(id),
                    "{tool}: an id reached the preview: {words}"
                );
            }
        }
        engine
            .resolve_proposal(&self.chat, proposal.id, false)
            .await
            .expect("reject");
        self.settle(run.id).await;
        assert_eq!(self.sql(state).await, before, "{tool}: wrote after a no");
        assert_eq!(self.receipts(op).await, ran, "{tool}: ran after a no");

        // Stale: the record moved between what was shown and the click.
        let (engine, run, proposal) = self.park(tool, &args).await;
        self.exec(moved).await;
        engine
            .resolve_proposal(&self.chat, proposal.id, true)
            .await
            .expect("approve");
        let run = self.settle(run.id).await;
        let result = self.tool_result(&run).await;
        assert!(
            result.to_string().contains("preview_stale"),
            "{tool}: not stale: {result}"
        );
        assert_eq!(self.sql(state).await, before, "{tool}: a stale click wrote");
        assert_eq!(self.receipts(op).await, ran, "{tool}: a stale click ran");

        // Approved: once, through the gate, under the gate's own approval.
        let approvals = self.count(&consumed).await;
        let (engine, run, proposal) = self.park(tool, &args).await;
        engine
            .resolve_proposal(&self.chat, proposal.id, true)
            .await
            .expect("approve");
        let run = self.settle(run.id).await;
        let result = self.tool_result(&run).await;
        assert_eq!(result["status"]["success"], json!(true), "{tool}: {result}");
        assert_eq!(run.status, RunStatus::Completed, "{tool}: {run:?}");
        assert_eq!(self.receipts(op).await, ran + 1, "{tool}: not exactly once");
        assert!(
            self.count(&consumed).await > approvals,
            "{tool}: the gate's approval was not consumed"
        );
        // A second click on the same proposal runs nothing more.
        let _ = engine.resolve_proposal(&self.chat, proposal.id, true).await;
        assert_eq!(
            self.receipts(op).await,
            ran + 1,
            "{tool}: a second click ran"
        );
        let after = self.sql(state).await;
        assert_ne!(after, before, "{tool}: nothing changed");
        (preview, after[0].clone())
    }
}

fn says(preview: &Value, expected: &[&str]) {
    let words = preview.to_string();
    for e in expected {
        assert!(words.contains(e), "the preview does not say {e}: {words}");
    }
}

#[tokio::test]
async fn issuing_an_invoice_is_held_then_runs_once() {
    let Some(w) = world().await else {
        return;
    };
    let header = w.draft(docs::DocumentKind::Invoice, "1500").await;
    let (preview, after) = w
        .prove(
            "ar.issue_invoice",
            "commercial.document.issue",
            json!({"invoice_id": header.to_string(), "issue_date": w.today.to_string()}),
            &format!(
                "SELECT status, document_number, \
                 (SELECT COUNT(*) FROM ar_open_items o WHERE o.origin_header_id = h.header_id) AS open_items \
                 FROM commercial_headers_v2 h WHERE header_id = '{header}'"
            ),
            &format!("UPDATE commercial_headers_v2 SET row_version = row_version + 1 WHERE header_id = '{header}'"),
        )
        .await;
    says(&preview, &["Acme Corp", "1500.0000", "cannot be undone"]);
    assert_eq!(after["status"], "ISSUED");
    assert_eq!(after["document_number"], "INV-1");
    assert_eq!(after["open_items"], 1);

    // A series that wants its own approval is not offered: the domain check
    // stays a person's.
    let other = w.draft(docs::DocumentKind::Invoice, "10").await;
    w.series("INV", docs::DocumentKind::Invoice, true).await;
    w.refused(
        "ar.issue_invoice",
        json!({"invoice_id": other.to_string(), "issue_date": w.today.to_string()}),
        "needs its own approval",
    )
    .await;
    w.finish().await;
}

#[tokio::test]
async fn posting_an_approved_bill_is_held_then_runs_once() {
    let Some(w) = world().await else {
        return;
    };
    // A bill nobody has approved is not offered.
    let waiting = w.bill("80", false).await;
    w.refused(
        "payables.post_bill",
        json!({"bill_id": waiting.to_string()}),
        "only a bill another person has approved",
    )
    .await;

    let bill = w.bill("750", true).await;
    let (preview, after) = w
        .prove(
            "payables.post_bill",
            "payables.bill.post",
            json!({"bill_id": bill.to_string()}),
            &format!(
                "SELECT lifecycle, (open_item_id IS NOT NULL) AS owed FROM ap_bills WHERE bill_id = '{bill}'"
            ),
            &format!("UPDATE ap_bills SET event_seq = event_seq + 1, row_version = row_version + 1 WHERE bill_id = '{bill}'"),
        )
        .await;
    says(&preview, &["Supply Co", "750.0000", "cannot be undone"]);
    assert_eq!(after["lifecycle"], "POSTED");
    assert_eq!(after["owed"], true);
    w.finish().await;
}

#[tokio::test]
async fn recording_an_expense_is_held_then_runs_once() {
    let Some(w) = world().await else {
        return;
    };
    let bank = w.bank;
    let (preview, after) = w
        .prove(
            "purchases.record_expense",
            "purchases.expense.record",
            json!({
                "bank_account_id": bank.to_string(), "account_id": w.expense.to_string(),
                "expense_date": w.today.to_string(), "amount": "450.50", "memo": "Printer paper"
            }),
            "SELECT COUNT(*) AS journals, \
             (SELECT COALESCE(SUM(debit_amount), 0)::text FROM book_journal_lines l \
               JOIN chart_of_accounts a ON a.id = l.account_id WHERE a.account_number = '5000') AS spent \
             FROM book_journals",
            &format!("UPDATE bank_accounts SET row_version = row_version + 1 WHERE bank_account_id = '{bank}'"),
        )
        .await;
    says(
        &preview,
        &["450.5000", "Main", "Office expense", "cannot be undone"],
    );
    assert_eq!(after["journals"], 1);
    assert_eq!(after["spent"], "450.5000");
    w.finish().await;
}

#[tokio::test]
async fn categorising_a_bank_line_is_held_then_runs_once() {
    let Some(w) = world().await else {
        return;
    };
    let line = w.line("320.00", false).await;
    // Money out never goes to an income account here.
    w.refused(
        "bank.categorize_line",
        json!({"bank_line_id": line.to_string(), "account_id": w.income.to_string(), "memo": "x"}),
        "an expense account",
    )
    .await;
    let (preview, after) = w
        .prove(
            "bank.categorize_line",
            "banking.line.categorize",
            json!({"bank_line_id": line.to_string(), "account_id": w.expense.to_string(), "memo": "Stationery"}),
            &format!(
                "SELECT recon_status, (SELECT COUNT(*) FROM book_journals) AS journals \
                 FROM bank_statement_lines WHERE bank_line_id = '{line}'"
            ),
            &format!("UPDATE bank_statement_lines SET row_version = row_version + 1 WHERE bank_line_id = '{line}'"),
        )
        .await;
    says(
        &preview,
        &[
            "320.0000",
            "UPI stationery shop",
            "Office expense",
            "cannot be undone",
        ],
    );
    assert_ne!(after["recon_status"], "QUEUED");
    assert_eq!(after["journals"], 1);

    // Money in goes to an income account.
    let received = w.line("90.00", true).await;
    let (engine, run, proposal) = w
        .park(
            "bank.categorize_line",
            &json!({"bank_line_id": received.to_string(), "account_id": w.income.to_string(), "memo": "Counter sale"}),
        )
        .await;
    engine
        .resolve_proposal(&w.chat, proposal.id, true)
        .await
        .expect("approve");
    let run = w.settle(run.id).await;
    assert_eq!(w.tool_result(&run).await["status"]["success"], json!(true));
    assert_eq!(w.count("book_journals").await, 2);
    w.finish().await;
}

#[tokio::test]
async fn applying_a_payment_is_held_then_runs_once() {
    let Some(w) = world().await else {
        return;
    };
    let item = w.open_invoice("1000").await;
    let payment = w.receipt(Decimal::from(600)).await;
    let (preview, after) = w
        .prove(
            "payments.apply_to_open_items",
            "payments.unapplied.apply",
            json!({
                "payment_id": payment.to_string(), "accounting_date": w.today.to_string(),
                "allocations": [{"open_item_id": item.to_string(), "amount": "250"}]
            }),
            &format!(
                "SELECT (SELECT open_amount::text FROM ar_open_items WHERE open_item_id = '{item}') AS owed, \
                 unapplied_amount::text AS unapplied FROM payment_records WHERE payment_id = '{payment}'"
            ),
            &format!("UPDATE payment_records SET row_version = row_version + 1 WHERE payment_id = '{payment}'"),
        )
        .await;
    says(
        &preview,
        &["Acme Corp", "INV-1", "250.0000", "1000.0000", "750.0000"],
    );
    assert!(!preview.to_string().contains(&item.to_string()));
    assert_eq!(after["owed"], "750.0000");
    assert_eq!(after["unapplied"], "350.0000");

    // Money paid to a vendor applies to their bill the same way.
    let bill = w.bill("400", true).await;
    let (engine, run, proposal) = w
        .park("payables.post_bill", &json!({"bill_id": bill.to_string()}))
        .await;
    engine
        .resolve_proposal(&w.chat, proposal.id, true)
        .await
        .expect("approve");
    w.settle(run.id).await;
    let payable = id_of(
        &w.sql(&format!(
            "SELECT open_item_id::text AS id FROM ap_bills WHERE bill_id = '{bill}'"
        ))
        .await[0]["id"],
    );
    let paid = w.paid_in_advance(Decimal::from(150)).await;
    let (preview, after) = w
        .prove(
            "payments.apply_to_open_items",
            "payments.unapplied.apply",
            json!({
                "payment_id": paid.to_string(), "accounting_date": w.today.to_string(),
                "allocations": [{"open_item_id": payable.to_string(), "amount": "150"}]
            }),
            &format!(
                "SELECT (SELECT open_amount::text FROM ap_open_items WHERE open_item_id = '{payable}') AS owed, \
                 unapplied_amount::text AS unapplied FROM payment_records WHERE payment_id = '{paid}'"
            ),
            &format!("UPDATE payment_records SET row_version = row_version + 1 WHERE payment_id = '{paid}'"),
        )
        .await;
    says(
        &preview,
        &["money paid to Supply Co", "400.0000", "250.0000"],
    );
    assert_eq!(after["owed"], "250.0000");
    assert_eq!(after["unapplied"], "0.0000");
    w.finish().await;
}

#[tokio::test]
async fn editing_a_contact_is_held_then_runs_once() {
    let Some(w) = world().await else {
        return;
    };
    let vendor = w.vendor;
    let (preview, after) = w
        .prove(
            "party.update_details",
            "commercial.party.update",
            json!({"party_id": vendor.to_string(), "display_name": "Supply Company", "notes": "Calls on Mondays"}),
            &format!("SELECT display_name, notes FROM parties WHERE party_id = '{vendor}'"),
            &format!("UPDATE parties SET row_version = row_version + 1 WHERE party_id = '{vendor}'"),
        )
        .await;
    says(
        &preview,
        &["Supply Co", "Supply Company", "Calls on Mondays"],
    );
    assert_eq!(after["display_name"], "Supply Company");
    assert_eq!(after["notes"], "Calls on Mondays");

    // A contact that can be paid keeps its name.
    w.exec(&format!(
        "INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) \
         VALUES ('{}','{}','{vendor}','PAYEE','{}')",
        Uuid::new_v4(),
        w.entity,
        Uuid::new_v4()
    ))
    .await;
    w.refused(
        "party.update_details",
        json!({"party_id": vendor.to_string(), "display_name": "Someone Else"}),
        "can be paid",
    )
    .await;
    w.finish().await;
}

#[tokio::test]
async fn editing_an_item_is_held_then_runs_once() {
    let Some(w) = world().await else {
        return;
    };
    let item = w.item().await;
    let (preview, after) = w
        .prove(
            "catalog.update_item",
            "commercial.catalog.upsert",
            json!({"item_id": item.to_string(), "name": "Advisory", "unit_price": "1250"}),
            &format!(
                "SELECT label, description, uom_code, hsn_sac, \
                 (SELECT jsonb_agg(unit_price::numeric(28,4)::text ORDER BY valid_from) \
                    FROM prices p WHERE p.catalog_item_id = c.catalog_item_id) AS prices \
                 FROM catalog_items c WHERE catalog_item_id = '{item}'"
            ),
            &format!("UPDATE catalog_items SET row_version = row_version + 1 WHERE catalog_item_id = '{item}'"),
        )
        .await;
    says(
        &preview,
        &["Consulting", "Advisory", "1000.0000 INR", "1250.0000 INR"],
    );
    assert_eq!(after["label"], "Advisory");
    // Everything the model did not name is carried over.
    assert_eq!(after["description"], "Per hour");
    assert_eq!(after["uom_code"], "HR");
    assert_eq!(after["hsn_sac"], "9983");
    assert_eq!(after["prices"], json!(["1000.0000", "1250.0000"]));
    w.finish().await;
}

/// A person may take longer to answer than a model turn is allowed. The wait is
/// not counted against the run, whether they say yes, no, or nothing at all.
#[tokio::test]
async fn answering_after_the_run_limit_still_finishes_the_run() {
    let Some(w) = world().await else {
        return;
    };
    let item = w.item().await;
    let rename = |name: &str| json!({"item_id": item.to_string(), "name": name});
    let overdue = |run: Uuid| {
        format!("UPDATE ai_runs SET deadline = NOW() - INTERVAL '1 minute' WHERE id = '{run}'")
    };

    for (approve, name) in [(false, "Advisory"), (true, "Counsel")] {
        let (engine, run, proposal) = w.park("catalog.update_item", &rename(name)).await;
        w.exec(&overdue(run.id)).await;
        engine
            .resolve_proposal(&w.chat, proposal.id, approve)
            .await
            .expect("resolve");
        let run = w.settle(run.id).await;
        assert_eq!(
            run.status,
            RunStatus::Completed,
            "approve={approve}: {:?}",
            run.error
        );
    }

    let (engine, run, proposal) = w.park("catalog.update_item", &rename("Retainer")).await;
    w.exec(&overdue(run.id)).await;
    w.exec(&format!(
        "UPDATE ai_write_proposals SET expires_at = NOW() - INTERVAL '1 minute' WHERE id = '{}'",
        proposal.id
    ))
    .await;
    engine.sweep_expired_once(&w.chat);
    let mut run = w.settle(run.id).await;
    for _ in 0..200 {
        if run.status != RunStatus::AwaitingApproval {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        run = w.settle(run.id).await;
    }
    assert_eq!(run.status, RunStatus::Completed, "expiry: {:?}", run.error);
    w.finish().await;
}

/// A workspace that allows everything still holds each of these for a person,
/// and an amount rule that refuses still sees the amount.
#[tokio::test]
async fn no_policy_lets_one_run_alone_and_amount_rules_still_refuse() {
    let Some(w) = world().await else {
        return;
    };
    let install = |default_effect: PolicyEffect, rules: Vec<NewPolicyRule>| {
        let n = w.next();
        let w = &w;
        async move {
            committed(
                workflow::upsert_policy_set(
                    &w.registry,
                    &w.ctx,
                    &format!("policy-{n}"),
                    NewPolicySet {
                        name: "default".into(),
                        description: None,
                        default_effect,
                        rules,
                        activate: true,
                    },
                )
                .await
                .expect("policy"),
            );
        }
    };
    let item = w.item().await;
    let expense = json!({
        "bank_account_id": w.bank.to_string(), "account_id": w.expense.to_string(),
        "expense_date": w.today.to_string(), "amount": "900", "memo": "Chairs"
    });

    install(PolicyEffect::Allow, vec![]).await;
    w.park("purchases.record_expense", &expense).await;
    w.park(
        "catalog.update_item",
        &json!({"item_id": item.to_string(), "unit_price": "1200"}),
    )
    .await;
    assert_eq!(w.count("book_journals").await, 0);

    install(
        PolicyEffect::RequireApproval,
        vec![NewPolicyRule {
            rule_key: "big".into(),
            name: "Refuse large changes".into(),
            ordinal: 1,
            effect: PolicyEffect::Deny,
            condition: json!([{"op": "amount_gt", "currency": "INR", "value": "500.0000"}]),
            approval_spec: None,
        }],
    )
    .await;
    w.refused(
        "purchases.record_expense",
        expense,
        "refused by workspace policy",
    )
    .await;
    w.refused(
        "catalog.update_item",
        json!({"item_id": item.to_string(), "unit_price": "1200"}),
        "refused by workspace policy",
    )
    .await;
    w.finish().await;
}

/// A held call says that it waits for a person, and ends however that is
/// decided: made, refused, lapsed or cancelled. One that was parked before
/// parking said so ends too, and nothing else about the past is touched.
#[tokio::test]
async fn a_held_call_shows_as_waiting_and_ends_when_decided() {
    let Some(w) = world().await else {
        return;
    };
    let item = w.item().await;
    let rename = |label: &str| json!({"item_id": item.to_string(), "name": label});
    let world = &w;
    let call = |run: Uuid| async move {
        let rows = world
            .sql(&format!(
                "SELECT status, error_code, finished_at IS NOT NULL AS ended \
                 FROM ai_tool_calls WHERE run_id = '{run}'"
            ))
            .await;
        assert_eq!(rows.len(), 1, "{rows:?}");
        rows[0].clone()
    };
    let ended =
        |status: &str, code: Value| json!({"status": status, "error_code": code, "ended": true});
    let waiting = json!({"status": "awaiting_approval", "error_code": null, "ended": false});

    for (label, approve, as_before) in [
        ("Retainer", true, false),
        ("Advice", false, false),
        ("Counsel", false, true),
    ] {
        let (engine, run, proposal) = w.park("catalog.update_item", &rename(label)).await;
        assert_eq!(call(run.id).await, waiting);
        if as_before {
            w.exec(&format!(
                "UPDATE ai_tool_calls SET status = 'running' WHERE run_id = '{}'",
                run.id
            ))
            .await;
        }
        engine
            .resolve_proposal(&w.chat, proposal.id, approve)
            .await
            .expect("decided");
        let want = match approve {
            true => ended("completed", Value::Null),
            false => ended("denied", json!("rejected_by_user")),
        };
        assert_eq!(call(run.id).await, want, "{label}");
        w.settle(run.id).await;
    }

    let (engine, run, _) = w.park("catalog.update_item", &rename("Cancelled")).await;
    engine.cancel_run(&w.chat, run.id).await.expect("cancelled");
    assert_eq!(call(run.id).await, ended("cancelled", Value::Null));

    let (_, run, proposal) = w.park("catalog.update_item", &rename("Lapsed")).await;
    w.exec(&format!(
        "UPDATE ai_write_proposals SET expires_at = NOW() - INTERVAL '1 minute' WHERE id = '{}'",
        proposal.id
    ))
    .await;
    store::sweep_expired_proposals(&w.registry, &w.chat)
        .await
        .expect("sweep");
    assert_eq!(call(run.id).await, ended("expired", Value::Null));
    w.finish().await;
}
