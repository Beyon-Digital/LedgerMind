//! `payment_runs` and `payment_run_lines` rows, and the queries the reads share
//! with the commands.

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction, QueryResult};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::files::{Format, Method};
use crate::finance::banking::rowutil::{
    opt_str, opt_uuid, req_i32, req_i64, req_str, req_uuid, stmt,
};
use crate::finance::banking::BankingError;
use crate::finance::commands::error::CommandError;
use crate::render::format_money;

/// Most intents the candidates read looks at.
pub const MAX_CANDIDATES: i64 = 500;

/// Approved intents that are in no open run, each with why it cannot be paid by
/// file (`problem`, null when it can). `$1` entity, `$2` comma-separated intent
/// ids (or null for all), `$3` limit. The candidates read shows this and
/// `payments.run.create` obeys it, so the two cannot disagree.
pub const CANDIDATES: &str = concat!(
    r#"
SELECT i.intent_id::text AS intent_id, i.party_id::text AS party_id,
       p.display_name AS party_name, i.book_id::text AS book_id,
       i.currency, i.total::text AS amount, i.value_date::text AS pay_date,
       i.funding_account_id::text AS funding_account_id,
       b.bank_account_id::text AS bank_account_id, b.display_name AS bank_account_name,
       d.account_display AS payee_account,
       a.impact_preview->>'payee_name' AS payee_name,
       COALESCE((a.impact_preview->>'payee_name_differs')::boolean, FALSE) AS payee_name_differs,
       a.expires_at AS approval_expires_at,
       (SELECT string_agg(o.document_number, ', ' ORDER BY o.document_number)
          FROM ap_open_items o
         WHERE i.targets @> jsonb_build_array(
                   jsonb_build_object('open_item_id', o.open_item_id::text))) AS bills,
       CASE
         WHEN a.state <> 'APPROVED' OR a.consumed_command_id IS NOT NULL
              OR a.expires_at <= NOW() THEN 'approval_expired'
         WHEN i.value_date < (NOW() AT TIME ZONE "#,
    crate::finance::clock::zone_sql!("e.accounting_timezone"),
    r#")::date
              THEN 'pay_date_passed'
         WHEN b.bank_account_id IS NULL THEN 'no_bank_account'
         WHEN i.currency <> e.functional_currency THEN 'foreign_currency_not_supported'
         WHEN d.beneficiary_id IS NULL OR d.status <> 'ACTIVE' THEN 'payee_retired'
         WHEN d.current_revision <> i.beneficiary_revision THEN 'payee_changed'
         WHEN s.secret_ref IS NULL THEN 'payee_details_not_in_vault'
         WHEN s.account_display <> d.account_display THEN 'payee_account_mismatch'
         WHEN a.impact_preview->>'payee_name' IS NULL THEN 'payee_name_not_shown'
         WHEN EXISTS (SELECT 1 FROM ap_open_items o
                       WHERE i.targets @> jsonb_build_array(
                                 jsonb_build_object('open_item_id', o.open_item_id::text))
                         AND o.hold_state = 'ON_HOLD') THEN 'bill_on_hold'
         WHEN EXISTS (SELECT 1 FROM jsonb_array_elements(i.targets) t
                       LEFT JOIN ap_open_items o ON o.open_item_id = (t->>'open_item_id')::uuid
                       WHERE o.lifecycle IS DISTINCT FROM 'OPEN'
                          OR o.open_amount < (t->>'amount')::numeric) THEN 'bill_not_open'
         -- Another payment of the bill is in an exported file, and what is owed
         -- does not cover both (`guard::in_file`, for every bill of the intent).
         WHEN EXISTS (SELECT 1 FROM jsonb_array_elements(i.targets) t
                       JOIN ap_open_items o ON o.open_item_id = (t->>'open_item_id')::uuid
                       CROSS JOIN LATERAL (
                           SELECT COALESCE(SUM((u->>'amount')::numeric), 0) AS held
                             FROM payment_intents f
                             CROSS JOIN LATERAL jsonb_array_elements(f.targets) u
                            WHERE f.entity_id = i.entity_id AND f.lifecycle = 'RELEASED_TO_FILE'
                              AND f.targets @> jsonb_build_array(
                                      jsonb_build_object('open_item_id', t->>'open_item_id'))
                              AND u->>'open_item_id' = t->>'open_item_id') x
                       WHERE o.open_amount - x.held < (t->>'amount')::numeric)
              THEN 'bill_already_being_paid'
       END AS problem
FROM payment_intents i
JOIN legal_entity_profile e ON e.entity_id = i.entity_id
JOIN parties p ON p.party_id = i.party_id
LEFT JOIN approvals a ON a.approval_id = i.approval_id
LEFT JOIN beneficiary_details d ON d.beneficiary_id = i.beneficiary_id
LEFT JOIN bank_detail_secrets s ON s.secret_ref = d.secret_ref AND s.entity_id = i.entity_id
     AND s.retired_at IS NULL
LEFT JOIN LATERAL (
    SELECT x.bank_account_id, x.display_name FROM bank_accounts x
     WHERE x.entity_id = i.entity_id AND x.status = 'ACTIVE' AND x.currency = i.currency
       AND i.funding_account_id = CASE WHEN x.posting_role = 'CLEARING'
               THEN COALESCE(x.clearing_account_id, x.ledger_account_id)
               ELSE COALESCE(x.ledger_account_id, x.clearing_account_id) END
     ORDER BY x.opened_at, x.bank_account_id LIMIT 1) b ON TRUE
WHERE i.entity_id = $1::uuid AND i.lifecycle = 'APPROVED' AND i.connector = 'LIVE'
  AND ($2::text IS NULL OR i.intent_id = ANY(string_to_array($2::text, ',')::uuid[]))
  AND NOT EXISTS (SELECT 1 FROM payment_run_lines l
                   WHERE l.intent_id = i.intent_id AND l.state IN ('INCLUDED','IN_FILE','PAID'))
ORDER BY i.value_date, i.intent_id
LIMIT $3
"#
);
pub const CANDIDATES_ORDER: &str = "pay_date, party_name, intent_id";

/// The runs. `$1` entity, `$2` status (or null), `$3` one run (or null).
pub const RUNS: &str = r#"
SELECT r.run_id::text AS run_id, r.status, r.format, r.pay_date::text AS pay_date,
       r.currency, r.line_count, r.control_total::text AS control_total,
       r.bank_account_id::text AS bank_account_id, b.display_name AS bank_account_name,
       (b.secret_ref IS NOT NULL) AS bank_details_stored,
       r.book_id::text AS book_id, r.file_name, r.file_sha256::text AS file_sha256,
       r.created_by_id::text AS created_by_id, r.created_at,
       r.exported_by_id::text AS exported_by_id, r.exported_at, r.ended_at, r.row_version,
       (SELECT COUNT(*) FROM payment_run_lines l
         WHERE l.run_id = r.run_id AND l.state = 'PAID') AS paid_count,
       (SELECT COUNT(*) FROM payment_run_lines l
         WHERE l.run_id = r.run_id AND l.state = 'RETURNED') AS returned_count
FROM payment_runs r
JOIN bank_accounts b ON b.bank_account_id = r.bank_account_id
WHERE r.entity_id = $1::uuid AND r.purpose = 'BILLS'
  AND ($2::text IS NULL OR r.status = $2::text)
  AND ($3::text IS NULL OR r.run_id = $3::uuid)
ORDER BY r.created_at DESC, r.run_id
LIMIT 200
"#;
pub const RUNS_ORDER: &str = "created_at DESC, run_id";

/// Payments in an exported file that no statement line has confirmed, oldest
/// pay date first. `$1` entity, `$2` bank account or null, `$3`/`$4` cursor,
/// `$5` limit.
pub const WAITING: &str = r#"
SELECT l.line_id::text AS payment_run_line_id, l.run_id::text AS run_id,
       l.intent_id::text AS intent_id, l.party_id::text AS party_id,
       p.display_name AS party_name, l.amount::text AS amount, r.currency,
       r.pay_date::text AS pay_date, r.exported_at, l.payment_reference,
       r.book_id::text AS book_id, r.bank_account_id::text AS bank_account_id,
       b.display_name AS bank_account_name,
       (SELECT string_agg(o.document_number, ', ' ORDER BY o.document_number)
          FROM ap_open_items o
         WHERE i.targets @> jsonb_build_array(
                   jsonb_build_object('open_item_id', o.open_item_id::text))) AS bills,
       l.row_version
FROM payment_run_lines l
JOIN payment_runs r ON r.run_id = l.run_id
JOIN payment_intents i ON i.intent_id = l.intent_id
JOIN bank_accounts b ON b.bank_account_id = r.bank_account_id
JOIN parties p ON p.party_id = l.party_id
WHERE l.entity_id = $1::uuid AND l.state = 'IN_FILE' AND r.purpose = 'BILLS'
  AND ($2::text IS NULL OR r.bank_account_id = $2::uuid)
  AND ($3::text IS NULL OR (r.pay_date, l.line_id) > ($3::date, $4::uuid))
ORDER BY r.pay_date, l.line_id
LIMIT $5
"#;
pub const WAITING_ORDER: &str = "pay_date, payment_run_line_id";

/// A run's lines. `$1` entity, `$2` run. Once exported, a line shows the payee
/// its file states, whatever the payee has become since.
pub const LINES: &str = r#"
SELECT l.line_id::text AS line_id, l.intent_id::text AS intent_id,
       l.party_id::text AS party_id, p.display_name AS party_name,
       COALESCE(s.account_display, d.account_display) AS payee_account,
       COALESCE(l.payee_name, a.impact_preview->>'payee_name') AS payee_name,
       COALESCE((a.impact_preview->>'payee_name_differs')::boolean, FALSE) AS payee_name_differs,
       l.amount::text AS amount, l.method,
       l.payment_reference, l.state, l.return_reason,
       l.payment_id::text AS payment_id, l.bank_line_id::text AS bank_line_id,
       (SELECT string_agg(o.document_number, ', ' ORDER BY o.document_number)
          FROM ap_open_items o
         WHERE i.targets @> jsonb_build_array(
                   jsonb_build_object('open_item_id', o.open_item_id::text))) AS bills,
       l.row_version
FROM payment_run_lines l
JOIN payment_intents i ON i.intent_id = l.intent_id
JOIN parties p ON p.party_id = l.party_id
LEFT JOIN approvals a ON a.approval_id = i.approval_id
LEFT JOIN beneficiary_details d ON d.beneficiary_id = i.beneficiary_id
LEFT JOIN bank_detail_secrets s ON s.secret_ref = l.payee_secret_ref AND s.entity_id = l.entity_id
WHERE l.entity_id = $1::uuid AND l.run_id = $2::uuid
"#;
pub const LINES_ORDER: &str = "party_name, line_id";

/// A run, as the commands need it.
#[derive(Debug, Clone)]
pub struct Run {
    pub run_id: Uuid,
    pub book_id: Uuid,
    pub bank_account_id: Uuid,
    pub currency: String,
    pub pay_date: NaiveDate,
    pub format: Format,
    pub status: String,
    /// It pays employees, not bills.
    pub salary: bool,
    pub line_count: i32,
    pub control_total: Decimal,
    pub payer_name: Option<String>,
    pub payer_secret_ref: Option<String>,
    pub writer_version: Option<i32>,
    pub message_id: Option<String>,
    pub file_created_at: Option<DateTime<Utc>>,
    pub file_name: Option<String>,
    pub file_sha256: Option<String>,
    pub row_version: i64,
}

#[derive(Debug, Clone)]
pub struct Line {
    pub line_id: Uuid,
    pub run_id: Uuid,
    /// The approved payment it makes; `None` for a salary.
    pub intent_id: Option<Uuid>,
    /// The employee it pays, and with which bank details.
    pub employee_id: Option<Uuid>,
    pub beneficiary_id: Option<Uuid>,
    pub beneficiary_revision: Option<i64>,
    pub party_id: Uuid,
    pub amount: Decimal,
    pub method: Method,
    pub payment_reference: String,
    pub state: String,
    pub payee_name: Option<String>,
    pub payee_secret_ref: Option<String>,
    pub remittance: Option<String>,
}

fn bad(what: &str) -> CommandError {
    CommandError::dependency(format!("{what}_decode"))
}

fn decimal(row: &QueryResult, column: &str) -> Result<Decimal, CommandError> {
    req_str(row, column)?.parse().map_err(|_| bad(column))
}

fn id(row: &QueryResult, column: &str) -> Result<Uuid, CommandError> {
    Ok(req_uuid(opt_str(row, column)?, column)?)
}

const RUN_COLUMNS: &str = "run_id::text, book_id::text, bank_account_id::text, currency, \
     pay_date::text, format, status, line_count::text, control_total::text, payer_name, \
     payer_secret_ref, writer_version, message_id, file_created_at, file_name, \
     file_sha256::text, row_version::text, purpose";

/// A run of this workspace; `lock` takes its row lock.
pub async fn run(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    run_id: Uuid,
    lock: bool,
) -> Result<Run, CommandError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {RUN_COLUMNS} FROM payment_runs \
                 WHERE entity_id = $1::uuid AND run_id = $2::uuid{}",
                if lock { " FOR UPDATE" } else { "" }
            ),
            vec![entity_id.to_string().into(), run_id.to_string().into()],
        ))
        .await
        .map_err(CommandError::storage)?
        .ok_or_else(|| CommandError::not_found("payment_runs", run_id))?;
    Ok(Run {
        run_id: id(&row, "run_id")?,
        book_id: id(&row, "book_id")?,
        bank_account_id: id(&row, "bank_account_id")?,
        currency: req_str(&row, "currency")?,
        pay_date: req_str(&row, "pay_date")?
            .parse()
            .map_err(|_| bad("pay_date"))?,
        format: Format::parse(&req_str(&row, "format")?).ok_or_else(|| bad("format"))?,
        status: req_str(&row, "status")?,
        salary: req_str(&row, "purpose")? == "SALARY",
        line_count: req_i32(&row, "line_count")?,
        control_total: decimal(&row, "control_total")?,
        payer_name: opt_str(&row, "payer_name")?,
        payer_secret_ref: opt_str(&row, "payer_secret_ref")?,
        writer_version: row
            .try_get("", "writer_version")
            .map_err(CommandError::storage)?,
        message_id: opt_str(&row, "message_id")?,
        file_created_at: row
            .try_get("", "file_created_at")
            .map_err(CommandError::storage)?,
        file_name: opt_str(&row, "file_name")?,
        file_sha256: opt_str(&row, "file_sha256")?,
        row_version: req_i64(&row, "row_version")?,
    })
}

