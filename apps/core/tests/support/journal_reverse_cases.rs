//! Shared proofs for journal reversal (roadmap phase 3c, requirement 1.4,
//! `.kiro/specs/ai-first-surface/`). Included by BOTH
//! `tests/journal_reverse_db.rs` (any Postgres, no Docker; it also runs
//! Property 12 as a proptest) and `tests-container/tests/finance_journal_reverse.rs`
//! (Docker suite; it runs the same cases over the fixed corpus). Every case
//! goes through the public `core_lib` API against a tenant provisioned from the
//! real migrations, so the reversal-once index is the migration's own.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};

use core_lib::auth::TenantContext;
use core_lib::db::DbRegistry;
use core_lib::finance::authorization::{self, ResolvedExecutionContext};
use core_lib::finance::commands::error::CommandError;
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::context::{self, AccountingDate, MemberSpec};
use core_lib::finance::identity;
use core_lib::finance::posting::{
    post_journal, reverse_journal, JournalPosting, PostingLine, ReverseJournal,
};
use core_lib::render::format_money;
use core_lib::workspaces::OWNER_SCOPES;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseBackend, Statement, TransactionTrait};
use serde_json::{json, Value as Json};
use uuid::Uuid;

/// Posting accounts the generated journals draw from.
pub const ACCOUNTS: [&str; 6] = ["1000", "1100", "2000", "3000", "4000", "5000"];

/// Three open periods, one closed period and a date with no period at all.
pub const OPEN_A: &str = "2020-05-15";
pub const OPEN_B: &str = "2020-06-15";
pub const OPEN_C: &str = "2020-07-15";
pub const CLOSED_DATE: &str = "2020-03-15";
pub const CLOSED_PERIOD_NAME: &str = "2020-03";
pub const UNCOVERED_DATE: &str = "2019-12-15";

pub fn date(raw: &str) -> AccountingDate {
    AccountingDate::parse(raw).expect("date")
}

/// A provisioned tenant with an owner, a clerk who lacks `journal:adjust`, a
/// primary book, a calendar, a chart and three dimension sets.
pub struct Env {
    pub schema: String,
    pub entity_id: Uuid,
    pub book_id: Uuid,
    pub ctx: ResolvedExecutionContext,
    pub clerk: ResolvedExecutionContext,
    /// Index 0 is "no dimension"; 1..=3 are real sets.
    pub dim_sets: [Option<Uuid>; 4],
    slot: AtomicU32,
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

/// Seed one freshly provisioned pool tenant (`schema` already migrated from the
/// template) and resolve the two contexts.
pub async fn provision_env(reg: &DbRegistry, tenant_id: Uuid, schema: &str) -> Env {
    reg.catalog
        .execute_unprepared(authorization::ddl::CATALOG_DDL)
        .await
        .expect("catalog authorization ddl");
    reg.tenant_pool
        .execute_unprepared(&format!(
            "INSERT INTO \"{schema}\".workspace_preferences \
             (base_currency,country,fiscal_year_start_month,business_type) \
             VALUES ('USD','US',1,'service')"
        ))
        .await
        .expect("workspace preferences");
    let owner = Uuid::new_v4();
    let clerk = Uuid::new_v4();
    for (user, role) in [(owner, "COMPANY_OWNER"), (clerk, "DATA_ENTRY")] {
        reg.catalog
            .execute_unprepared(&format!(
                "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
                 VALUES ('{user}','{user}@reverse.test','!external-auth','','')"
            ))
            .await
            .expect("user");
        reg.catalog
            .execute_unprepared(&format!(
                "INSERT INTO global_catalog.tenant_assignments \
                 (user_id,tenant_id,assigned_role,granted_scopes) \
                 VALUES ('{user}','{tenant_id}','{role}',{})",
                scopes_sql(OWNER_SCOPES)
            ))
            .await
            .expect("assignment");
    }
    let mapped = identity::map_existing_tenant(reg, tenant_id)
        .await
        .expect("map tenant");

    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{schema}\", public"))
        .await
        .expect("search_path");
    let book = context::provision_primary_book(&tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("primary book");

    // History lives in 2020 (open May, June and July; March closed), and the
    // current month is open so a default date that falls back to "today" has a
    // period to land in.
    let fy2020 = context::create_fiscal_year(
        &tx,
        &context::NewFiscalYear {
            book_id: book.id,
            code: "FY2020".into(),
            start_date: date("2020-01-01"),
            end_date: date("2021-01-01"),
        },
    )
    .await
    .expect("fiscal year 2020");
    let mut closed_period = None;
    for (seq, month) in [(3, "03"), (5, "05"), (6, "06"), (7, "07")] {
        let end = if month == "07" {
            "2020-08-01".to_string()
        } else {
            format!("2020-{:02}-01", month.parse::<u32>().unwrap() + 1)
        };
        let period = context::create_fiscal_period(
            &tx,
            &context::NewFiscalPeriod {
                fiscal_year_id: fy2020.id,
                book_id: book.id,
                seq,
                name: format!("2020-{month}"),
                start_date: date(&format!("2020-{month}-01")),
                end_date: date(&end),
            },
        )
        .await
        .expect("period");
        if month == "03" {
            closed_period = Some(period);
        }
    }
    let closed = closed_period.expect("march period");
    context::transition_period(&tx, closed.id, context::PeriodState::SoftClosed, None, 1)
        .await
        .expect("soft close");
    context::transition_period(
        &tx,
        closed.id,
        context::PeriodState::Closed,
        Some(Uuid::new_v4()),
        2,
    )
    .await
    .expect("close");
    create_period_around(&tx, book.id, today(), "TODAY", 50).await;

    tx.execute_unprepared(
        "INSERT INTO chart_of_accounts \
         (account_number, account_name, account_type, current_balance, is_active) VALUES \
         ('1000','Cash','ASSET',0,true), ('1100','Receivables','ASSET',0,true), \
         ('2000','Payables','LIABILITY',0,true), ('3000','Equity','EQUITY',0,true), \
         ('4000','Revenue','REVENUE',0,true), ('5000','Expense','EXPENSE',0,true)",
    )
    .await
    .expect("chart");

    let region = context::create_dimension(&tx, mapped.entity_id, "REGION", "Region")
        .await
        .expect("dimension");
    let project = context::create_dimension(&tx, mapped.entity_id, "PROJECT", "Project")
        .await
        .expect("dimension");
    for (dim, code) in [(&region, "NORTH"), (&region, "SOUTH"), (&project, "ALPHA")] {
        context::create_dimension_value(&tx, dim.id, mapped.entity_id, code, code)
            .await
            .expect("dimension value");
    }
    let member = |d: &str, v: &str| MemberSpec {
        dimension_code: d.into(),
        value_code: v.into(),
    };
    let mut dim_sets = [None; 4];
    for (i, members) in [
        vec![member("REGION", "NORTH")],
        vec![member("REGION", "SOUTH")],
        vec![member("REGION", "NORTH"), member("PROJECT", "ALPHA")],
    ]
    .into_iter()
    .enumerate()
    {
        dim_sets[i + 1] = Some(
            context::ensure_dimension_set(&tx, mapped.entity_id, &members)
                .await
                .expect("dimension set")
                .id,
        );
    }
    tx.commit().await.expect("seed commit");

    let resolve = |user: Uuid| {
        let tctx = TenantContext {
            user_id: user.to_string(),
            tenant_id: tenant_id.to_string(),
            schema_name: schema.to_string(),
            scopes: OWNER_SCOPES.iter().map(|s| s.to_string()).collect(),
        };
        async move {
            authorization::resolve_rest(
                reg,
                &tctx,
                &authorization::RequestSelection {
                    entity_id: Some(mapped.entity_id),
                    book_id: Some(book.id),
                    correlation_id: Some("journal-reverse".into()),
                    causation_id: None,
                },
            )
            .await
            .expect("context resolves")
        }
    };
    Env {
        schema: schema.to_string(),
        entity_id: mapped.entity_id,
        book_id: book.id,
        ctx: resolve(owner).await,
        clerk: resolve(clerk).await,
        dim_sets,
        slot: AtomicU32::new(0),
    }
}

