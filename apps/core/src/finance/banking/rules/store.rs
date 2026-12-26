//! `bank_rules` rows, and the bank lines a rule is tried on.

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction, QueryResult};
use serde_json::Value;
use uuid::Uuid;

use super::super::error::BankingError;
use super::super::rowutil::{opt_str, opt_uuid, req_i32, req_i64, req_str, req_uuid, stmt};
use super::matcher::{LineFacts, Matcher};
use super::types::{Direction, RuleDraft, RuleRow, TextOp};
use crate::finance::commands::uow::Invocation;
use crate::finance::reconciliation::service::categorized::OP_CATEGORIZE;

/// Prefix of the idempotency key a rule gives `banking.line.categorize`; the
/// third `:`-separated part is the rule's id.
pub const KEY_PREFIX: &str = "bank-rule:";

const COLUMNS: &str = "rule_id::text, name, status, paused, priority::text, direction, text_op, \
     text_value, amount_min::text, amount_max::text, bank_account_id::text, account_id::text, \
     tax_code, catalog_item_id::text, hsn_sac, party_id::text, memo, auto_apply, auto_apply_set_by::text, created_at, \
     row_version::text";

/// How many lines of an import bank rules posted by themselves, as a SQL
/// expression over an import's id and entity. Read from the categorisation
/// receipts, which is where a rule's work is recorded.
pub fn posted_by_rules_sql(import_id: &str, entity_id: &str) -> String {
    format!(
        "(SELECT COUNT(DISTINCT l.bank_line_id) FROM command_receipts c \
            JOIN bank_statement_lines l \
              ON l.bank_line_id = (c.result->>'bank_line_id')::uuid \
           WHERE c.operation = '{OP_CATEGORIZE}' AND c.state = 'SUCCEEDED' \
             AND c.entity_id = {entity_id} AND l.import_id = {import_id} \
             AND c.idempotency_key LIKE '{KEY_PREFIX}a:%' \
             AND c.result->>'deduplicated' = 'false')"
    )
}

/// The rules as the screens show them. `$1` entity, `$2` status (or null),
/// `$3` one rule (or null). `applied_count` is how many lines the rule has
/// categorised, read from the categorisation receipts.
pub fn list_sql() -> String {
    format!(
        r#"
SELECT r.rule_id::text AS rule_id, r.name, r.status, r.paused, r.priority, r.direction,
       r.text_op, r.text_value, r.amount_min::text AS amount_min,
       r.amount_max::text AS amount_max, r.bank_account_id::text AS bank_account_id,
       b.display_name AS bank_account_name, r.account_id::text AS account_id,
       a.account_number, a.account_name, r.tax_code,
       r.catalog_item_id::text AS catalog_item_id, i.label AS catalog_item_label, r.hsn_sac,
       r.party_id::text AS party_id,
       p.display_name AS party_name, r.memo, r.auto_apply,
       r.auto_apply_set_by::text AS auto_apply_set_by_id, r.auto_apply_set_at,
       r.created_by_kind, r.created_by_id::text AS created_by_id, r.created_at,
       r.updated_by_id::text AS updated_by_id, r.updated_at,
       r.archived_by_id::text AS archived_by_id, r.archived_at, r.row_version,
       COALESCE(u.applied, 0) AS applied_count
FROM bank_rules r
JOIN chart_of_accounts a ON a.id = r.account_id
LEFT JOIN bank_accounts b ON b.bank_account_id = r.bank_account_id
LEFT JOIN parties p ON p.party_id = r.party_id
LEFT JOIN catalog_items i ON i.catalog_item_id = r.catalog_item_id
LEFT JOIN (SELECT split_part(c.idempotency_key, ':', 3) AS rule_id, COUNT(*) AS applied
             FROM command_receipts c
            WHERE c.operation = '{OP_CATEGORIZE}' AND c.entity_id = $1::uuid
              AND c.state = 'SUCCEEDED' AND c.idempotency_key LIKE '{KEY_PREFIX}%'
              AND c.result->>'deduplicated' = 'false'
            GROUP BY 1) u ON u.rule_id = r.rule_id::text
WHERE r.entity_id = $1::uuid
  AND ($2::text IS NULL OR r.status = $2::text)
  AND ($3::text IS NULL OR r.rule_id = $3::uuid)
"#
    )
}

pub const LIST_ORDER: &str = "status, priority, created_at, rule_id";