const LINE_COLUMNS: &str = "line_id::text, run_id::text, intent_id::text, party_id::text, \
     employee_id::text, beneficiary_id::text, beneficiary_revision, amount::text, method, payment_reference, state, payee_name, payee_secret_ref, remittance";

fn line_of(row: &QueryResult) -> Result<Line, CommandError> {
    Ok(Line {
        line_id: id(row, "line_id")?,
        run_id: id(row, "run_id")?,
        intent_id: opt_uuid(opt_str(row, "intent_id")?, "intent_id")?,
        employee_id: opt_uuid(opt_str(row, "employee_id")?, "employee_id")?,
        beneficiary_id: opt_uuid(opt_str(row, "beneficiary_id")?, "beneficiary_id")?,
        beneficiary_revision: row
            .try_get("", "beneficiary_revision")
            .map_err(CommandError::storage)?,
        party_id: id(row, "party_id")?,
        amount: decimal(row, "amount")?,
        method: Method::parse(&req_str(row, "method")?).ok_or_else(|| bad("method"))?,
        payment_reference: req_str(row, "payment_reference")?,
        state: req_str(row, "state")?,
        payee_name: opt_str(row, "payee_name")?,
        payee_secret_ref: opt_str(row, "payee_secret_ref")?,
        remittance: opt_str(row, "remittance")?,
    })
}