fn today() -> AccountingDate {
    AccountingDate::from_naive(chrono::Utc::now().date_naive())
}

/// A year and a one-month period containing `day`, both named after `tag`.
async fn create_period_around(
    tx: &sea_orm::DatabaseTransaction,
    book_id: Uuid,
    day: AccountingDate,
    tag: &str,
    seq: i32,
) -> context::FiscalPeriod {
    use chrono::Datelike;
    let n = day.naive();
    let year_start = date(&format!("{:04}-01-01", n.year()));
    let year_end = date(&format!("{:04}-01-01", n.year() + 1));
    let month_start = date(&format!("{:04}-{:02}-01", n.year(), n.month()));
    let month_end = if n.month() == 12 {
        year_end
    } else {
        date(&format!("{:04}-{:02}-01", n.year(), n.month() + 1))
    };
    let year = context::create_fiscal_year(
        tx,
        &context::NewFiscalYear {
            book_id,
            code: format!("FY-{tag}-{}", n.year()),
            start_date: year_start,
            end_date: year_end,
        },
    )
    .await
    .expect("fiscal year");
    context::create_fiscal_period(
        tx,
        &context::NewFiscalPeriod {
            fiscal_year_id: year.id,
            book_id,
            seq,
            name: format!("{tag}-{}", n.format("%Y-%m")),
            start_date: month_start,
            end_date: month_end,
        },
    )
    .await
    .expect("period")
}

impl Env {
    /// A fresh one-month period far in the future whose date can be posted to
    /// while open and then closed, so an original can sit in a closed period.
    async fn closable_period(&self, reg: &DbRegistry) -> (AccountingDate, Uuid) {
        let n = self.slot.fetch_add(1, Ordering::SeqCst);
        let day = date(&format!("{:04}-01-15", 2100 + n));
        let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
        let tx = conn.begin().await.expect("begin");
        tx.execute_unprepared(&format!(
            "SET LOCAL search_path TO \"{}\", public",
            self.schema
        ))
        .await
        .expect("search_path");
        let period = create_period_around(&tx, self.book_id, day, "SLOT", 100 + n as i32).await;
        tx.commit().await.expect("commit");
        (day, period.id)
    }