fn decimal(row: &QueryResult, column: &str) -> Result<Option<Decimal>, BankingError> {
    opt_str(row, column)?
        .map(|text| {
            text.parse()
                .map_err(|_| BankingError::dependency(format!("{column}_decode")))
        })
        .transpose()
}

fn rule_of(row: &QueryResult) -> Result<RuleRow, BankingError> {
    let bad = |what: &str| BankingError::dependency(format!("{what}_decode"));
    let priority = req_i32(row, "priority")?;
    Ok(RuleRow {
        rule_id: req_uuid(opt_str(row, "rule_id")?, "rule_id")?,
        active: req_str(row, "status")? == "ACTIVE",
        paused: row.try_get("", "paused").map_err(BankingError::storage)?,
        priority,
        created_at: row
            .try_get::<DateTime<Utc>>("", "created_at")
            .map_err(BankingError::storage)?,
        auto_apply_set_by: opt_uuid(opt_str(row, "auto_apply_set_by")?, "auto_apply_set_by")?,
        row_version: req_i64(row, "row_version")?,
        draft: RuleDraft {
            name: req_str(row, "name")?,
            direction: Direction::parse(&req_str(row, "direction")?)
                .ok_or_else(|| bad("direction"))?,
            text_op: TextOp::parse(&req_str(row, "text_op")?).ok_or_else(|| bad("text_op"))?,
            text_value: req_str(row, "text_value")?,
            amount_min: decimal(row, "amount_min")?,
            amount_max: decimal(row, "amount_max")?,
            bank_account_id: opt_uuid(opt_str(row, "bank_account_id")?, "bank_account_id")?,
            account_id: req_uuid(opt_str(row, "account_id")?, "account_id")?,
            tax_code: opt_str(row, "tax_code")?,
            catalog_item_id: opt_uuid(opt_str(row, "catalog_item_id")?, "catalog_item_id")?,
            hsn_sac: opt_str(row, "hsn_sac")?,
            party_id: opt_uuid(opt_str(row, "party_id")?, "party_id")?,
            memo: opt_str(row, "memo")?,
            priority: Some(priority),
            auto_apply: row
                .try_get("", "auto_apply")
                .map_err(BankingError::storage)?,
        },
    })
}

/// One writer of a workspace's rules at a time, so the cap, the default
/// priority and a reorder all see a settled list.
pub async fn lock_rules(tx: &DatabaseTransaction, entity_id: Uuid) -> Result<(), BankingError> {
    tx.execute(stmt(
        "SELECT pg_advisory_xact_lock(hashtextextended('bank_rules:' || $1, 0))",
        vec![entity_id.to_string().into()],
    ))
    .await
    .map_err(BankingError::storage)?;
    Ok(())
}

/// The workspace's active rules in priority order.
pub async fn active_rules(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
) -> Result<Vec<RuleRow>, BankingError> {
    tx.query_all(stmt(
        &format!(
            "SELECT {COLUMNS} FROM bank_rules \
             WHERE entity_id = $1::uuid AND status = 'ACTIVE' \
             ORDER BY priority, created_at, rule_id"
        ),
        vec![entity_id.to_string().into()],
    ))
    .await
    .map_err(BankingError::storage)?
    .iter()
    .map(rule_of)
    .collect()
}

pub async fn get(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    rule_id: Uuid,
) -> Result<Option<RuleRow>, BankingError> {
    tx.query_one(stmt(
        &format!(
            "SELECT {COLUMNS} FROM bank_rules WHERE entity_id = $1::uuid AND rule_id = $2::uuid"
        ),
        vec![entity_id.to_string().into(), rule_id.to_string().into()],
    ))
    .await
    .map_err(BankingError::storage)?
    .map(|row| rule_of(&row))
    .transpose()
}

/// One rule in the shape [`list_sql`] gives.
pub async fn shown(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    rule_id: Uuid,
) -> Result<Value, BankingError> {
    let row = tx
        .query_one(stmt(
            &format!("SELECT to_jsonb(t)::text AS j FROM ({}) t", list_sql()),
            vec![
                entity_id.to_string().into(),
                Option::<String>::None.into(),
                rule_id.to_string().into(),
            ],
        ))
        .await
        .map_err(BankingError::storage)?
        .ok_or_else(|| BankingError::not_found("bank_rules", rule_id))?;
    serde_json::from_str(&req_str(&row, "j")?).map_err(|_| BankingError::dependency("rule_decode"))
}