/// A run's lines in one state, by intent id: the order their locks are taken.
pub async fn lines_in(
    tx: &DatabaseTransaction,
    run_id: Uuid,
    states: &[&str],
) -> Result<Vec<Line>, CommandError> {
    tx.query_all(stmt(
        &format!(
            "SELECT {LINE_COLUMNS} FROM payment_run_lines WHERE run_id = $1::uuid \
               AND state = ANY(string_to_array($2, ',')) ORDER BY intent_id, line_id"
        ),
        vec![run_id.to_string().into(), states.join(",").into()],
    ))
    .await
    .map_err(CommandError::storage)?
    .iter()
    .map(line_of)
    .collect()
}

pub async fn line(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    line_id: Uuid,
) -> Result<Line, CommandError> {
    let row = tx
        .query_one(stmt(
            &format!(
                "SELECT {LINE_COLUMNS} FROM payment_run_lines \
                 WHERE entity_id = $1::uuid AND line_id = $2::uuid"
            ),
            vec![entity_id.to_string().into(), line_id.to_string().into()],
        ))
        .await
        .map_err(CommandError::storage)?
        .ok_or_else(|| CommandError::not_found("payment_run_lines", line_id))?;
    line_of(&row)
}

/// Rows of one of the queries above as JSON, for a command's result.
pub async fn json_rows(
    tx: &DatabaseTransaction,
    sql: &str,
    order: &str,
    params: Vec<sea_orm::Value>,
) -> Result<Vec<Value>, CommandError> {
    tx.query_all(stmt(
        &format!("SELECT to_jsonb(t)::text AS j FROM ({sql}) t ORDER BY {order}"),
        params,
    ))
    .await
    .map_err(CommandError::storage)?
    .iter()
    .map(|row| {
        serde_json::from_str(&req_str(row, "j").map_err(BankingError::into_command)?)
            .map_err(|_| bad("row"))
    })
    .collect()
}