    async fn close_period(&self, reg: &DbRegistry, period_id: Uuid) {
        let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
        let tx = conn.begin().await.expect("begin");
        tx.execute_unprepared(&format!(
            "SET LOCAL search_path TO \"{}\", public",
            self.schema
        ))
        .await
        .expect("search_path");
        context::transition_period(&tx, period_id, context::PeriodState::SoftClosed, None, 1)
            .await
            .expect("soft close");
        context::transition_period(
            &tx,
            period_id,
            context::PeriodState::Closed,
            Some(Uuid::new_v4()),
            2,
        )
        .await
        .expect("close");
        tx.commit().await.expect("commit");
    }
}

// ---------------------------------------------------------------------------
// database helpers
// ---------------------------------------------------------------------------

async fn json_rows(reg: &DbRegistry, sql: &str) -> Vec<Json> {
    let wrapped = format!("SELECT to_jsonb(t)::text AS j FROM ({sql}) t");
    let rows = reg
        .tenant_pool
        .query_all(Statement::from_string(DatabaseBackend::Postgres, wrapped))
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
    rows.iter()
        .map(|r| serde_json::from_str(&r.try_get::<String>("", "j").unwrap()).unwrap())
        .collect()
}

async fn one(reg: &DbRegistry, sql: &str) -> Json {
    let mut rows = json_rows(reg, sql).await;
    assert_eq!(rows.len(), 1, "{sql}");
    rows.remove(0)
}

/// Row counts of every table a posting touches, taken together.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Counts {
    journals: i64,
    lines: i64,
    events: i64,
    receipts: i64,
    effects: i64,
    head: i64,
}

pub async fn counts(reg: &DbRegistry, env: &Env) -> Counts {
    let s = &env.schema;
    let row = one(
        reg,
        &format!(
            "SELECT (SELECT COUNT(*) FROM \"{s}\".book_journals) AS journals, \
                    (SELECT COUNT(*) FROM \"{s}\".book_journal_lines) AS lines, \
                    (SELECT COUNT(*) FROM \"{s}\".events) AS events, \
                    (SELECT COUNT(*) FROM \"{s}\".command_receipts) AS receipts, \
                    (SELECT COUNT(*) FROM \"{s}\".command_effects) AS effects, \
                    COALESCE((SELECT head FROM \"{s}\".book_heads), 0) AS head"
        ),
    )
    .await;
    let n = |k: &str| row[k].as_i64().unwrap();
    Counts {
        journals: n("journals"),
        lines: n("lines"),
        events: n("events"),
        receipts: n("receipts"),
        effects: n("effects"),
        head: n("head"),
    }
}

/// The original's header and lines as stored, serialised: byte-identical
/// before and after means nothing touched them.
async fn stored(reg: &DbRegistry, env: &Env, journal_id: Uuid) -> String {
    let s = &env.schema;
    let header = json_rows(
        reg,
        &format!("SELECT * FROM \"{s}\".book_journals WHERE id = '{journal_id}'"),
    )
    .await;
    let lines = json_rows(
        reg,
        &format!(
            "SELECT * FROM \"{s}\".book_journal_lines WHERE journal_id = '{journal_id}' \
             ORDER BY ordinal"
        ),
    )
    .await;
    json!({"header": header, "lines": lines}).to_string()
}

pub fn committed(execution: Execution, what: &str) -> Json {
    match execution {
        Execution::Committed { receipt, .. } => {
            assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{what}: {receipt:?}");
            receipt.result.clone().expect("result")
        }
        Execution::Replay { .. } => panic!("{what}: unexpected replay"),
    }
}

fn id_of(result: &Json) -> Uuid {
    Uuid::parse_str(result["journal_id"].as_str().expect("journal_id")).unwrap()
}

// ---------------------------------------------------------------------------
// commands
// ---------------------------------------------------------------------------

/// One generated entry: a debit line and a credit line of the same amount.
#[derive(Debug, Clone)]
pub struct Entry {
    pub debit: usize,
    pub credit: usize,
    /// Amount in ten-thousandths: at least 0.0001, and as large as 14 whole
    /// digits, well past what a binary float keeps exact.
    pub units: u64,
    /// 0 none, 1..=3 a dimension set.
    pub dim: usize,
}

fn money(units: u64) -> String {
    format_money(&Decimal::new(units as i64, 4))
}

fn posting_lines(env: &Env, entries: &[Entry], tax: bool) -> Vec<PostingLine> {
    let mut lines = Vec::new();
    for entry in entries {
        for (account, debit, credit) in [
            (entry.debit, money(entry.units), money(0)),
            (entry.credit, money(0), money(entry.units)),
        ] {
            lines.push(PostingLine {
                account_number: ACCOUNTS[account % ACCOUNTS.len()].into(),
                debit,
                credit,
                currency: None,
                dimension_set_id: env.dim_sets[entry.dim % 4],
                tax: None,
            });
        }
    }
    if tax {
        lines[0].tax = Some(json!({"code": "GST18", "rate": "18.0000", "role": "TAX_PAYABLE"}));
    }
    lines
}

fn unique(tag: &str) -> String {
    format!("{tag}-{}", Uuid::new_v4())
}

/// A replayed command mints a claim it never consumes (the kernel answers from
/// the receipt before it accepts one), and a principal may hold only so many
/// issued claims at a time. Let those lapse, as they would with time, so a long
/// run of cases is not stopped by the bound.
async fn let_unused_claims_lapse(reg: &DbRegistry) {
    reg.catalog
        .execute_unprepared(
            "UPDATE global_catalog.authorization_claims SET state = 'EXPIRED' \
             WHERE state = 'ISSUED'",
        )
        .await
        .expect("claims lapse");
}