/// Everything a rule points at exists here and is in use (requirement 1.4).
pub async fn check_references(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    draft: &RuleDraft,
) -> Result<(), BankingError> {
    let row = tx
        .query_one(stmt(
            "SELECT \
               EXISTS (SELECT 1 FROM chart_of_accounts WHERE id = $2::uuid AND is_active) AS account, \
               ($3::text IS NULL OR EXISTS (SELECT 1 FROM parties \
                  WHERE party_id = $3::uuid AND entity_id = $1::uuid AND status = 'ACTIVE')) AS party, \
               ($4::text IS NULL OR EXISTS (SELECT 1 FROM tax_codes \
                  WHERE code = $4::text AND is_active)) AS tax_code, \
               ($5::text IS NULL OR EXISTS (SELECT 1 FROM bank_accounts \
                  WHERE bank_account_id = $5::uuid AND entity_id = $1::uuid \
                    AND status = 'ACTIVE')) AS bank_account, \
               NOT EXISTS (SELECT 1 FROM bank_accounts \
                  WHERE bank_account_id = $5::uuid AND entity_id = $1::uuid \
                    AND $2::uuid IN (ledger_account_id, clearing_account_id)) AS not_the_bank, \
               ($6::text IS NULL OR EXISTS (SELECT 1 FROM catalog_items \
                  WHERE catalog_item_id = $6::uuid AND entity_id = $1::uuid \
                    AND status = 'ACTIVE')) AS item",
            vec![
                entity_id.to_string().into(),
                draft.account_id.to_string().into(),
                draft.party_id.map(|u| u.to_string()).into(),
                draft.tax_code.clone().into(),
                draft.bank_account_id.map(|u| u.to_string()).into(),
                draft.catalog_item_id.map(|u| u.to_string()).into(),
            ],
        ))
        .await
        .map_err(BankingError::storage)?
        .ok_or_else(|| BankingError::dependency("rule_reference_check"))?;
    for (column, reason) in [
        ("account", "account_not_active"),
        ("party", "contact_not_active"),
        ("tax_code", "tax_code_not_active"),
        ("bank_account", "bank_account_not_active"),
        ("item", "item_not_active"),
        ("not_the_bank", "account_is_the_bank_account"),
    ] {
        if !row
            .try_get::<bool>("", column)
            .map_err(BankingError::storage)?
        {
            return Err(BankingError::forbidden(reason));
        }
    }
    Ok(())
}

fn name_taken(e: sea_orm::DbErr) -> BankingError {
    if e.to_string().contains("uq_bank_rules_active_name") {
        BankingError::forbidden("rule_name_taken")
    } else {
        BankingError::storage(e)
    }
}

fn draft_values(draft: &RuleDraft, priority: i32) -> Vec<sea_orm::Value> {
    vec![
        draft.name.clone().into(),
        priority.into(),
        draft.direction.as_str().into(),
        draft.text_op.as_str().into(),
        draft.text_value.clone().into(),
        draft.amount_min.map(|d| d.to_string()).into(),
        draft.amount_max.map(|d| d.to_string()).into(),
        draft.bank_account_id.map(|u| u.to_string()).into(),
        draft.account_id.to_string().into(),
        draft.tax_code.clone().into(),
        draft.party_id.map(|u| u.to_string()).into(),
        draft.memo.clone().into(),
        draft.auto_apply.into(),
    ]
}

fn purchase_values(draft: &RuleDraft) -> [sea_orm::Value; 2] {
    [
        draft.catalog_item_id.map(|u| u.to_string()).into(),
        draft.hsn_sac.clone().into(),
    ]
}

fn actor(inv: &Invocation) -> [sea_orm::Value; 3] {
    let principal = inv.context.principal();
    [
        inv.command_id.to_string().into(),
        principal.kind_str().into(),
        principal.id().to_string().into(),
    ]
}

pub async fn insert(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    rule_id: Uuid,
    draft: &RuleDraft,
    priority: i32,
) -> Result<(), BankingError> {
    let mut values = draft_values(draft, priority);
    values.extend(actor(inv));
    values.push(rule_id.to_string().into());
    values.push(inv.envelope.entity_id.to_string().into());
    values.extend(purchase_values(draft));
    tx.execute(stmt(
        "INSERT INTO bank_rules \
         (name, priority, direction, text_op, text_value, amount_min, amount_max, \
          bank_account_id, account_id, tax_code, party_id, memo, auto_apply, \
          created_command_id, created_by_kind, created_by_id, \
          updated_command_id, updated_by_kind, updated_by_id, \
          auto_apply_set_by, auto_apply_set_at, rule_id, entity_id, catalog_item_id, hsn_sac) \
         VALUES ($1, $2, $3, $4, $5, $6::numeric, $7::numeric, $8::uuid, $9::uuid, $10, \
                 $11::uuid, $12, $13, $14::uuid, $15, $16::uuid, $14::uuid, $15, $16::uuid, \
                 CASE WHEN $13 THEN $16::uuid END, CASE WHEN $13 THEN NOW() END, \
                 $17::uuid, $18::uuid, $19::uuid, $20)",
        values,
    ))
    .await
    .map_err(name_taken)?;
    Ok(())
}

