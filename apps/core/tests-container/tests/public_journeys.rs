//! HC10-A — public money journeys end-to-end on real PostgreSQL
//! (HC-T07 money-in, HC-T08 money-out).
//!
//! Every step goes through the public `/api/v2/finance/*` surface via
//! `common::v2_client::V2Client` — the same command-envelope / typed-read /
//! outcome-recovery contract the shipped web + mobile clients
//! (`apps/web/src/lib/finance.ts`, `apps/mobile/src/lib/finance.ts`) use.
//! No test calls a domain service directly; a step with no public path
//! would be reported BLOCKED rather than fabricated.
//!
//! Journey contract asserted after each step:
//!   * exact `Decimal` balances rendered at 4dp (`format_money`),
//!   * valid lifecycle transitions only,
//!   * evidence rows + stable receipts (receipt ids, business ids,
//!     payload digests survive recovery reads),
//!   * byte-stable replay of the same source key (`replayed: true`,
//!     same `command_id`, no second economic effect).

#[path = "common/bank_details.rs"]
mod bank_details;
mod common;
mod finance_harness;

use std::collections::BTreeMap;
use std::sync::Arc;

use finance_harness::fixtures::{FinanceHarness, TenantFixture};
use sea_orm::ConnectionTrait;
use serde_json::{json, Value};
use uuid::Uuid;

use common::v2_client::{bid, result_id, V2Client};
use core_lib::finance::{authorization, context, identity};

const SECRET: &str = "public-journeys-secret";
const OK: axum::http::StatusCode = axum::http::StatusCode::OK;

fn mint(user: Uuid, tenant: &TenantFixture, scopes: &[&str]) -> String {
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &json!({
            "sub": user.to_string(),
            "exp": chrono::Utc::now().timestamp() + 86_400,
            "active_tenant_context": tenant.tenant_id.to_string(),
            "tenant_mappings": [{
                "tenant_id": tenant.tenant_id.to_string(),
                "schema_name": tenant.schema,
                "scopes": scopes,
            }],
        }),
        &jsonwebtoken::EncodingKey::from_secret(SECRET.as_bytes()),
    )
    .unwrap()
}

/// Full capability scope set (COMPANY_OWNER superset incl. approvals).
const OWNER_PLUS: &[&str] = &[
    "ledger:read",
    "ledger:write",
    "tax:read",
    "tax:write",
    "media:read",
    "media:write",
    "copilot:write",
    "workspace:read",
    "workspace:write",
    "invoice:approve",
];

/// The approver principal — read scopes + the approve capability only.
/// `requester_neq_approver` SoD would be vacuous if the requester could
/// decide their own approvals.
const APPROVER_SCOPES: &[&str] = &[
    "ledger:read",
    "tax:read",
    "media:read",
    "workspace:read",
    "invoice:approve",
];

struct Jx {
    /// Kept alive for the test's duration — dropping it tears the
    /// container databases down.
    #[allow(dead_code)]
    harness: FinanceHarness,
    #[allow(dead_code)]
    tenant: TenantFixture,
    owner: V2Client,
    approver: V2Client,
    #[allow(dead_code)]
    entity_id: Uuid,
    book_id: Uuid,
}