/// Post one generated journal as the owner and return its id.
pub async fn post(
    reg: &DbRegistry,
    env: &Env,
    entries: &[Entry],
    tax: bool,
    on: AccountingDate,
    description: &str,
) -> Uuid {
    let_unused_claims_lapse(reg).await;
    let mut input = JournalPosting {
        idempotency_key: unique("post"),
        book_id: Some(env.book_id),
        accounting_date: on,
        description: description.into(),
        lines: posting_lines(env, entries, tax),
        source_refs: vec![],
        correlation_id: None,
        causation_id: None,
        claim_id: None,
    };
    let binding = input.claim_binding(&env.ctx, env.book_id);
    input.claim_id = Some(
        authorization::mint_claim(reg, &env.ctx, &binding)
            .await
            .expect("claim")
            .id,
    );
    let execution = post_journal(reg, &env.ctx, input).await.expect("posts");
    id_of(&committed(execution, "post"))
}

pub async fn reverse(
    reg: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
    journal_id: Uuid,
    on: Option<AccountingDate>,
    description: Option<&str>,
) -> Result<Execution, CommandError> {
    reverse_journal(
        reg,
        ctx,
        ReverseJournal {
            idempotency_key: key.into(),
            journal_id,
            accounting_date: on,
            description: description.map(str::to_string),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
}

// ---------------------------------------------------------------------------
// Property 12
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenDay {
    A,
    B,
    C,
}

impl OpenDay {
    fn date(self) -> AccountingDate {
        date(match self {
            OpenDay::A => OPEN_A,
            OpenDay::B => OPEN_B,
            OpenDay::C => OPEN_C,
        })
    }
}

/// Where the original sits when the reversal is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Original {
    Open(OpenDay),
    /// Posted into a period that was then closed.
    ClosedLater,
}

/// The date the person asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Default,
    Open(OpenDay),
    ClosedPeriod,
    Uncovered,
}

/// What already happened to the journal being reversed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prior {
    Nothing,
    /// It was already reversed by an earlier, different key.
    AlreadyReversed,
    /// The journal asked about is itself the reversal of another.
    ReverseTheReversal,
}

#[derive(Debug, Clone)]
pub struct Case {
    pub entries: Vec<Entry>,
    pub tax: bool,
    pub original: Original,
    pub target: Target,
    pub prior: Prior,
    pub description: Option<String>,
}

/// What the rules say should happen, derived from the case alone.
#[derive(Debug, PartialEq, Eq)]
enum Expect {
    Written,
    Refused {
        code: &'static str,
        reason_has: &'static str,
    },
}

fn expectation(case: &Case, prior: Prior) -> Expect {
    match (prior, case.tax, case.target) {
        (Prior::ReverseTheReversal, _, _) => Expect::Refused {
            code: "FORBIDDEN",
            reason_has: "journal_is_reversal",
        },
        (Prior::AlreadyReversed, _, _) => Expect::Refused {
            code: "FORBIDDEN",
            reason_has: "journal_already_reversed",
        },
        (_, true, _) => Expect::Refused {
            code: "FORBIDDEN",
            reason_has: "journal_carries_tax",
        },
        (_, _, Target::ClosedPeriod) => Expect::Refused {
            code: "PERIOD_CLOSED",
            reason_has: "state=CLOSED",
        },
        (_, _, Target::Uncovered) => Expect::Refused {
            code: "PERIOD_CLOSED",
            reason_has: "no_covering_period",
        },
        _ => Expect::Written,
    }
}