/// Replace what a rule says, at the version the caller read. While auto-apply
/// is on, whoever saves the rule becomes the person it posts as: nothing posts
/// in the name of someone who never saw what the rule now says.
pub async fn update(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    rule_id: Uuid,
    draft: &RuleDraft,
    priority: i32,
    expected_version: i64,
) -> Result<(), BankingError> {
    let mut values = draft_values(draft, priority);
    values.extend(actor(inv));
    values.push(rule_id.to_string().into());
    values.push(inv.envelope.entity_id.to_string().into());
    values.push(expected_version.into());
    values.extend(purchase_values(draft));
    let done = tx
        .execute(stmt(
            "UPDATE bank_rules SET catalog_item_id = $20::uuid, hsn_sac = $21, \
               name = $1, priority = $2, direction = $3, text_op = $4, text_value = $5, \
               amount_min = $6::numeric, amount_max = $7::numeric, bank_account_id = $8::uuid, \
               account_id = $9::uuid, tax_code = $10, party_id = $11::uuid, memo = $12, \
               auto_apply = $13, \
               auto_apply_set_by = CASE WHEN $13 THEN $16::uuid END, \
               auto_apply_set_at = CASE WHEN $13 THEN NOW() END, \
               updated_command_id = $14::uuid, updated_by_kind = $15, \
               updated_by_id = $16::uuid, updated_at = NOW(), row_version = row_version + 1 \
             WHERE rule_id = $17::uuid AND entity_id = $18::uuid AND status = 'ACTIVE' \
               AND row_version = $19",
            values,
        ))
        .await
        .map_err(name_taken)?;
    if done.rows_affected() == 0 {
        return Err(BankingError::version_conflict("bank_rules", rule_id));
    }
    Ok(())
}

pub async fn archive(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    rule_id: Uuid,
    expected_version: i64,
) -> Result<(), BankingError> {
    let [command, kind, id] = actor(inv);
    let done = tx
        .execute(stmt(
            "UPDATE bank_rules SET status = 'ARCHIVED', archived_command_id = $1::uuid, \
               archived_by_kind = $2, archived_by_id = $3::uuid, archived_at = NOW(), \
               auto_apply = FALSE, auto_apply_set_by = NULL, auto_apply_set_at = NULL, \
               row_version = row_version + 1 \
             WHERE rule_id = $4::uuid AND entity_id = $5::uuid AND status = 'ACTIVE' \
               AND row_version = $6",
            vec![
                command,
                kind,
                id,
                rule_id.to_string().into(),
                inv.envelope.entity_id.to_string().into(),
                expected_version.into(),
            ],
        ))
        .await
        .map_err(BankingError::storage)?;
    if done.rows_affected() == 0 {
        return Err(BankingError::version_conflict("bank_rules", rule_id));
    }
    Ok(())
}

/// Switch a rule off or on. Switching on a rule that posts by itself makes the
/// person who does so the one it posts as, exactly like saving it.
pub async fn set_paused(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    rule_id: Uuid,
    paused: bool,
    expected_version: i64,
) -> Result<(), BankingError> {
    let [command, kind, id] = actor(inv);
    let done = tx
        .execute(stmt(
            "UPDATE bank_rules SET paused = $4, updated_command_id = $1::uuid, \
               updated_by_kind = $2, updated_by_id = $3::uuid, updated_at = NOW(), \
               auto_apply_set_by = CASE WHEN auto_apply AND NOT $4 THEN $3::uuid \
                                        ELSE auto_apply_set_by END, \
               auto_apply_set_at = CASE WHEN auto_apply AND NOT $4 THEN NOW() \
                                        ELSE auto_apply_set_at END, \
               row_version = row_version + 1 \
             WHERE rule_id = $5::uuid AND entity_id = $6::uuid AND status = 'ACTIVE' \
               AND row_version = $7",
            vec![
                command,
                kind,
                id,
                paused.into(),
                rule_id.to_string().into(),
                inv.envelope.entity_id.to_string().into(),
                expected_version.into(),
            ],
        ))
        .await
        .map_err(BankingError::storage)?;
    if done.rows_affected() == 0 {
        return Err(BankingError::version_conflict("bank_rules", rule_id));
    }
    Ok(())
}