async fn fixture(label: &str) -> Option<Jx> {
    if common::docker_tests_disabled() {
        eprintln!("Docker tests disabled via SKIP_DOCKER_TESTS");
        return None;
    }
    let _guard = core_lib::tests_env_lock().await;
    std::env::set_var(core_lib::auth::JWT_SIGNING_SECRET_ENV, SECRET);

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

    // Two principals — requester (owner) and approver — both seeded in the
    // catalog BEFORE tenant→entity mapping so `map_existing_tenant` mirrors
    // both into `entity_memberships` (the approver needs membership for the
    // SoD eligibility check).
    let owner = Uuid::new_v4();
    let approver = Uuid::new_v4();
    for (user, scopes) in [(owner, OWNER_PLUS), (approver, APPROVER_SCOPES)] {
        harness
            .registry
            .catalog
            .execute_unprepared(&format!(
                "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
                 VALUES ('{user}','{user}@pj.test','!external-auth','','') \
                 ON CONFLICT (id) DO NOTHING"
            ))
            .await
            .expect("catalog user");
        harness
            .registry
            .catalog
            .execute_unprepared(&format!(
                "INSERT INTO global_catalog.tenant_assignments \
                 (user_id,tenant_id,assigned_role,granted_scopes) \
                 VALUES ('{user}','{}','COMPANY_OWNER',\
                 ARRAY[{}]::text[])",
                tenant.tenant_id,
                scopes
                    .iter()
                    .map(|s| format!("'{s}'"))
                    .collect::<Vec<_>>()
                    .join(",")
            ))
            .await
            .expect("catalog assign");
    }

    let mapped = identity::map_existing_tenant(&harness.registry, tenant.tenant_id)
        .await
        .expect("map tenant");

    let ht = harness.begin_tx(&tenant).await;
    let book = context::provision_primary_book(&ht.tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("primary book");
    // Canonical kernel + every journey domain — identical DDL constants to
    // the api_v2_surface fixture (the migration-parity lanes prove them
    // byte-identical to the migrations).
    for (name, ddl) in [
        ("commands", core_lib::finance::commands::ddl::TENANT_DDL),
        ("jobs", core_lib::finance::jobs::ddl::JOBS_TENANT_DDL),
        ("evidence", core_lib::finance::evidence::ddl::TENANT_DDL),
        (
            "workflow",
            core_lib::finance::workflow::ddl::WORKFLOW_TENANT_DDL,
        ),
        (
            "master_data",
            core_lib::finance::commercial::master_data::TENANT_DDL,
        ),
        ("posting", core_lib::finance::posting::ddl::TENANT_DDL),
        (
            "documents",
            core_lib::finance::commercial::documents::ddl::TENANT_DDL,
        ),
        (
            "receivables",
            core_lib::finance::receivables::ddl::TENANT_DDL,
        ),
        ("payables", core_lib::finance::payables::ddl::TENANT_DDL),
        (
            "settlements",
            core_lib::finance::settlements::ddl::TENANT_DDL,
        ),
        ("banking", core_lib::finance::banking::TENANT_DDL),
        (
            "reconciliation",
            core_lib::finance::reconciliation::service::ddl::TENANT_DDL,
        ),
    ] {
        ht.exec(ddl)
            .await
            .unwrap_or_else(|e| panic!("{name} ddl applies: {e}"));
    }
    ht.exec(&bank_details::setup(
        mapped.entity_id,
        &[("primary", "9876"), ("moved", "5555")],
    ))
    .await
    .expect("sealed accounts");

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
    for (seq, name, start, end) in [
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
                start_date: context::AccountingDate::parse(start).unwrap(),
                end_date: context::AccountingDate::parse(end).unwrap(),
            },
        )
        .await
        .expect("fiscal period");
    }
    // Chart covering both journeys: bank, AR/AP control, customer + vendor
    // advance parking, revenue/expense defaults, a bank-fee expense account
    // for recon adjustments, and a suspense account.
    ht.exec(
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) \
         VALUES \
         ('1000','Operating bank','ASSET',0,true), \
         ('1200','Accounts receivable','ASSET',0,true), \
         ('1500','Vendor advances','ASSET',0,true), \
         ('2000','Accounts payable','LIABILITY',0,true), \
         ('2200','Customer deposits','LIABILITY',0,true), \
         ('4000','Revenue','REVENUE',0,true), \
         ('5000','Expense','EXPENSE',0,true), \
         ('5100','Bank fees','EXPENSE',0,true), \
         ('6000','Opening equity','EQUITY',0,true), \
         ('9990','Suspense','EQUITY',0,true)",
    )
    .await
    .expect("chart seed");
    ht.commit().await.expect("fixture commit");

    // Media backend for the evidence-anchored import path (HC10-G): a
    // per-test local bucket so `POST /api/v1/media` + `evidence.register`
    // + `banking.import.stage{evidence_id}` run the real upload chain.
    let media_root = std::env::temp_dir().join(format!("pj-media-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&media_root).expect("media root");
    let router = axum::Router::new()
        .merge(core_lib::api::v2::v2_router())
        .merge(core_lib::api::api_router(4 * 1024 * 1024))
        .with_state(core_lib::AppState {
            schema: Arc::new(core_lib::graphql::build_schema()),
            registry: Some(harness.registry.clone()),
            auth_verifier: None,
            media_backend: Some(Arc::new(core_lib::media::MediaBackend::Local {
                root: media_root,
            })),
            runner: None,
            local: None,
        });
    let owner_client = V2Client {
        router: router.clone(),
        token: mint(owner, &tenant, OWNER_PLUS),
        entity_id: mapped.entity_id,
        book_id: book.id,
    };
    let approver_client = V2Client {
        router,
        token: mint(approver, &tenant, APPROVER_SCOPES),
        entity_id: mapped.entity_id,
        book_id: book.id,
    };

    Some(Jx {
        harness,
        tenant,
        owner: owner_client,
        approver: approver_client,
        entity_id: mapped.entity_id,
        book_id: book.id,
    })
}

// ---------------------------------------------------------------------------
// journey helpers (public surface only)
// ---------------------------------------------------------------------------

/// Public read `core/accounts` → account_number → chart id.
async fn chart(c: &V2Client) -> BTreeMap<String, String> {
    let (status, body) = c.read("core", "accounts", &[], None).await;
    assert_eq!(status, OK, "{body}");
    body["data"]["items"]
        .as_array()
        .expect("accounts items")
        .iter()
        .filter_map(|a| {
            Some((
                a["account_number"].as_str()?.to_string(),
                a["id"].as_str()?.to_string(),
            ))
        })
        .collect()
}

/// Map the account roles every journey journal resolves by.
async fn seed_account_roles(c: &V2Client, book_id: Uuid, chart: &BTreeMap<String, String>) {
    for (role, num) in [
        ("AR_CONTROL", "1200"),
        ("AP_CONTROL", "2000"),
        ("CUSTOMER_ADVANCE", "2200"),
        ("VENDOR_ADVANCE", "1500"),
        ("REVENUE_DEFAULT", "4000"),
        ("EXPENSE_DEFAULT", "5000"),
        ("BANK_FEES", "5100"),
        ("SUSPENSE", "9990"),
    ] {
        let body = c
            .must(
                "commercial.account_role.map",
                &format!("role-{role}"),
                json!({
                    "book_id": book_id.to_string(),
                    "account_role": role,
                    "account_id": chart[num],
                    "currency": "USD",
                    "priority": 0
                }),
            )
            .await;
        assert_eq!(body["receipt"]["state"], "SUCCEEDED", "{body}");
    }
}

async fn upsert_series(c: &V2Client, kind: &str, code: &str, prefix: &str) {
    c.must(
        "commercial.document_series.upsert",
        &format!("series-{code}"),
        json!({
            "kind": kind,
            "code": code,
            "label": format!("{kind} standard"),
            "prefix": prefix,
            "fiscal_profile": "STRICT",
            "numbering_scope": "CONTINUOUS",
            "next_number_start": 1,
            "requires_approval": false,
            "is_active": true
        }),
    )
    .await;
}

async fn create_party(c: &V2Client, key: &str, name: &str, roles: &[&str]) -> String {
    let body = c
        .must(
            "commercial.party.create",
            key,
            json!({
                "display_name": name,
                "party_kind": "ORGANIZATION",
                "notes": "journey party",
                "roles": roles,
                "addresses": [],
                "channels": [],
                "tax_identities": []
            }),
        )
        .await;
    body["receipt"]["result"]["party_id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| bid(&body, "COMMERCIAL_PARTY"))
        .or_else(|| bid(&body, "PARTY"))
        .expect("party id")
}

async fn draft_doc(
    c: &V2Client,
    key: &str,
    kind: &str,
    party_id: &str,
    unit_price: &str,
) -> String {
    let body = c
        .must(
            "commercial.document.draft",
            key,
            json!({
                "kind": kind,
                "party_id": party_id,
                "book_id": c.book_id.to_string(),
                "currency": "USD",
                "memo": format!("journey {kind}"),
                "source_channel": "API",
                "lines": [{
                    "description": "services",
                    "quantity": "1",
                    "unit_price": unit_price
                }]
            }),
        )
        .await;
    body["receipt"]["result"]["header_id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| bid(&body, "COMMERCIAL_DOCUMENT"))
        .expect("header id")
}

/// get_header → (row_version, header json).
async fn get_header(c: &V2Client, header_id: &str) -> Value {
    let (status, body) = c
        .read(
            "commercial",
            "get_header",
            &[("header_id", header_id)],
            None,
        )
        .await;
    assert_eq!(status, OK, "{body}");
    body["data"].clone()
}

fn header_version(h: &Value) -> i64 {
    h["row_version"]
        .as_i64()
        .or_else(|| h["header"]["row_version"].as_i64())
        .or_else(|| h["version"].as_i64())
        .expect("header row_version")
}

async fn open_bank_account(c: &V2Client, key: &str, ledger_id: &str) -> String {
    let body = c
        .must(
            "banking.account.open",
            key,
            json!({
                "account_key": key,
                "display_name": "Operating",
                "currency": "USD",
                "external_ref_masked": "****1234",
                "connector": "MANUAL",
                "posting_role": "LEDGER",
                "ledger_account_id": ledger_id
            }),
        )
        .await;
    body["receipt"]["result"]["bank_account_id"]
        .as_str()
        .or_else(|| body["receipt"]["result"]["account_id"].as_str())
        .map(str::to_string)
        .or_else(|| bid(&body, "BANK_ACCOUNT"))
        .or_else(|| bid(&body, "bank_accounts"))
        .expect("bank account id")
}

/// Receivable/payable open-item read — asserts the exact 4dp fields.
async fn get_open_item(c: &V2Client, domain: &str, id: &str) -> Value {
    let (status, body) = c
        .read(domain, "get_open_item", &[("open_item_id", id)], None)
        .await;
    assert_eq!(status, OK, "{body}");
    body["data"]["item"].clone()
}

async fn get_settlement(c: &V2Client, domain: &str, id: &str) -> Value {
    let (status, body) = c
        .read(domain, "get_settlement", &[("settlement_id", id)], None)
        .await;
    assert_eq!(status, OK, "{body}");
    body["data"]["settlement"].clone()
}

/// CSV bank statement for the journey — exercised via the typed
/// `banking.import.*` command surface (stage → parse → commit).
// Inline `content` rides the wire as a byte array bounded by
// MAX_INLINE_CONTENT_BYTES (8 KiB) — these tiny statements keep the
// single-letter columns; the multi-KB statement journey goes through the
// media + evidence-anchored path instead (hc10g_*).
fn t07_csv() -> String {
    "d,a\n\
     2026-06-21,120\n\
     2026-06-22,200\n\
     2026-06-23,-20\n\
     2026-06-24,-10\n"
        .to_string()
}

fn t08_csv() -> String {
    "d,a\n\
     2026-06-26,-240\n"
        .to_string()
}

fn csv_mapping() -> Value {
    json!({
        "encoding": "utf-8",
        "delimiter": ",",
        "has_header": true,
        "date_format": "%Y-%m-%d",
        "decimal_separator": ".",
        "columns": {
            "booking_date": "d",
            "amount": "a"
        },
        "amount_mode": "SIGNED",
        "sign_rule": {"negative_is_debit": true},
        "currency_default": "USD",
        "timezone": "UTC"
    })
}

/// stage → parse → commit; returns the import id.
async fn import_statement(c: &V2Client, bank_account_id: &str, csv: &str, stem: &str) -> String {
    let content: Vec<u8> = csv.as_bytes().to_vec();
    let body = c
        .must(
            "banking.import.stage",
            &format!("{stem}-stage"),
            json!({
                "bank_account_id": bank_account_id,
                "source_kind": "CSV",
                "source_name": format!("{stem}.csv"),
                "content": content,
                "parser_name": "csv",
                "parser_version": 1,
                "mapping": csv_mapping()
            }),
        )
        .await;
    let import_id = body["receipt"]["result"]["import_id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| bid(&body, "BANK_IMPORT"))
        .expect("import id");

    c.must(
        "banking.import.parse",
        &format!("{stem}-parse"),
        json!({ "import_id": import_id }),
    )
    .await;
    c.must(
        "banking.import.commit",
        &format!("{stem}-commit"),
        json!({ "import_id": import_id }),
    )
    .await;

    let (status, body) = c
        .read("banking", "get_import", &[("import_id", &import_id)], None)
        .await;
    assert_eq!(status, OK, "{body}");
    import_id
}

fn std_policy() -> Value {
    json!({
        "policy_id": "bank.recon",
        "policy_version": "v1",
        "amount_tolerance": "0.0000",
        "date_window_days": 30,
        "window_size": 64,
        "max_group_size": 8,
        "max_candidates_per_anchor": 16,
        "max_subset_evaluations": 10000,
        "enabled_rules": ["one_to_one", "partial_one_to_one", "one_to_many", "many_to_one"]
    })
}

/// Fetch all session lines — (bank_line_id, amount, direction, resolution, match_id).
async fn session_lines(c: &V2Client, session_id: &str) -> Vec<Value> {
    let (status, body) = c
        .read(
            "reconciliation",
            "fetch_session_lines",
            &[("session_id", session_id)],
            None,
        )
        .await;
    assert_eq!(status, OK, "{body}");
    body["data"]["items"]
        .as_array()
        .unwrap_or_else(|| panic!("session lines items: {body}"))
        .clone()
}

/// Proposed matches of a session, listed through the public
/// `reconciliation.session_matches` read (HC10-G) — `match_id`s arrive
/// verbatim off the wire, no client-side digest of (session, candidate).
/// Returns `(match_id, left bank_line_ids, right payment_record ids)`.
/// `linked_payment_id` only lands on the row at COMMIT; at PROPOSED the
/// payment linkage lives in the bound `allocations`.
async fn proposed_matches(
    c: &V2Client,
    session_id: &str,
) -> Vec<(String, Vec<String>, Vec<String>)> {
    // Page the session's open matches — a small page size on purpose so
    // the keyset `cursor` path is exercised on multi-proposal sessions.
    let mut rows = Vec::new();
    let mut cursor = String::new();
    loop {
        let mut query = vec![
            ("session_id", session_id.to_string()),
            ("limit", "2".to_string()),
        ];
        if !cursor.is_empty() {
            query.push(("cursor", cursor.clone()));
        }
        let qrefs: Vec<(&str, &str)> = query.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let (status, body) = c
            .read("reconciliation", "session_matches", &qrefs, None)
            .await;
        assert_eq!(status, OK, "{body}");
        rows.extend(
            body["data"]["items"]
                .as_array()
                .cloned()
                .unwrap_or_default(),
        );
        match body["data"]["next_cursor"].as_str() {
            Some(next) => cursor = next.to_string(),
            None => break,
        }
    }
    let mut out = Vec::new();
    for m in rows {
        let match_id = m["match_id"].as_str().expect("match_id").to_string();
        // Line-level membership still comes from `match_left_lines`; the
        // session_matches row itself is what surfaced the match_id.
        let (status, ll) = c
            .read(
                "reconciliation",
                "match_left_lines",
                &[("match_id", match_id.as_str())],
                None,
            )
            .await;
        assert_eq!(status, OK, "{ll}");
        let left: Vec<String> = ll["data"]["items"]
            .as_array()
            .map(|v| {
                v.iter()
                    .filter_map(|x| {
                        x.as_str()
                            .map(str::to_string)
                            .or_else(|| x["v"].as_str().map(str::to_string))
                            .or_else(|| x["bank_line_id"].as_str().map(str::to_string))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let allocations = m["allocations"]["allocations"]
            .as_array()
            .or_else(|| m["allocations"].as_array())
            .cloned()
            .unwrap_or_default();
        let right: Vec<String> = allocations
            .iter()
            .filter(|a| {
                a["side"].as_str() == Some("right")
                    && a["kind"]
                        .as_str()
                        .map(|k| k.contains("payment_record"))
                        .unwrap_or(false)
            })
            .filter_map(|a| a["id"].as_str().map(str::to_string))
            .collect();
        out.push((match_id, left, right));
    }
    out
}

/// Confirm + commit one proposed match; asserts the match lifecycle and
/// returns the committed match body.
async fn confirm_and_commit(c: &V2Client, match_id: &str, stem: &str) -> Value {
    let body = c
        .must(
            "recon.match.confirm",
            &format!("{stem}-confirm"),
            json!({ "match_id": match_id }),
        )
        .await;
    assert_eq!(body["receipt"]["state"], "SUCCEEDED", "{body}");
    let body = c
        .must(
            "recon.match.commit",
            &format!("{stem}-commit"),
            json!({ "match_id": match_id }),
        )
        .await;
    assert_eq!(body["receipt"]["state"], "SUCCEEDED", "{body}");
    let (status, body) = c
        .read(
            "reconciliation",
            "fetch_match",
            &[("match_id", match_id)],
            None,
        )
        .await;
    assert_eq!(status, OK, "{body}");
    if body["data"].is_object() {
        body["data"].clone()
    } else {
        body.clone()
    }
}

/// Tie-out read — asserts zero `difference` on every covered side and
/// returns the row set.
async fn control_tie_out(c: &V2Client, book_id: Uuid, as_of: &str, tag: &str) -> Value {
    let (status, body) = c
        .read(
            "reporting",
            "control_tie_out",
            &[],
            Some(json!({
                "as_of": as_of,
                "book_id": book_id.to_string(),
                "currency": "USD",
                "limit": 100
            })),
        )
        .await;
    assert_eq!(status, OK, "{tag} tie-out: {body}");
    let rows = body["data"]["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("{tag} tie-out rows: {body}"));
    for row in rows {
        assert_eq!(
            row["difference"].as_str().unwrap_or("?"),
            "0.0000",
            "{tag} tie-out difference on {}: {row}",
            row["account_id"]
        );
    }
    body["data"].clone()
}

// ---------------------------------------------------------------------------
// HC-T07 — complete money-in public journey
// ---------------------------------------------------------------------------

#[tokio::test]
async fn hc_t07_money_in_public_journey() {
    let Some(fx) = fixture("hct07").await else {
        return;
    };
    let c = &fx.owner;

    // -- setup -------------------------------------------------------------
    upsert_series(c, "INVOICE", "INV-STD", "INV-").await;
    let chart = chart(c).await;
    seed_account_roles(c, fx.book_id, &chart).await;
    let customer = create_party(c, "t07-party", "Acme Retail", &["CUSTOMER"]).await;
    let bank_account_id = open_bank_account(c, "t07-bank", &chart["1000"]).await;

    // -- 1. create + issue invoice (frozen snapshot) ------------------------
    let header_id = draft_doc(c, "t07-draft", "INVOICE", &customer, "300.0000").await;
    let version = header_version(&get_header(c, &header_id).await);
    let issue = c
        .must(
            "commercial.document.issue",
            "t07-issue",
            json!({
                "header_id": header_id,
                "expected_version": version,
                "book_id": fx.book_id.to_string(),
                "accounting_date": "2026-06-20"
            }),
        )
        .await;
    assert_eq!(issue["receipt"]["state"], "SUCCEEDED");

    // Frozen snapshot — the issued header carries the digest + object key +
    // evidence id; the evidence object stores the same checksum.
    let header = get_header(c, &header_id).await;
    let digest = header["snapshot_digest"]
        .as_str()
        .or_else(|| header["header"]["snapshot_digest"].as_str())
        .expect("snapshot_digest on issued header");
    assert_eq!(digest.len(), 64, "sha-256 hex digest");
    let evidence_id = header["evidence_id"]
        .as_str()
        .or_else(|| header["header"]["evidence_id"].as_str())
        .expect("evidence_id on issued header")
        .to_string();
    let (status, body) = c
        .read(
            "evidence",
            "get_object",
            &[("evidence_id", &evidence_id)],
            None,
        )
        .await;
    assert_eq!(status, OK, "{body}");
    assert_eq!(
        body["data"]["checksum_sha256"]
            .as_str()
            .or_else(|| body["data"]["object"]["checksum_sha256"].as_str())
            .unwrap_or(""),
        digest,
        "evidence checksum == frozen snapshot digest: {body}"
    );

    // -- 2. materialize AR open item ---------------------------------------
    let body = c
        .must(
            "receivables.open_item.materialize",
            "t07-materialize",
            json!({ "header_id": header_id }),
        )
        .await;
    let open_item_id = result_id(&body, "open_item_id", "AR_OPEN_ITEM");
    let item = get_open_item(c, "receivables", &open_item_id).await;
    assert_eq!(item["open_amount"], "300.0000", "{item}");
    assert_eq!(item["lifecycle"], "OPEN", "{item}");

    // -- 3. partial receipt + allocate --------------------------------------
    let rcpt_a = c
        .must(
            "payments.receipt.record",
            "t07-rcpt-a",
            json!({
                "source_ref": "wire-acme-a",
                "amount": "120.0000",
                "currency": "USD",
                "party_id": customer,
                "book_id": fx.book_id.to_string(),
                "funding_account_id": chart["1000"],
                "accounting_date": "2026-06-21",
                "channel": "MANUAL",
                "targets": []
            }),
        )
        .await;
    let payment_a = result_id(&rcpt_a, "payment_id", "PAYMENT");
    let settlement_a = result_id(&rcpt_a, "settlement_id", "AR_SETTLEMENT");
    let settle = get_settlement(c, "receivables", &settlement_a).await;
    assert_eq!(
        settle["residual"].as_str().unwrap_or(""),
        "120.0000",
        "{settle}"
    );

    // Unapplied cash parks on the customer-advance account at record;
    // `payments.unapplied.apply` allocates it AND posts the advance →
    // control reclassification journal in the same command.
    let alloc_a = c
        .must(
            "payments.unapplied.apply",
            "t07-apply-a",
            json!({
                "payment_id": payment_a,
                "book_id": fx.book_id.to_string(),
                "accounting_date": "2026-06-21",
                "targets": [{"open_item_id": open_item_id, "amount": "120.0000"}]
            }),
        )
        .await;
    let allocation_a = alloc_a["receipt"]["result"]["allocations"][0]["allocation_id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| bid(&alloc_a, "AR_ALLOCATION"))
        .expect("allocation id: {alloc_a}");
    let item = get_open_item(c, "receivables", &open_item_id).await;
    assert_eq!(item["open_amount"], "180.0000", "{item}");
    assert_eq!(item["allocated_total"], "120.0000", "{item}");

    // -- 4. over-receipt → excess unapplied cash ----------------------------
    let rcpt_b = c
        .must(
            "payments.receipt.record",
            "t07-rcpt-b",
            json!({
                "source_ref": "wire-acme-b",
                "amount": "200.0000",
                "currency": "USD",
                "party_id": customer,
                "book_id": fx.book_id.to_string(),
                "funding_account_id": chart["1000"],
                "accounting_date": "2026-06-22",
                "channel": "MANUAL",
                "targets": []
            }),
        )
        .await;
    let payment_b = result_id(&rcpt_b, "payment_id", "PAYMENT");
    let settlement_b = result_id(&rcpt_b, "settlement_id", "AR_SETTLEMENT");

    let alloc_b = c
        .must(
            "payments.unapplied.apply",
            "t07-apply-b",
            json!({
                "payment_id": payment_b,
                "book_id": fx.book_id.to_string(),
                "accounting_date": "2026-06-22",
                "targets": [{"open_item_id": open_item_id, "amount": "180.0000"}]
            }),
        )
        .await;
    let allocation_b = alloc_b["receipt"]["result"]["allocations"][0]["allocation_id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| bid(&alloc_b, "AR_ALLOCATION"))
        .expect("allocation id: {alloc_b}");
    let item = get_open_item(c, "receivables", &open_item_id).await;
    assert_eq!(item["open_amount"], "0.0000", "{item}");
    assert_eq!(item["allocated_total"], "300.0000", "{item}");
    assert_eq!(item["lifecycle"], "SETTLED", "{item}");

    // Excess unapplied cash sits on receipt B's settlement — refund it out
    // through the public refund command (a separate money event).
    let settle = get_settlement(c, "receivables", &settlement_b).await;
    assert_eq!(
        settle["residual"].as_str().unwrap_or(""),
        "20.0000",
        "{settle}"
    );
    let refund = c
        .must(
            "payments.refund.record",
            "t07-refund",
            json!({
                "original_payment_id": payment_b,
                "book_id": fx.book_id.to_string(),
                "source_ref": "refund-acme-20",
                "amount": "20.0000",
                "accounting_date": "2026-06-23",
                "reason": "overpayment returned"
            }),
        )
        .await;
    assert_eq!(refund["receipt"]["state"], "SUCCEEDED");
    let refund_payment = refund["receipt"]["result"]["payment_id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| bid(&refund, "PAYMENT"));
    let settle = get_settlement(c, "receivables", &settlement_b).await;
    assert_eq!(
        settle["residual"].as_str().unwrap_or(""),
        "0.0000",
        "{settle}"
    );

    // -- 5. import a bank statement -----------------------------------------
    let import_id = import_statement(c, &bank_account_id, &t07_csv(), "t07-import").await;
    let (status, body) = c
        .read("banking", "get_import", &[("import_id", &import_id)], None)
        .await;
    assert_eq!(status, OK, "{body}");

    // -- 6. reconcile: open session, generate, confirm/commit ---------------
    // Statement asserts opening 1000 → closing 1290 (+120+200-20-10).
    let body = c
        .must(
            "recon.session.open",
            "t07-recon-open",
            json!({
                "bank_account_id": bank_account_id,
                "window_start": "2026-06-20",
                "window_end": "2026-06-30",
                "opening_balance": "1000.0000",
                "closing_balance": "1290.0000",
                "statement_reference": "STMT-2026-06"
            }),
        )
        .await;
    let session_id = result_id(&body, "session_id", "RECON_SESSION");

    c.must(
        "recon.candidates.generate",
        "t07-recon-gen",
        json!({ "session_id": session_id, "policy": std_policy() }),
    )
    .await;

    // Every line must resolve: credit lines link to the posted payments,
    // the debit fee line takes an explicit adjustment, and any line the
    // engine cannot propose is explicitly dismissed. Committing one
    // proposal supersedes overlapping proposals for the same lines, so
    // the first proposal covering a line wins.
    let lines = session_lines(c, &session_id).await;
    assert_eq!(lines.len(), 4, "four committed bank lines: {lines:?}");
    let mut resolved: std::collections::HashSet<String> = Default::default();
    let mut used_payments: std::collections::HashSet<String> = Default::default();
    let mut linked_ids: Vec<String> = Vec::new();
    for (match_id, left, right) in proposed_matches(c, &session_id).await {
        // Committing one proposal supersedes overlapping proposals for the
        // same lines; a payment already linked by a committed match can
        // never be linked a second time — skip competing proposals.
        if left.iter().any(|l| resolved.contains(l)) {
            continue;
        }
        if right.iter().any(|p| used_payments.contains(p)) {
            continue;
        }
        let m = confirm_and_commit(c, &match_id, &format!("t07-m-{}", &match_id[..8])).await;
        let linked = m["linked_payment_id"]
            .as_str()
            .or_else(|| m["match"]["linked_payment_id"].as_str())
            .unwrap_or("")
            .to_string();
        linked_ids.push(linked);
        resolved.extend(left);
        used_payments.extend(right);
    }
    for line in &lines {
        let direction = line["direction"].as_str().unwrap_or("");
        let bank_line_id = line["bank_line_id"].as_str().expect("bank_line_id");
        if resolved.contains(bank_line_id) {
            continue;
        }
        if direction == "DEBIT"
            && (line["amount"].as_str() == Some("10.0000") || line["amount"].as_f64() == Some(10.0))
        {
            // The bank fee never matches a payment — it posts an explicit
            // fee adjustment against the expense account.
            c.must(
                "recon.adjustment.record",
                &format!("t07-adj-{bank_line_id}"),
                json!({
                    "session_id": session_id,
                    "bank_line_id": bank_line_id,
                    "classification": "FEE",
                    "counterpart_account_id": chart["5100"],
                    "reason": "bank service charge"
                }),
            )
            .await;
        } else {
            // Explicit dismissal — an ignored line carries the why.
            c.must(
                "recon.line.ignore",
                &format!("t07-ignore-{bank_line_id}"),
                json!({
                    "session_id": session_id,
                    "bank_line_id": bank_line_id,
                    "reason": "refund already recorded in settlements"
                }),
            )
            .await;
        }
    }
    drop(lines);
    assert!(
        linked_ids.contains(&payment_a),
        "receipt A linked to its bank line: {linked_ids:?}"
    );
    assert!(
        linked_ids.contains(&payment_b),
        "receipt B linked to its bank line: {linked_ids:?}"
    );
    if let Some(refund_id) = &refund_payment {
        // If the engine proposed the refund line, it linked the REFUND
        // record — the same money fact, never a second posting.
        if linked_ids.len() > 2 {
            assert!(linked_ids.contains(refund_id), "{linked_ids:?}");
        }
    }

    let body = c
        .must(
            "recon.session.close",
            "t07-recon-close",
            json!({ "session_id": session_id }),
        )
        .await;
    assert_eq!(body["receipt"]["state"], "SUCCEEDED", "{body}");

    // -- 7. aging / statement / GL tie-out reads -----------------------------
    let (status, aging) = c
        .read(
            "reporting",
            "ar_aging",
            &[],
            Some(json!({
                "as_of": "2026-06-30",
                "party_id": customer,
                "book_id": fx.book_id.to_string(),
                "currency": "USD",
                "limit": 100
            })),
        )
        .await;
    assert_eq!(status, OK, "{aging}");
    // The item settled — no positive residual bucket for this customer.
    if let Some(rows) = aging["data"]["rows"].as_array() {
        for row in rows {
            let open = row["total"].as_str().unwrap_or("0.0000");
            assert_eq!(open, "0.0000", "settled customer shows no residual: {row}");
        }
    }

    let (status, stmt) = c
        .read(
            "reporting",
            "customer_statement",
            &[],
            Some(json!({
                "party_id": customer,
                "from": "2026-06-01",
                "to": "2026-06-30",
                "book_id": fx.book_id.to_string(),
                "currency": "USD",
                "limit": 100
            })),
        )
        .await;
    assert_eq!(status, OK, "{stmt}");
    let line_count: usize = stmt["data"]["statements"]
        .as_array()
        .map(|ss| {
            ss.iter()
                .map(|s| s["lines"].as_array().map(|l| l.len()).unwrap_or_default())
                .sum()
        })
        .unwrap_or_default();
    assert!(
        line_count >= 4,
        "statement carries invoice + receipts + refund: {stmt}"
    );

    let tie = control_tie_out(c, fx.book_id, "2026-06-30", "t07").await;
    assert!(tie["rows"].is_array(), "{tie}");

    let (status, snap) = c
        .read(
            "reporting",
            "money_snapshot",
            &[],
            Some(json!({
                "as_of": "2026-06-30",
                "book_id": fx.book_id.to_string(),
                "currency": "USD"
            })),
        )
        .await;
    assert_eq!(status, OK, "{snap}");

    // -- 8. reverse / correct ------------------------------------------------
    // Reverse the second allocation — the item reopens at exact money.
    c.must(
        "payments.allocation.reverse",
        "t07-reverse-b",
        json!({
            "allocation_id": allocation_b,
            "book_id": fx.book_id.to_string(),
            "accounting_date": "2026-06-28"
        }),
    )
    .await;
    let item = get_open_item(c, "receivables", &open_item_id).await;
    assert_eq!(item["open_amount"], "180.0000", "{item}");
    assert_eq!(item["allocated_total"], "120.0000", "{item}");

    // Re-apply the freed residual — same money returns through new facts.
    c.must(
        "payments.unapplied.apply",
        "t07-apply-b2",
        json!({
            "payment_id": payment_b,
            "book_id": fx.book_id.to_string(),
            "accounting_date": "2026-06-28",
            "targets": [{"open_item_id": open_item_id, "amount": "180.0000"}]
        }),
    )
    .await;
    let item = get_open_item(c, "receivables", &open_item_id).await;
    assert_eq!(item["open_amount"], "0.0000", "{item}");
    assert_eq!(item["lifecycle"], "SETTLED", "{item}");

    // Correct receipt A end-to-end: the correction reverses the original
    // and re-records under a new source ref in one command.
    let correct = c
        .must(
            "corrections.payment.correct",
            "t07-correct-a",
            json!({
                "original_payment_id": payment_a,
                "book_id": fx.book_id.to_string(),
                "accounting_date": "2026-06-29",
                "reason": "mis-dated source ref",
                "corrected_source_ref": "wire-acme-a-v2",
                "corrected_amount": "120.0000",
                "corrected_party_id": customer,
                "corrected_funding_account_id": chart["1000"],
                "corrected_channel": "MANUAL",
                "corrected_targets": [{"open_item_id": open_item_id, "amount": "120.0000"}]
            }),
        )
        .await;
    assert_eq!(correct["receipt"]["state"], "SUCCEEDED", "{correct}");
    let item = get_open_item(c, "receivables", &open_item_id).await;
    assert_eq!(item["open_amount"], "0.0000", "{item}");
    assert_eq!(item["allocated_total"], "300.0000", "{item}");
    assert_eq!(item["lifecycle"], "SETTLED", "{item}");

    let tie = control_tie_out(c, fx.book_id, "2026-06-30", "t07-post-correct").await;
    assert!(tie["rows"].is_array(), "{tie}");

    // -- 9. stable receipts + idempotent retry -------------------------------
    // Replaying the same key + payload returns the recorded receipt —
    // no second economic effect.
    let (status, replay) = c
        .cmd(
            "payments.receipt.record",
            "t07-rcpt-b",
            json!({
                "source_ref": "wire-acme-b",
                "amount": "200.0000",
                "currency": "USD",
                "party_id": customer,
                "book_id": fx.book_id.to_string(),
                "funding_account_id": chart["1000"],
                "accounting_date": "2026-06-22",
                "channel": "MANUAL",
                "targets": []
            }),
        )
        .await;
    assert_eq!(status, OK, "{replay}");
    assert_eq!(replay["replayed"], true, "{replay}");
    assert_eq!(
        replay["receipt"]["command_id"], rcpt_b["receipt"]["command_id"],
        "retry returns the recorded receipt verbatim"
    );

    // Recovery surface agrees — same receipt by (op, key) and by id.
    let (status, body) = c.outcome("payments.receipt.record", "t07-rcpt-b").await;
    assert_eq!(status, OK, "{body}");
    assert_eq!(
        body["receipt"]["command_id"],
        rcpt_b["receipt"]["command_id"]
    );
    let cid = rcpt_b["receipt"]["command_id"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, body) = c.outcome_by_id(&cid).await;
    assert_eq!(status, OK, "{body}");
    assert_eq!(body["receipt"]["idempotency_key"], "t07-rcpt-b");

    // Same key + different payload → IDEMPOTENCY_CONFLICT (never a
    // silent re-post).
    let (status, body) = c
        .cmd(
            "payments.receipt.record",
            "t07-rcpt-b",
            json!({
                "source_ref": "wire-acme-b",
                "amount": "999.0000",
                "currency": "USD",
                "party_id": customer,
                "book_id": fx.book_id.to_string(),
                "funding_account_id": chart["1000"],
                "accounting_date": "2026-06-22",
                "channel": "MANUAL",
                "targets": []
            }),
        )
        .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "IDEMPOTENCY_CONFLICT", "{body}");

    // The corrected-away payment A keeps its stable receipt — recovery by
    // outcome id still resolves the original record.
    let cid = rcpt_a["receipt"]["command_id"]
        .as_str()
        .unwrap()
        .to_string();
    let (status, body) = c.outcome_by_id(&cid).await;
    assert_eq!(status, OK, "{body}");
    assert_eq!(body["receipt"]["state"], "SUCCEEDED");

    // Allocation A's receipt is stable after correction — the original
    // allocation row remains queryable by id (facts are append-only).
    let (status, body) = c
        .read(
            "receivables",
            "get_allocation",
            &[("allocation_id", &allocation_a)],
            None,
        )
        .await;
    assert_eq!(status, OK, "{body}");
}

// ---------------------------------------------------------------------------
// HC-T08 — complete money-out public journey
// ---------------------------------------------------------------------------

#[tokio::test]
async fn hc_t08_money_out_public_journey() {
    let Some(fx) = fixture("hct08").await else {
        return;
    };
    let c = &fx.owner;
    let approver = &fx.approver;

    // -- setup ---------------------------------------------------------------
    upsert_series(c, "BILL", "BILL-STD", "BILL-").await;
    let chart = chart(c).await;
    seed_account_roles(c, fx.book_id, &chart).await;
    let vendor = create_party(c, "t08-vendor", "Vend LLC", &["VENDOR"]).await;
    let bank_account_id = open_bank_account(c, "t08-bank", &chart["1000"]).await;

    let body = c
        .must(
            "commercial.beneficiary.register",
            "t08-beneficiary",
            json!({
                "party_id": vendor,
                "label": "Primary USD account",
                "currency": "USD",
                "account_display": "****9876",
                "secret_ref": bank_details::reference("primary")
            }),
        )
        .await;
    let beneficiary_id = result_id(&body, "beneficiary_id", "BENEFICIARY");

    // -- 1. bill intake: draft → register → submit (preview+approval) --------
    // Two bills: one drives the sandbox/alloc-race path, one stays open for
    // the disabled-live-provider proof + AP aging.
    let header_a = draft_doc(c, "t08-draft-a", "BILL", &vendor, "240.0000").await;
    let header_b = draft_doc(c, "t08-draft-b", "BILL", &vendor, "60.0000").await;
    let header_c = draft_doc(c, "t08-draft-c", "BILL", &vendor, "80.0000").await;

    let body = c
        .must(
            "payables.bill.register",
            "t08-register-a",
            json!({
                "header_id": header_a,
                "vendor_reference": "VND-1001",
                "vendor_invoice_date": "2026-06-18",
                "allow_ref_collision": false
            }),
        )
        .await;
    let bill_a = result_id(&body, "bill_id", "AP_BILL");
    let body = c
        .must(
            "payables.bill.register",
            "t08-register-b",
            json!({
                "header_id": header_b,
                "vendor_reference": "VND-1002",
                "vendor_invoice_date": "2026-06-18",
                "allow_ref_collision": false
            }),
        )
        .await;
    let bill_b = result_id(&body, "bill_id", "AP_BILL");
    let body = c
        .must(
            "payables.bill.register",
            "t08-register-c",
            json!({
                "header_id": header_c,
                "vendor_reference": "VND-1003",
                "vendor_invoice_date": "2026-06-19",
                "allow_ref_collision": false
            }),
        )
        .await;
    let bill_c = result_id(&body, "bill_id", "AP_BILL");

    // Submit binds the would-be post preview into an approval request.
    let body = c
        .must(
            "payables.bill.submit",
            "t08-submit-a",
            json!({
                "bill_id": bill_a,
                "accounting_date": "2026-06-19"
            }),
        )
        .await;
    let approval_a = result_id(&body, "approval_id", "APPROVAL");
    let (status, appr) = c
        .read(
            "workflow",
            "get_approval",
            &[("approval_id", &approval_a)],
            None,
        )
        .await;
    assert_eq!(status, OK, "{appr}");
    assert_eq!(
        appr["data"]["state"].as_str().unwrap_or(""),
        "REQUESTED",
        "{appr}"
    );

    // -- 2. preview/approve with SoD ------------------------------------------
    // The requester cannot self-approve — the SoD gate fails closed.
    let (status, body) = c
        .cmd(
            "payables.bill.decide",
            "t08-decide-a-self",
            json!({
                "bill_id": bill_a,
                "decision": "APPROVE"
            }),
        )
        .await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");

    let body = approver
        .must(
            "payables.bill.decide",
            "t08-decide-a",
            json!({
                "bill_id": bill_a,
                "decision": "APPROVE"
            }),
        )
        .await;
    assert_eq!(body["receipt"]["state"], "SUCCEEDED", "{body}");

    // The post only lands on the exact draft version the approver saw.
    let version = header_version(&get_header(c, &header_a).await);
    let body = c
        .must(
            "payables.bill.post",
            "t08-post-a",
            json!({
                "bill_id": bill_a,
                "header_id": header_a,
                "book_id": fx.book_id.to_string(),
                "accounting_date": "2026-06-19",
                "expected_version": version
            }),
        )
        .await;
    assert_eq!(body["receipt"]["state"], "SUCCEEDED", "{body}");

    let body = c
        .must(
            "payables.open_item.materialize",
            "t08-materialize-a",
            json!({ "header_id": header_a }),
        )
        .await;
    let ap_item_a = result_id(&body, "open_item_id", "AP_OPEN_ITEM");
    let item = get_open_item(c, "payables", &ap_item_a).await;
    assert_eq!(item["open_amount"], "240.0000", "{item}");

    // Bills B (60 — concurrent-allocation race target) and C (80 — the
    // disabled-LIVE-provider proof, stays payable) take the same
    // submit → approve → post → materialize path as A.
    let ap_item_b = drive_bill(c, approver, &bill_b, &header_b, "t08-b", "2026-06-19").await;
    let ap_item_c = drive_bill(c, approver, &bill_c, &header_c, "t08-c", "2026-06-19").await;
    assert_eq!(
        get_open_item(c, "payables", &ap_item_b).await["open_amount"],
        "60.0000"
    );
    assert_eq!(
        get_open_item(c, "payables", &ap_item_c).await["open_amount"],
        "80.0000"
    );

    // -- 3. disabled live provider NEVER reports money sent ------------------
    // Prepare a LIVE-connector intent against bill C, approve it, release it:
    // with no live provider configured the release parks RELEASE_DISABLED —
    // a WorkItem, never a payment row or a provider call.
    let live = prepare_intent(
        c,
        approver,
        "t08-live",
        &vendor,
        &beneficiary_id,
        &chart["1000"],
        &ap_item_c,
        "80.0000",
        "LIVE",
    )
    .await;
    let (status, body) = c
        .cmd(
            "payments.release",
            "t08-live-release",
            json!({
                "intent_id": live.intent_id,
                "book_id": fx.book_id.to_string(),
                "accounting_date": "2026-06-25"
            }),
        )
        .await;
    assert_eq!(status, OK, "release parks cleanly: {body}");
    let result = &body["receipt"]["result"];
    let lifecycle = result["lifecycle"].as_str().unwrap_or("");
    assert_eq!(
        lifecycle, "RELEASE_DISABLED",
        "live release parks, never sends: {body}"
    );
    assert!(
        result["payment_id"].is_null() || result["payment_id"].as_str() == Some(""),
        "disabled provider mints no payment: {body}"
    );

    let (status, intent) = c
        .read(
            "settlements",
            "get_intent",
            &[("intent_id", &live.intent_id)],
            None,
        )
        .await;
    assert_eq!(status, OK, "{intent}");
    let state = intent["data"]["intent"]["lifecycle"]
        .as_str()
        .or_else(|| intent["data"]["lifecycle"].as_str())
        .unwrap_or("");
    assert_eq!(state, "RELEASE_DISABLED", "{intent}");

    // The provider layer saw no dispatch attempts for this intent.
    let (status, attempts) = c
        .read(
            "integrations",
            "list_attempts",
            &[("intent_id", &live.intent_id)],
            None,
        )
        .await;
    assert_eq!(status, OK, "{attempts}");
    let attempt_rows = attempts["data"]["items"]
        .as_array()
        .or_else(|| attempts["data"]["rows"].as_array())
        .cloned()
        .unwrap_or_default();
    assert!(
        attempt_rows.is_empty(),
        "disabled live provider made no attempt: {attempts}"
    );

    // -- 4. stale beneficiary approval → re-prepare → sandbox release --------
    // Prepare a SANDBOX intent against bill A, approve it, then move the
    // beneficiary underneath it: the bound approval is stale and the release
    // must fail closed.
    let stale = prepare_intent(
        c,
        approver,
        "t08-stale",
        &vendor,
        &beneficiary_id,
        &chart["1000"],
        &ap_item_a,
        "240.0000",
        "SANDBOX",
    )
    .await;
    let body = c
        .must(
            "commercial.beneficiary.revise",
            "t08-beneficiary-revise",
            json!({
                "beneficiary_id": beneficiary_id,
                "expected_revision": stale.bound_revision,
                "account_display": "****5555",
                "secret_ref": bank_details::reference("moved"),
                "reason": "vendor re-banked"
            }),
        )
        .await;
    let invalidated = body["receipt"]["result"]["approvals_invalidated"]
        .as_i64()
        .unwrap_or_default();
    assert!(
        invalidated >= 1,
        "approval invalidated by beneficiary move: {body}"
    );
    assert!(
        !body["receipt"]["result"]["reapproval_work_items"]
            .as_array()
            .map(|v| v.is_empty())
            .unwrap_or(true),
        "reapproval work item raised: {body}"
    );

    // The release must now fail closed — the bound revision drifted.
    let (status, body) = c
        .cmd(
            "payments.release",
            "t08-stale-release",
            json!({
                "intent_id": stale.intent_id,
                "book_id": fx.book_id.to_string(),
                "accounting_date": "2026-06-26"
            }),
        )
        .await;
    assert_ne!(status, OK, "stale-bound release must fail: {body}");
    let err_text = body.to_string();
    assert!(
        err_text.contains("stale") || err_text.contains("STALE"),
        "stale approval surfaces: {body}"
    );

    // A fresh prepare binds revision 2 — approval → release → the sandbox
    // records the payment internally (record ≠ provider release).
    let fresh = prepare_intent(
        c,
        approver,
        "t08-fresh",
        &vendor,
        &beneficiary_id,
        &chart["1000"],
        &ap_item_a,
        "240.0000",
        "SANDBOX",
    )
    .await;
    assert_ne!(fresh.intent_id, stale.intent_id);
    let body = c
        .must(
            "payments.release",
            "t08-fresh-release",
            json!({
                "intent_id": fresh.intent_id,
                "book_id": fx.book_id.to_string(),
                "accounting_date": "2026-06-26"
            }),
        )
        .await;
    let result = &body["receipt"]["result"];
    assert_eq!(
        result["lifecycle"].as_str().unwrap_or(""),
        "RELEASED_SANDBOX",
        "{body}"
    );
    let sandbox_payment = result["payment_id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| bid(&body, "PAYMENT"))
        .expect("sandbox release records a payment");

    let (status, pay) = c
        .read(
            "settlements",
            "get_payment",
            &[("payment_id", &sandbox_payment)],
            None,
        )
        .await;
    assert_eq!(status, OK, "{pay}");
    let item = get_open_item(c, "payables", &ap_item_a).await;
    assert_eq!(item["open_amount"], "0.0000", "{item}");
    assert_eq!(item["allocated_total"], "240.0000", "{item}");
    assert_eq!(item["lifecycle"], "SETTLED", "{item}");

    // -- 5. duplicate external transfer dedupe --------------------------------
    // The provider-source claim dedupes a replayed external transfer: fresh
    // idempotency key, same (provider, source_event_id) + same material →
    // verbatim replay of the original outcome, not a second posting.
    let p1 = c
        .must(
            "payments.payment.record",
            "t08-pay-p1",
            json!({
                "source_ref": "ach-in-9001",
                "amount": "40.0000",
                "currency": "USD",
                "party_id": vendor,
                "book_id": fx.book_id.to_string(),
                "funding_account_id": chart["1000"],
                "accounting_date": "2026-06-24",
                "channel": "MANUAL",
                "beneficiary_id": beneficiary_id,
                "provider_source": {
                    "provider": "ach-net",
                    "source_event_id": "evt-9001"
                },
                "targets": []
            }),
        )
        .await;
    let payment_p1 = result_id(&p1, "payment_id", "PAYMENT");
    let settlement_p1 = result_id(&p1, "settlement_id", "AP_SETTLEMENT");
    // The recorded-but-unallocated payment parks its full amount as
    // settlement residual — vendor advance cash awaiting allocation.
    let settle = get_settlement(c, "payables", &settlement_p1).await;
    assert_eq!(
        settle["residual"].as_str().unwrap_or(""),
        "40.0000",
        "{settle}"
    );

    let (status, dup) = c
        .cmd(
            "payments.payment.record",
            "t08-pay-p1-dup",
            json!({
                "source_ref": "ach-in-9001",
                "amount": "40.0000",
                "currency": "USD",
                "party_id": vendor,
                "book_id": fx.book_id.to_string(),
                "funding_account_id": chart["1000"],
                "accounting_date": "2026-06-24",
                "channel": "MANUAL",
                "beneficiary_id": beneficiary_id,
                "provider_source": {
                    "provider": "ach-net",
                    "source_event_id": "evt-9001"
                },
                "targets": []
            }),
        )
        .await;
    assert_eq!(status, OK, "{dup}");
    let dup_result = &dup["receipt"]["result"];
    assert!(
        dup_result["deduplicated"].as_bool().unwrap_or(false),
        "external transfer dedupes: {dup}"
    );
    assert_eq!(
        dup_result["payment_id"].as_str().unwrap_or(""),
        payment_p1,
        "{dup}"
    );

    // Same external identity, different material → conflict, never a merge.
    let (status, body) = c
        .cmd(
            "payments.payment.record",
            "t08-pay-p1-mutate",
            json!({
                "source_ref": "ach-in-9001-diff",
                "amount": "41.0000",
                "currency": "USD",
                "party_id": vendor,
                "book_id": fx.book_id.to_string(),
                "funding_account_id": chart["1000"],
                "accounting_date": "2026-06-24",
                "channel": "MANUAL",
                "beneficiary_id": beneficiary_id,
                "provider_source": {
                    "provider": "ach-net",
                    "source_event_id": "evt-9001"
                },
                "targets": []
            }),
        )
        .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "IDEMPOTENCY_CONFLICT", "{body}");

    // -- 6. concurrent allocation race ---------------------------------------
    // Two allocations race over bill B's open item for the settlement's
    // entire 40.0000 residual. Only one can land — no double-spend.
    let race_payload = json!({
        "payment_id": payment_p1,
        "book_id": fx.book_id.to_string(),
        "accounting_date": "2026-06-24",
        "targets": [{"open_item_id": ap_item_b, "amount": "40.0000"}]
    });
    let f1 = c.cmd_owned(
        "payments.unapplied.apply",
        "t08-race-1",
        race_payload.clone(),
    );
    let f2 = c.cmd_owned("payments.unapplied.apply", "t08-race-2", race_payload);
    let (r1, r2) = tokio::join!(f1, f2);
    let outcomes = [r1, r2];
    let ok = outcomes.iter().filter(|(s, _)| *s == OK).count();
    assert_eq!(ok, 1, "exactly one allocation lands: {outcomes:?}");
    let item = get_open_item(c, "payables", &ap_item_b).await;
    assert_eq!(
        item["allocated_total"], "40.0000",
        "single valid outcome, no double-spend: {item}"
    );
    assert_eq!(item["open_amount"], "20.0000", "{item}");

    // -- 7. reverse the raced allocation, re-apply ----------------------------
    let winner = outcomes
        .iter()
        .find(|(s, _)| *s == OK)
        .map(|(_, b)| b.clone())
        .expect("one winner");
    let alloc_id = winner["receipt"]["result"]["allocations"][0]["allocation_id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| bid(&winner, "AP_ALLOCATION"))
        .expect("winning allocation id: {winner}");
    c.must(
        "payments.allocation.reverse",
        "t08-reverse-b",
        json!({
            "allocation_id": alloc_id,
            "book_id": fx.book_id.to_string(),
            "accounting_date": "2026-06-27"
        }),
    )
    .await;
    let item = get_open_item(c, "payables", &ap_item_b).await;
    assert_eq!(item["open_amount"], "60.0000", "{item}");

    // Re-apply over the reversed allocation — the residual returns to
    // the advance leg and is consumed again at the new journal date.
    c.must(
        "payments.unapplied.apply",
        "t08-apply-b2",
        json!({
            "payment_id": payment_p1,
            "book_id": fx.book_id.to_string(),
            "accounting_date": "2026-06-27",
            "targets": [{"open_item_id": ap_item_b, "amount": "40.0000"}]
        }),
    )
    .await;
    let item = get_open_item(c, "payables", &ap_item_b).await;
    assert_eq!(item["open_amount"], "20.0000", "{item}");

    // -- 8. reconcile the sandbox payment's bank line -------------------------
    import_statement(c, &bank_account_id, &t08_csv(), "t08-import").await;
    let body = c
        .must(
            "recon.session.open",
            "t08-recon-open",
            json!({
                "bank_account_id": bank_account_id,
                "window_start": "2026-06-20",
                "window_end": "2026-06-30",
                "opening_balance": "2000.0000",
                "closing_balance": "1760.0000",
                "statement_reference": "STMT-VEND-06"
            }),
        )
        .await;
    let session_id = result_id(&body, "session_id", "RECON_SESSION");
    c.must(
        "recon.candidates.generate",
        "t08-recon-gen",
        json!({ "session_id": session_id, "policy": std_policy() }),
    )
    .await;
    let lines = session_lines(c, &session_id).await;
    assert_eq!(lines.len(), 1, "{lines:?}");
    // The engine proposes several candidates over the single line —
    // commit the one that links the recorded sandbox payment.
    let proposals = proposed_matches(c, &session_id).await;
    let (match_id, _left, _right) = proposals
        .iter()
        .find(|(_, _, right)| right.iter().any(|p| p == &sandbox_payment))
        .unwrap_or_else(|| panic!("a proposal links the sandbox payment: {proposals:?}"));
    let m = confirm_and_commit(c, match_id, "t08-m1").await;
    let linked = m["linked_payment_id"]
        .as_str()
        .or_else(|| m["match"]["linked_payment_id"].as_str());
    assert_eq!(
        linked,
        Some(sandbox_payment.as_str()),
        "bank line links the recorded payment, not a provider call: {m}"
    );
    c.must(
        "recon.session.close",
        "t08-recon-close",
        json!({ "session_id": session_id }),
    )
    .await;

    // -- 9. AP aging / vendor statement / GL tie-out --------------------------
    let (status, aging) = c
        .read(
            "reporting",
            "ap_aging",
            &[],
            Some(json!({
                "as_of": "2026-06-30",
                "party_id": vendor,
                "book_id": fx.book_id.to_string(),
                "currency": "USD",
                "limit": 100
            })),
        )
        .await;
    assert_eq!(status, OK, "{aging}");
    // Bill C (80, live-parked) + bill B residual (20) remain payable —
    // the report's own totals row proves the exact residual.
    let totals = aging["data"]["totals"]
        .as_array()
        .unwrap_or_else(|| panic!("ap aging totals: {aging}"));
    assert_eq!(
        totals[0]["total"].as_str().unwrap_or(""),
        "100.0000",
        "{aging}"
    );
    assert_eq!(totals[0]["item_count"].as_i64().unwrap_or(0), 2, "{aging}");

    let (status, stmt) = c
        .read(
            "reporting",
            "vendor_statement",
            &[],
            Some(json!({
                "party_id": vendor,
                "from": "2026-06-01",
                "to": "2026-06-30",
                "book_id": fx.book_id.to_string(),
                "currency": "USD",
                "limit": 100
            })),
        )
        .await;
    assert_eq!(status, OK, "{stmt}");

    let tie = control_tie_out(c, fx.book_id, "2026-06-30", "t08").await;
    assert!(tie["rows"].is_array(), "{tie}");

    // -- 10. stable receipts + idempotent retry -------------------------------
    let (status, replay) = c
        .cmd(
            "payments.payment.record",
            "t08-pay-p1",
            json!({
                "source_ref": "ach-in-9001",
                "amount": "40.0000",
                "currency": "USD",
                "party_id": vendor,
                "book_id": fx.book_id.to_string(),
                "funding_account_id": chart["1000"],
                "accounting_date": "2026-06-24",
                "channel": "MANUAL",
                "beneficiary_id": beneficiary_id,
                "provider_source": {
                    "provider": "ach-net",
                    "source_event_id": "evt-9001"
                },
                "targets": []
            }),
        )
        .await;
    assert_eq!(status, OK, "{replay}");
    assert_eq!(replay["replayed"], true, "{replay}");
    assert_eq!(
        replay["receipt"]["command_id"], p1["receipt"]["command_id"],
        "retry returns the recorded receipt"
    );
    let (status, body) = c.outcome("payments.payment.record", "t08-pay-p1").await;
    assert_eq!(status, OK, "{body}");
    assert_eq!(body["receipt"]["command_id"], p1["receipt"]["command_id"]);
}

// ---------------------------------------------------------------------------
// shared journey drivers (public surface only)
// ---------------------------------------------------------------------------

/// Drive a registered bill through submit → approve (approver, SoD) → post →
/// materialize; returns the AP open-item id.
async fn drive_bill(
    c: &V2Client,
    approver: &V2Client,
    bill_id: &str,
    header_id: &str,
    stem: &str,
    accounting_date: &str,
) -> String {
    let body = c
        .must(
            "payables.bill.submit",
            &format!("{stem}-submit"),
            json!({ "bill_id": bill_id, "accounting_date": accounting_date }),
        )
        .await;
    result_id(&body, "approval_id", "APPROVAL");

    approver
        .must(
            "payables.bill.decide",
            &format!("{stem}-decide"),
            json!({ "bill_id": bill_id, "decision": "APPROVE" }),
        )
        .await;

    let version = header_version(&get_header(c, header_id).await);
    c.must(
        "payables.bill.post",
        &format!("{stem}-post"),
        json!({
            "bill_id": bill_id,
            "header_id": header_id,
            "book_id": c.book_id.to_string(),
            "accounting_date": accounting_date,
            "expected_version": version
        }),
    )
    .await;

    let body = c
        .must(
            "payables.open_item.materialize",
            &format!("{stem}-materialize"),
            json!({ "header_id": header_id }),
        )
        .await;
    result_id(&body, "open_item_id", "AP_OPEN_ITEM")
}

struct Prepared {
    intent_id: String,
    /// Bound approval id — kept for callers that assert on the specific
    /// approval a revision move invalidates.
    #[allow(dead_code)]
    approval_id: String,
    /// The beneficiary revision the intent bound.
    bound_revision: i64,
}

/// `payments.prepare` + approver `payments.approve` — returns the prepared
/// intent (APPROVED state) with its bound approval id.
#[allow(clippy::too_many_arguments)]
async fn prepare_intent(
    c: &V2Client,
    approver: &V2Client,
    stem: &str,
    party_id: &str,
    beneficiary_id: &str,
    funding_account_id: &str,
    open_item_id: &str,
    amount: &str,
    connector: &str,
) -> Prepared {
    let body = c
        .must(
            "payments.prepare",
            &format!("{stem}-prepare"),
            json!({
                "party_id": party_id,
                "book_id": c.book_id.to_string(),
                "targets": [{"open_item_id": open_item_id, "amount": amount}],
                "beneficiary_id": beneficiary_id,
                "funding_account_id": funding_account_id,
                "value_date": "2026-06-25",
                "connector": connector
            }),
        )
        .await;
    let result = &body["receipt"]["result"];
    let intent_id = result["intent_id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| bid(&body, "PAYMENT_INTENT"))
        .expect("intent id");
    let approval_id = result["approval_id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| bid(&body, "APPROVAL"))
        .expect("approval id");

    // The bound revision is read back through the intent read — approval
    // integrity is observable through the public surface.
    let (status, intent) = c
        .read(
            "settlements",
            "get_intent",
            &[("intent_id", &intent_id)],
            None,
        )
        .await;
    assert_eq!(status, OK, "{intent}");
    let bound_revision = intent["data"]["intent"]["beneficiary_revision"]
        .as_i64()
        .or_else(|| intent["data"]["beneficiary_revision"].as_i64())
        .unwrap_or(1);

    approver
        .must(
            "payments.approve",
            &format!("{stem}-approve"),
            json!({ "intent_id": intent_id, "decision": "APPROVE" }),
        )
        .await;

    Prepared {
        intent_id,
        approval_id,
        bound_revision,
    }
}

/// CSV mapping for the multi-KB statement — real column names, not the
/// single-letter shape the old 100-item list decode forced.
fn g_csv_mapping() -> Value {
    json!({
        "encoding": "utf-8",
        "delimiter": ",",
        "has_header": true,
        "date_format": "%Y-%m-%d",
        "decimal_separator": ".",
        "columns": {
            "booking_date": "booking_date",
            "amount": "amount",
            "description": "description",
            "reference": "reference"
        },
        "amount_mode": "SIGNED",
        "sign_rule": {"negative_is_debit": true},
        "currency_default": "USD",
        "timezone": "UTC"
    })
}

/// HC10-G — a REAL statement through the evidence-anchored import path
/// plus the public proposed-matches read.
///
/// G1: the staged CSV is several KB — far over the old 100-item list cap
/// the wire decode used to apply, and over the 8 KiB inline bound — so
/// it rides the codebase's established large-payload convention end to
/// end: `POST /api/v1/media` (raw bytes) → `evidence.register` (anchored
/// + checksum-verified) → `banking.import.stage{evidence_id}` (the
/// service resolves + re-verifies the bytes itself). Parse + commit run
/// through the same public commands as the inline path.
///
/// G2: `reconciliation.session_matches` lists the session's open
/// matches; the listed `match_id` is fed verbatim to
/// `recon.match.confirm` + `recon.match.commit` — no client-side digest.
#[tokio::test]
async fn hc10g_import_evidence_ref_and_session_matches_read() {
    let Some(fx) = fixture("hc10g").await else {
        return;
    };
    let c = &fx.owner;

    // -- setup: chart, a customer + invoice so a real receipt exists to
    //        reconcile the imported bank line against ------------------
    upsert_series(c, "INVOICE", "INV-STD", "INV-").await;
    let chart = chart(c).await;
    seed_account_roles(c, fx.book_id, &chart).await;
    let customer = create_party(c, "g-party", "Acme Wholesale", &["CUSTOMER"]).await;
    let bank_account_id = open_bank_account(c, "g-bank", &chart["1000"]).await;
    let header_id = draft_doc(c, "g-draft", "INVOICE", &customer, "1500.0000").await;
    let version = header_version(&get_header(c, &header_id).await);
    c.must(
        "commercial.document.issue",
        "g-issue",
        json!({
            "header_id": header_id,
            "expected_version": version,
            "book_id": fx.book_id.to_string(),
            "accounting_date": "2026-06-20"
        }),
    )
    .await;
    let body = c
        .must(
            "receivables.open_item.materialize",
            "g-item",
            json!({ "header_id": header_id }),
        )
        .await;
    let open_item_id = result_id(&body, "open_item_id", "AR_OPEN_ITEM");
    let rcpt = c
        .must(
            "payments.receipt.record",
            "g-rcpt",
            json!({
                "source_ref": "wire-acme-1500",
                "amount": "1500.0000",
                "currency": "USD",
                "party_id": customer,
                "book_id": fx.book_id.to_string(),
                "funding_account_id": chart["1000"],
                "accounting_date": "2026-06-21",
                "channel": "MANUAL",
                "targets": []
            }),
        )
        .await;
    let payment_id = result_id(&rcpt, "payment_id", "PAYMENT");
    c.must(
        "payments.unapplied.apply",
        "g-apply",
        json!({
            "payment_id": payment_id,
            "book_id": fx.book_id.to_string(),
            "accounting_date": "2026-06-21",
            "targets": [{"open_item_id": open_item_id, "amount": "1500.0000"}]
        }),
    )
    .await;

    // -- G1: a real statement — 400 rows ≈ 24 KiB, far over both the old
    //        100-item decode cap and the 8 KiB inline bound -------------
    let mut csv = String::from("booking_date,amount,description,reference\n");
    csv.push_str("2026-06-21,1500.00,Acme Wholesale wire,REF-1500\n");
    for i in 0..400u32 {
        let day = (i % 28) + 1;
        let amount = if i % 7 == 0 {
            format!("-{}.00", i + 10)
        } else {
            format!("{}.00", i + 10)
        };
        csv.push_str(&format!(
            "2026-06-{day:02},{amount},Statement row {i:04} with a realistic narrative,REF-{i:04}\n"
        ));
    }
    let bytes = csv.into_bytes();
    assert!(
        bytes.len() > 8 * 1024,
        "statement is genuinely multi-KB: {} bytes",
        bytes.len()
    );

    // Upload the bytes through the media surface — the same flow every
    // binary payload uses; the response row is everything
    // evidence.register needs (bucket, key, checksum).
    let (status, body) = c.post_media("statement-06.csv", "text/csv", &bytes).await;
    assert_eq!(status, OK, "{body}");
    let media = &body["object"];
    let media_id = media["id"].as_str().expect("media object id");
    assert_eq!(
        media["size_bytes"].as_i64().unwrap() as usize,
        bytes.len(),
        "media row recorded the full upload: {body}"
    );
    let evidence = c
        .must(
            "evidence.register",
            "g-evidence",
            json!({
                "document_type": "BANK_STATEMENT",
                "origin_channel": "BATCH_IMPORT",
                "retention_class": "ACCOUNTING",
                "book_id": fx.book_id.to_string(),
                "source_media_object_id": media_id,
                "source_bucket": media["bucket"].as_str().unwrap(),
                "source_object_key": media["object_key"].as_str().unwrap(),
                "checksum_sha256": media["checksum_sha256"].as_str().unwrap(),
                "encryption_status": "UNENCRYPTED",
                "detail": {"statement": "2026-06"},
                "size_bytes": bytes.len() as i64
            }),
        )
        .await;
    let evidence_id = evidence["receipt"]["result"]["evidence_id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| bid(&evidence, "evidence_object"))
        .expect("evidence id");

    // Stage by evidence reference — `content` is absent, the service
    // resolves + re-verifies the bytes through the evidence anchor.
    let body = c
        .must(
            "banking.import.stage",
            "g-stage",
            json!({
                "bank_account_id": bank_account_id,
                "source_kind": "CSV",
                "source_name": "statement-06.csv",
                "evidence_id": evidence_id,
                "parser_name": "csv",
                "parser_version": 1,
                "mapping": g_csv_mapping()
            }),
        )
        .await;
    let import_id = body["receipt"]["result"]["import_id"]
        .as_str()
        .map(str::to_string)
        .or_else(|| bid(&body, "BANK_IMPORT"))
        .expect("import id");
    // The staged import adopts the client's own evidence row (content-
    // addressed dedupe converges on the registered object).
    let (status, imp) = c
        .read("banking", "get_import", &[("import_id", &import_id)], None)
        .await;
    assert_eq!(status, OK, "{imp}");
    assert_eq!(
        imp["data"]["import"]["evidence_id"]
            .as_str()
            .or_else(|| imp["data"]["evidence_id"].as_str()),
        Some(evidence_id.as_str()),
        "staged import carries the registered evidence id: {imp}"
    );

    c.must(
        "banking.import.parse",
        "g-parse",
        json!({ "import_id": import_id }),
    )
    .await;
    c.must(
        "banking.import.commit",
        "g-commit",
        json!({ "import_id": import_id }),
    )
    .await;

    // -- G2: session + candidates + the new public read -----------------
    let body = c
        .must(
            "recon.session.open",
            "g-recon-open",
            json!({
                "bank_account_id": bank_account_id,
                "window_start": "2026-06-20",
                "window_end": "2026-06-30",
                "opening_balance": "1000.0000",
                "closing_balance": "2500.0000",
                "statement_reference": "STMT-G-06"
            }),
        )
        .await;
    let session_id = result_id(&body, "session_id", "RECON_SESSION");
    c.must(
        "recon.candidates.generate",
        "g-recon-gen",
        json!({ "session_id": session_id, "policy": std_policy() }),
    )
    .await;

    // The new read lists proposed matches — the listed match_id must be
    // the same identity recon.match.confirm/commit accept.
    let proposals = proposed_matches(c, &session_id).await;
    assert!(
        !proposals.is_empty(),
        "candidates generated for the session: {proposals:?}"
    );
    let (match_id, left, _right) = proposals
        .iter()
        .find(|(_, _, right)| right.iter().any(|p| p == &payment_id))
        .unwrap_or_else(|| panic!("a proposal links the recorded payment: {proposals:?}"));
    assert!(
        !left.is_empty(),
        "proposal binds a bank line: {proposals:?}"
    );
    let m = confirm_and_commit(c, match_id, "g-m1").await;
    assert_eq!(
        m["linked_payment_id"]
            .as_str()
            .or_else(|| m["match"]["linked_payment_id"].as_str()),
        Some(payment_id.as_str()),
        "listed match_id committed verbatim, linked the payment: {m}"
    );
}