/// Run one generated case against the fixture and assert Property 12.
///
/// Property 12: reversal is an exact mirror, once. For a generated posted
/// journal (with and without dimensions, with and without a tax line, in an
/// open or a closed period), `journal.reverse` either writes exactly one
/// journal with the same accounts, currency and dimension set, debit and credit
/// swapped in transaction and functional amounts, `reversal_of` set, in an open
/// period, or (tax line, closed or uncovered period, already reversed, is a
/// reversal) writes nothing. The original's rows are byte-identical before and
/// after. The same key and request replays the first receipt; any other key
/// after success is refused.
pub async fn run_case(reg: &DbRegistry, env: &Env, case: &Case) {
    // A taxed journal can never be reversed, so there is no reversal to repeat
    // or to reverse again.
    let prior = if case.tax { Prior::Nothing } else { case.prior };

    // The original, in its period.
    let (original_day, slot_period) = match case.original {
        Original::Open(day) => (day.date(), None),
        Original::ClosedLater => {
            let (day, period) = env.closable_period(reg).await;
            (day, Some(period))
        }
    };
    let description = format!("P12 original {}", Uuid::new_v4().simple());
    let original = post(
        reg,
        env,
        &case.entries,
        case.tax,
        original_day,
        &description,
    )
    .await;
    if let Some(period) = slot_period {
        env.close_period(reg, period).await;
    }

    // What already happened to it.
    let subject = match prior {
        Prior::Nothing => original,
        Prior::AlreadyReversed => {
            let first = reverse(reg, &env.ctx, &unique("first"), original, None, None)
                .await
                .expect("the first reversal commits");
            let _ = committed(first, "first reversal");
            original
        }
        Prior::ReverseTheReversal => {
            let first = reverse(reg, &env.ctx, &unique("first"), original, None, None)
                .await
                .expect("the first reversal commits");
            id_of(&committed(first, "first reversal"))
        }
    };

    let requested = match case.target {
        Target::Default => None,
        Target::Open(day) => Some(day.date()),
        Target::ClosedPeriod => Some(date(CLOSED_DATE)),
        Target::Uncovered => Some(date(UNCOVERED_DATE)),
    };
    let key = unique("reverse");
    let subject_before = stored(reg, env, subject).await;
    let before = counts(reg, env).await;
    let result = reverse(
        reg,
        &env.ctx,
        &key,
        subject,
        requested,
        case.description.as_deref(),
    )
    .await;

    match expectation(case, prior) {
        Expect::Refused { code, reason_has } => {
            let err = result.expect_err("the reversal must be refused");
            assert_eq!(err.code(), code, "{err:?} for {case:?}");
            assert!(
                err.reason().contains(reason_has),
                "{reason_has} not in {err:?} for {case:?}"
            );
            if code == "PERIOD_CLOSED" && reason_has == "state=CLOSED" {
                assert!(
                    err.reason().contains(&format!("name={CLOSED_PERIOD_NAME}")),
                    "the refusal names the period: {err:?}"
                );
            }
            assert_eq!(counts(reg, env).await, before, "a refusal writes nothing");
            assert_eq!(stored(reg, env, subject).await, subject_before);
            return;
        }
        Expect::Written => {}
    }

    let result = committed(result.expect("the reversal commits"), "reversal");
    let reversal = id_of(&result);
    let after = counts(reg, env).await;
    assert_eq!(after.journals, before.journals + 1, "exactly one journal");
    assert_eq!(after.lines, before.lines + 2 * case.entries.len() as i64);
    assert_eq!(after.events, before.events + 1);
    assert_eq!(after.receipts, before.receipts + 1);
    assert_eq!(after.head, before.head + 1);
    assert_eq!(
        stored(reg, env, subject).await,
        subject_before,
        "the original is byte-identical"
    );

    // The date: the request's, else the original's when its period is open,
    // else today; always inside an open period.
    let expected_date = match (requested, case.original) {
        (Some(d), _) => d,
        (None, Original::Open(day)) => day.date(),
        (None, Original::ClosedLater) => today(),
    };
    let s = &env.schema;
    let header = one(
        reg,
        &format!(
            "SELECT id::text, book_id::text, accounting_date::text, description, \
                    reversal_of::text, fiscal_period_id::text FROM \"{s}\".book_journals \
             WHERE id = '{reversal}'"
        ),
    )
    .await;
    assert_eq!(header["reversal_of"], json!(subject.to_string()));
    assert_eq!(header["book_id"], json!(env.book_id.to_string()));
    let today_after = today();
    if requested.is_none() && matches!(case.original, Original::ClosedLater) {
        // The clock may roll over between the command and this check.
        let got = header["accounting_date"].as_str().unwrap();
        assert!(
            got == expected_date.to_db_string() || got == today_after.to_db_string(),
            "default date is today: {got}"
        );
    } else {
        assert_eq!(
            header["accounting_date"],
            json!(expected_date.to_db_string())
        );
    }
    let period_state = one(
        reg,
        &format!(
            "SELECT state FROM \"{s}\".fiscal_periods WHERE id = '{}'",
            header["fiscal_period_id"].as_str().unwrap()
        ),
    )
    .await;
    assert_eq!(period_state["state"], json!("OPEN"));
    let head_seq = one(
        reg,
        &format!("SELECT head_seq FROM \"{s}\".book_journals WHERE id = '{subject}'"),
    )
    .await["head_seq"]
        .as_i64()
        .unwrap();
    // A description that is blank once trimmed is the same as none.
    let expected_description = case
        .description
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("Reversal of journal {head_seq}: {description}"));
    assert_eq!(header["description"], json!(expected_description));
    assert_eq!(result["reversal_of"], json!(subject.to_string()));

    // The lines: same account, currency and dimension set, sides swapped,
    // transaction and functional amounts alike, no tax carried.
    let cols = "ordinal, account_id::text, account_number, currency, functional_currency, \
                debit_amount::text, credit_amount::text, functional_debit::text, \
                functional_credit::text, dimension_set_id::text, tax_snapshot";
    let orig_lines = json_rows(
        reg,
        &format!(
            "SELECT {cols} FROM \"{s}\".book_journal_lines WHERE journal_id = '{subject}' \
             ORDER BY ordinal"
        ),
    )
    .await;
    let rev_lines = json_rows(
        reg,
        &format!(
            "SELECT {cols} FROM \"{s}\".book_journal_lines WHERE journal_id = '{reversal}' \
             ORDER BY ordinal"
        ),
    )
    .await;
    assert_eq!(orig_lines.len(), rev_lines.len());
    for (o, r) in orig_lines.iter().zip(&rev_lines) {
        for same in [
            "ordinal",
            "account_id",
            "account_number",
            "currency",
            "functional_currency",
            "dimension_set_id",
        ] {
            assert_eq!(o[same], r[same], "{same} kept");
        }
        assert_eq!(o["debit_amount"], r["credit_amount"]);
        assert_eq!(o["credit_amount"], r["debit_amount"]);
        assert_eq!(o["functional_debit"], r["functional_credit"]);
        assert_eq!(o["functional_credit"], r["functional_debit"]);
        assert!(r["tax_snapshot"].is_null());
    }
    let unnetted = json_rows(
        reg,
        &format!(
            "SELECT account_id FROM \"{s}\".book_journal_lines \
             WHERE journal_id IN ('{subject}','{reversal}') \
             GROUP BY account_id HAVING SUM(debit_amount - credit_amount) <> 0"
        ),
    )
    .await;
    assert!(
        unnetted.is_empty(),
        "every account nets to zero: {unnetted:?}"
    );

    // The history row records the link.
    let event = one(
        reg,
        &format!(
            "SELECT data::text AS payload FROM \"{s}\".events \
             WHERE event_id = (SELECT source_event_id FROM \"{s}\".book_journals \
                               WHERE id = '{reversal}')"
        ),
    )
    .await;
    let payload: Json = serde_json::from_str(event["payload"].as_str().unwrap()).unwrap();
    assert_eq!(payload["reversal_of"], json!(subject.to_string()));

    // The same key and request replays the first receipt, writing nothing.
    let settled = counts(reg, env).await;
    let replay = reverse(
        reg,
        &env.ctx,
        &key,
        subject,
        requested,
        case.description.as_deref(),
    )
    .await
    .expect("replays");
    match replay {
        Execution::Replay { receipt, .. } => {
            assert_eq!(
                receipt.result.as_ref().unwrap()["journal_id"],
                result["journal_id"]
            );
        }
        Execution::Committed { .. } => panic!("the same key must replay"),
    }
    assert_eq!(counts(reg, env).await, settled);

    // Any other key is refused: the journal is reversed.
    let err = reverse(reg, &env.ctx, &unique("again"), subject, None, None)
        .await
        .expect_err("a second reversal is refused");
    assert_eq!(err.code(), "FORBIDDEN");
    assert!(err.reason().contains("journal_already_reversed"), "{err:?}");
    assert_eq!(counts(reg, env).await, settled);
}