pub async fn set_priority(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    rule_id: Uuid,
    priority: i32,
) -> Result<(), BankingError> {
    let [command, kind, id] = actor(inv);
    tx.execute(stmt(
        "UPDATE bank_rules SET priority = $4, updated_command_id = $1::uuid, \
           updated_by_kind = $2, updated_by_id = $3::uuid, updated_at = NOW(), \
           row_version = row_version + 1 \
         WHERE rule_id = $5::uuid AND entity_id = $6::uuid AND status = 'ACTIVE'",
        vec![
            command,
            kind,
            id,
            priority.into(),
            rule_id.to_string().into(),
            inv.envelope.entity_id.to_string().into(),
        ],
    ))
    .await
    .map_err(BankingError::storage)?;
    Ok(())
}

/// A bank line as the apply path needs it.
#[derive(Debug, Clone)]
pub struct Line {
    pub bank_line_id: Uuid,
    pub recon_status: String,
    pub row_version: i64,
    pub description: Option<String>,
    pub payee: Option<String>,
    pub facts: LineFacts,
}

const LINE_COLUMNS: &str = "bank_line_id::text, recon_status, row_version::text, \
     bank_account_id::text, direction, amount::text, description, payee";

fn line_of(row: &QueryResult) -> Result<Line, BankingError> {
    let description = opt_str(row, "description")?;
    let payee = opt_str(row, "payee")?;
    let direction = match req_str(row, "direction")?.as_str() {
        "CREDIT" => Direction::In,
        _ => Direction::Out,
    };
    let amount = decimal(row, "amount")?.ok_or_else(|| BankingError::dependency("amount"))?;
    Ok(Line {
        bank_line_id: req_uuid(opt_str(row, "bank_line_id")?, "bank_line_id")?,
        recon_status: req_str(row, "recon_status")?,
        row_version: req_i64(row, "row_version")?,
        facts: LineFacts::new(
            req_uuid(opt_str(row, "bank_account_id")?, "bank_account_id")?,
            direction,
            amount,
            description.as_deref(),
            payee.as_deref(),
        ),
        description,
        payee,
    })
}

/// The named lines of this workspace. A line of another workspace is not
/// among them, exactly like one that does not exist.
pub async fn lines_by_id(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    ids: &[Uuid],
) -> Result<Vec<Line>, BankingError> {
    let ids = ids
        .iter()
        .map(Uuid::to_string)
        .collect::<Vec<_>>()
        .join(",");
    tx.query_all(stmt(
        &format!(
            "SELECT {LINE_COLUMNS} FROM bank_statement_lines WHERE entity_id = $1::uuid \
               AND bank_line_id = ANY(string_to_array($2, ',')::uuid[])"
        ),
        vec![entity_id.to_string().into(), ids.into()],
    ))
    .await
    .map_err(BankingError::storage)?
    .iter()
    .map(line_of)
    .collect()
}

/// The lines an import committed that still await review, in statement order.
pub async fn import_lines(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    import_id: Uuid,
) -> Result<Vec<Line>, BankingError> {
    tx.query_all(stmt(
        &format!(
            "SELECT {LINE_COLUMNS} FROM bank_statement_lines WHERE entity_id = $1::uuid \
               AND import_id = $2::uuid AND recon_status = 'QUEUED' \
             ORDER BY booking_date, bank_line_id"
        ),
        vec![entity_id.to_string().into(), import_id.to_string().into()],
    ))
    .await
    .map_err(BankingError::storage)?
    .iter()
    .map(line_of)
    .collect()
}

/// Put `rule_suggestion` on review-queue rows: the winning rule, or null.
pub async fn suggest(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    items: &mut [Value],
) -> Result<(), BankingError> {
    if items.is_empty() {
        return Ok(());
    }
    let rules = active_rules(tx, entity_id).await?;
    let matcher = Matcher::new(&rules);
    for item in items {
        let suggestion = LineFacts::from_item(item)
            .and_then(|line| matcher.winner(&line))
            .map_or(Value::Null, RuleRow::suggestion);
        item["rule_suggestion"] = suggestion;
    }
    Ok(())
}