/// A run as `payments/get_run` shows it: the run, its lines and the total per
/// vendor of the lines still in it.
pub async fn shown(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    run_id: Uuid,
) -> Result<Value, CommandError> {
    let entity = sea_orm::Value::from(entity_id.to_string());
    let one = sea_orm::Value::from(run_id.to_string());
    let mut run = json_rows(
        tx,
        RUNS,
        RUNS_ORDER,
        vec![entity.clone(), Option::<String>::None.into(), one.clone()],
    )
    .await?
    .pop()
    .ok_or_else(|| CommandError::not_found("payment_runs", run_id))?;
    let lines = json_rows(tx, LINES, LINES_ORDER, vec![entity, one]).await?;
    let live = lines
        .iter()
        .filter(|l| !matches!(l["state"].as_str(), Some("REMOVED" | "CANCELLED")));
    run["vendors"] = json!(vendor_totals(live)?);
    run["lines"] = json!(lines);
    Ok(run)
}

/// Exact totals per vendor, in the order the vendors first appear.
pub fn vendor_totals<'a>(
    rows: impl Iterator<Item = &'a Value>,
) -> Result<Vec<Value>, CommandError> {
    let mut out: Vec<(String, Value, Decimal, usize)> = Vec::new();
    for row in rows {
        let party = row["party_id"].as_str().unwrap_or_default().to_string();
        let amount: Decimal = row["amount"]
            .as_str()
            .and_then(|a| a.parse().ok())
            .ok_or_else(|| bad("amount"))?;
        match out.iter_mut().find(|(id, ..)| *id == party) {
            Some((_, _, total, count)) => {
                *total += amount;
                *count += 1;
            }
            None => out.push((party, row["party_name"].clone(), amount, 1)),
        }
    }
    Ok(out
        .into_iter()
        .map(|(party, name, total, count)| {
            json!({"party_id": party, "party_name": name,
                   "total": format_money(&total), "count": count})
        })
        .collect())
}