/// A fixed corpus covering every cell of the case space that matters, for
/// runners without a generator.
pub fn corpus() -> Vec<Case> {
    let simple = vec![Entry {
        debit: 0,
        credit: 4,
        units: 1_000_000,
        dim: 0,
    }];
    let rich = vec![
        Entry {
            debit: 0,
            credit: 4,
            units: 123_456_789_012_345_678,
            dim: 1,
        },
        Entry {
            debit: 5,
            credit: 2,
            units: 7,
            dim: 3,
        },
        Entry {
            debit: 1,
            credit: 3,
            units: 999_999_999_999_999_999,
            dim: 2,
        },
    ];
    let mut cases = Vec::new();
    for entries in [&simple, &rich] {
        for original in [Original::Open(OpenDay::A), Original::ClosedLater] {
            for target in [
                Target::Default,
                Target::Open(OpenDay::C),
                Target::ClosedPeriod,
                Target::Uncovered,
            ] {
                for prior in [
                    Prior::Nothing,
                    Prior::AlreadyReversed,
                    Prior::ReverseTheReversal,
                ] {
                    for tax in [false, true] {
                        cases.push(Case {
                            entries: entries.clone(),
                            tax,
                            original,
                            target,
                            prior,
                            description: (target == Target::Default && !tax)
                                .then(|| "  Undone by request ".to_string()),
                        });
                    }
                }
            }
        }
    }
    cases
}

// ---------------------------------------------------------------------------
// examples that are not properties
// ---------------------------------------------------------------------------

/// The reversal-once index is the migration's: partial and unique, and a second
/// reversal row for one journal loses at it with the index's name.
pub async fn the_index_is_unique_and_partial_and_refuses_a_second_reversal_row(
    reg: &DbRegistry,
    env: &Env,
) {
    let s = &env.schema;
    let index = one(
        reg,
        &format!(
            "SELECT indexdef FROM pg_indexes \
             WHERE schemaname = '{s}' AND indexname = 'book_journals_reversal_once'"
        ),
    )
    .await;
    let def = index["indexdef"].as_str().unwrap();
    assert!(def.contains("UNIQUE"), "{def}");
    assert!(def.contains("(book_id, reversal_of)"), "{def}");
    assert!(def.contains("WHERE (reversal_of IS NOT NULL)"), "{def}");

    let entries = [Entry {
        debit: 0,
        credit: 4,
        units: 5_000,
        dim: 0,
    }];
    let original = post(reg, env, &entries, false, date(OPEN_A), "index original").await;
    let reversal = id_of(&committed(
        reverse(reg, &env.ctx, &unique("r"), original, None, None)
            .await
            .expect("reverses"),
        "reversal",
    ));
    let err = reg
        .tenant_pool
        .execute_unprepared(&format!(
            "INSERT INTO \"{s}\".book_journals \
             (id, book_id, entity_id, fiscal_period_id, head_seq, accounting_date, \
              description, source_event_id, command_id, reversal_of) \
             SELECT public.uuid_generate_v4(), book_id, entity_id, fiscal_period_id, head_seq + 1000, \
                    accounting_date, 'second reversal', source_event_id, command_id, \
                    reversal_of FROM \"{s}\".book_journals WHERE id = '{reversal}'"
        ))
        .await
        .expect_err("a second reversal row loses at the index");
    assert!(
        err.to_string().contains("book_journals_reversal_once"),
        "{err}"
    );

    // Ordinary journals (reversal_of NULL) are outside the index.
    for _ in 0..2 {
        post(reg, env, &entries, false, date(OPEN_A), "plain").await;
    }
}

/// Two reversals of one journal with different keys race: one commits, the
/// other is refused with the same words as a later retry, and only one
/// reversal row exists.
pub async fn two_concurrent_reversals_commit_exactly_one(reg: &DbRegistry, env: &Env) {
    let entries = [
        Entry {
            debit: 1,
            credit: 4,
            units: 250_000,
            dim: 1,
        },
        Entry {
            debit: 5,
            credit: 0,
            units: 1,
            dim: 0,
        },
    ];
    let original = post(reg, env, &entries, false, date(OPEN_B), "race original").await;
    let (key_a, key_b) = (unique("race-a"), unique("race-b"));
    let (a, b) = tokio::join!(
        reverse(reg, &env.ctx, &key_a, original, None, None),
        reverse(reg, &env.ctx, &key_b, original, None, None),
    );
    let (won, lost) = match (a, b) {
        (Ok(win), Err(lose)) | (Err(lose), Ok(win)) => (win, lose),
        (a, b) => panic!("exactly one reversal commits: {a:?} / {b:?}"),
    };
    let _ = committed(won, "winning reversal");
    assert_eq!(lost.code(), "FORBIDDEN", "{lost:?}");
    assert!(
        lost.reason().contains("journal_already_reversed"),
        "{lost:?}"
    );
    let n = one(
        reg,
        &format!(
            "SELECT COUNT(*) AS n FROM \"{}\".book_journals WHERE reversal_of = '{original}'",
            env.schema
        ),
    )
    .await["n"]
        .as_i64()
        .unwrap();
    assert_eq!(n, 1);
}

/// A member without `journal:adjust` is refused by the command, nothing written.
pub async fn a_member_without_journal_adjust_is_refused(reg: &DbRegistry, env: &Env) {
    let entries = [Entry {
        debit: 0,
        credit: 4,
        units: 42,
        dim: 0,
    }];
    let original = post(reg, env, &entries, false, date(OPEN_A), "capability").await;
    let before = counts(reg, env).await;
    let err = reverse(reg, &env.clerk, &unique("clerk"), original, None, None)
        .await
        .expect_err("a clerk cannot reverse");
    assert_eq!(err.code(), "FORBIDDEN");
    assert!(
        err.reason().contains("capability:journal:adjust"),
        "{err:?}"
    );
    assert_eq!(counts(reg, env).await, before);
}