/// Group candidates by pay date, bank account and currency. A group's count and
/// totals cover the intents that can be paid; the others are listed with why.
pub fn grouped(candidates: Vec<Value>) -> Result<Vec<Value>, CommandError> {
    const KEYS: [&str; 5] = [
        "pay_date",
        "bank_account_id",
        "bank_account_name",
        "currency",
        "book_id",
    ];
    let mut groups: Vec<(Vec<Value>, Vec<Value>)> = Vec::new();
    for item in candidates {
        let key: Vec<Value> = KEYS.iter().map(|k| item[*k].clone()).collect();
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, items)) => items.push(item),
            None => groups.push((key, vec![item])),
        }
    }
    groups
        .into_iter()
        .map(|(key, items)| {
            let ready = || items.iter().filter(|i| i["problem"].is_null());
            let vendors = vendor_totals(ready())?;
            let mut total = Decimal::ZERO;
            for item in ready() {
                let amount = item["amount"].as_str().and_then(|a| a.parse().ok());
                total += amount.unwrap_or(Decimal::ZERO);
            }
            let mut group: Map<String, Value> =
                KEYS.iter().map(|k| k.to_string()).zip(key).collect();
            group.insert("count".into(), json!(ready().count()));
            group.insert("total".into(), json!(format_money(&total)));
            group.insert("vendors".into(), json!(vendors));
            group.insert("intents".into(), json!(items));
            Ok(Value::Object(group))
        })
        .collect()
}