/// A service principal is refused as a non-person, nothing written, even when
/// its membership would grant the capability: the command is a person's undo.
pub async fn a_service_principal_is_refused(reg: &DbRegistry, env: &Env) {
    let entries = [Entry {
        debit: 0,
        credit: 4,
        units: 43,
        dim: 0,
    }];
    let original = post(reg, env, &entries, false, date(OPEN_A), "worker").await;
    let principal = identity::register_service_principal(
        reg,
        env.ctx.principal().id(),
        env.entity_id,
        "reverse-worker",
        &["ledger:read".into(), "ledger:write".into()],
        "vault://kv/test/reverse-worker",
        None,
    )
    .await
    .expect("service principal");
    let worker = authorization::adapters::resolve_worker(
        reg,
        principal.id,
        env.ctx.tenant_id(),
        &authorization::RequestSelection {
            entity_id: Some(env.entity_id),
            book_id: Some(env.book_id),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("worker resolves");
    assert!(matches!(
        worker.principal(),
        authorization::Principal::ServicePrincipal(_)
    ));
    let before = counts(reg, env).await;
    let err = reverse(reg, &worker, &unique("worker"), original, None, None)
        .await
        .expect_err("a service principal cannot reverse");
    assert_eq!(err.code(), "FORBIDDEN", "{err:?}");
    assert_eq!(err.reason(), "person_required", "{err:?}");
    assert_eq!(counts(reg, env).await, before);
}

/// A journal a module posted through the bridge (its command identity is a
/// synthetic one with no `journal.post` receipt) is refused with nothing
/// written, whether or not anything reversed it; the same journal as a person
/// posted it is reversed.
pub async fn a_journal_a_module_posted_is_refused(reg: &DbRegistry, env: &Env) {
    let entries = [
        Entry {
            debit: 1,
            credit: 0,
            units: 55,
            dim: 0,
        },
        Entry {
            debit: 0,
            credit: 4,
            units: 55,
            dim: 0,
        },
    ];
    let person = post(reg, env, &entries, false, date(OPEN_A), "person journal").await;
    let module = Uuid::new_v4();
    let book = env.book_id;
    let s = &env.schema;
    reg.tenant_pool
        .execute_unprepared(&format!(
            "INSERT INTO \"{s}\".book_journals \
               (id, book_id, entity_id, fiscal_period_id, head_seq, accounting_date, \
                description, source_event_id, command_id, reversal_of) \
             SELECT '{module}', book_id, entity_id, fiscal_period_id, \
                    (SELECT head + 1 FROM \"{s}\".book_heads h WHERE h.book_id = j.book_id), accounting_date, \
                    'document issue', public.uuid_generate_v4(), public.uuid_generate_v4(), NULL \
             FROM \"{s}\".book_journals j WHERE id = '{person}'; \
             UPDATE \"{s}\".book_heads SET head = head + 1, last_journal_id = '{module}' \
             WHERE book_id = '{book}'; \
             INSERT INTO \"{s}\".book_journal_lines \
               (id, journal_id, book_id, ordinal, account_id, account_number, accounting_date, \
                debit_amount, credit_amount, currency, functional_debit, functional_credit, \
                functional_currency, dimension_set_id, tax_snapshot, source_event_id) \
             SELECT public.uuid_generate_v4(), '{module}', book_id, ordinal, account_id, account_number, \
                    accounting_date, debit_amount, credit_amount, currency, functional_debit, \
                    functional_credit, functional_currency, dimension_set_id, NULL, \
                    public.uuid_generate_v4() \
             FROM \"{s}\".book_journal_lines WHERE journal_id = '{person}'"
        ))
        .await
        .expect("a module-posted journal");
    let before = counts(reg, env).await;
    let err = reverse(reg, &env.ctx, &unique("module"), module, None, None)
        .await
        .expect_err("a module's journal is not reversed here");
    assert_eq!(err.code(), "FORBIDDEN", "{err:?}");
    assert_eq!(err.reason(), "journal_not_directly_posted", "{err:?}");
    assert_eq!(counts(reg, env).await, before);
    let _ = committed(
        reverse(reg, &env.ctx, &unique("person"), person, None, None)
            .await
            .expect("the person's journal is reversed"),
        "person journal",
    );
}

/// Unknown journals and bad requests are refused before any write.
pub async fn unknown_journals_and_changed_requests_are_refused(reg: &DbRegistry, env: &Env) {
    let before = counts(reg, env).await;
    let err = reverse(reg, &env.ctx, &unique("none"), Uuid::new_v4(), None, None)
        .await
        .expect_err("no such journal");
    assert_eq!(err.code(), "RESOURCE_NOT_FOUND", "{err:?}");
    assert_eq!(counts(reg, env).await, before);

    // The same key with a different request is a conflict, never a second write.
    let entries = [Entry {
        debit: 0,
        credit: 4,
        units: 77,
        dim: 0,
    }];
    let original = post(reg, env, &entries, false, date(OPEN_A), "key reuse").await;
    let key = unique("keyed");
    let _ = committed(
        reverse(reg, &env.ctx, &key, original, Some(date(OPEN_B)), None)
            .await
            .expect("first"),
        "first",
    );
    let settled = counts(reg, env).await;
    let err = reverse(reg, &env.ctx, &key, original, Some(date(OPEN_C)), None)
        .await
        .expect_err("same key, different date");
    assert_eq!(err.code(), "IDEMPOTENCY_CONFLICT", "{err:?}");
    assert_eq!(counts(reg, env).await, settled);
}

/// A refused date can be retried with a new key and another open date.
pub async fn a_refused_date_can_be_retried_with_a_new_key(reg: &DbRegistry, env: &Env) {
    let entries = [Entry {
        debit: 1,
        credit: 4,
        units: 900,
        dim: 2,
    }];
    let original = post(reg, env, &entries, false, date(OPEN_A), "retry").await;
    let before = counts(reg, env).await;
    let err = reverse(
        reg,
        &env.ctx,
        &unique("closed"),
        original,
        Some(date(CLOSED_DATE)),
        None,
    )
    .await
    .expect_err("closed period");
    assert_eq!(err.code(), "PERIOD_CLOSED");
    assert_eq!(counts(reg, env).await, before);
    let ok = reverse(
        reg,
        &env.ctx,
        &unique("open"),
        original,
        Some(date(OPEN_C)),
        None,
    )
    .await
    .expect("another date commits");
    let result = committed(ok, "retry");
    assert_eq!(result["accounting_date"], json!(OPEN_C));
}

/// The ledger balance of every account after post and reversal is zero, read
/// the way a trial balance reads it.
pub async fn post_and_reversal_leave_every_account_at_zero(reg: &DbRegistry, env: &Env) {
    let entries = [
        Entry {
            debit: 0,
            credit: 4,
            units: 1_234_567,
            dim: 3,
        },
        Entry {
            debit: 5,
            credit: 2,
            units: 9_999,
            dim: 1,
        },
    ];
    let start = net_by_account(reg, env).await;
    let original = post(reg, env, &entries, false, date(OPEN_B), "trial balance").await;
    let moved = net_by_account(reg, env).await;
    assert_ne!(start, moved);
    let _ = committed(
        reverse(reg, &env.ctx, &unique("tb"), original, None, None)
            .await
            .expect("reverses"),
        "reversal",
    );
    let end = net_by_account(reg, env).await;
    for (account, net) in &end {
        assert_eq!(
            *net,
            start.get(account).copied().unwrap_or(Decimal::ZERO),
            "every balance is back where it started"
        );
    }
}

/// Net debit minus credit per account number across every posted line.
async fn net_by_account(reg: &DbRegistry, env: &Env) -> BTreeMap<String, Decimal> {
    let rows = json_rows(
        reg,
        &format!(
            "SELECT account_number, SUM(debit_amount - credit_amount)::text AS net \
             FROM \"{}\".book_journal_lines GROUP BY account_number",
            env.schema
        ),
    )
    .await;
    rows.into_iter()
        .map(|r| {
            (
                r["account_number"].as_str().unwrap().to_string(),
                r["net"].as_str().unwrap().parse::<Decimal>().unwrap(),
            )
        })
        .collect()
}
