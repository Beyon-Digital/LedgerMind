//! `receivables.statement.prepare`: a customer's statement of account for a
//! period, frozen as it was given out (requirement 2.7).

use std::collections::HashMap;

use sea_orm::{ConnectionTrait, DatabaseTransaction, DbErr};
use serde_json::{json, Value};
use uuid::Uuid;

use super::{changed, envelope, id, presentation, require, row, rows, stmt, text};
use crate::db::DbRegistry;
use crate::finance::authorization::{capability as cap, ResolvedExecutionContext};
use crate::finance::commands::digest;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::{self, Execution};
use crate::finance::context::AccountingDate;
use crate::finance::reporting::sme::statements;
use crate::finance::reporting::sme::types::{ReportSide, StatementSpec};

pub const OP_PREPARE: &str = "receivables.statement.prepare";
const KIND: &str = "customer_statement";
const PAGE: i64 = 200;
/// Longer than anyone reads; a shorter period is the answer.
const MAX_LINES: usize = 2000;

#[derive(Debug, Clone)]
pub struct PrepareSpec {
    pub party_id: Uuid,
    pub from: AccountingDate,
    pub to: AccountingDate,
}

/// Every line of the statement, whatever its length.
async fn collect(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    book_id: Option<Uuid>,
    spec: &PrepareSpec,
) -> Result<Vec<Value>, CommandError> {
    let mut sections: Vec<Value> = Vec::new();
    let mut cursor = None;
    let mut held = 0;
    loop {
        let page = statements::run(
            tx,
            entity_id,
            book_id,
            ReportSide::Receivable,
            StatementSpec {
                party_id: spec.party_id,
                from: spec.from,
                to: spec.to,
                book_id,
                currency: None,
                limit: PAGE,
                cursor: cursor.take(),
            },
        )
        .await?;
        for part in page["statements"].as_array().into_iter().flatten() {
            let key = |s: &Value| (s["book_id"].clone(), s["currency"].clone());
            let lines = part["lines"].as_array().cloned().unwrap_or_default();
            held += lines.len();
            match sections.iter_mut().find(|s| key(s) == key(part)) {
                Some(section) => {
                    if let Some(all) = section["lines"].as_array_mut() {
                        all.extend(lines);
                    }
                }
                None => sections.push(part.clone()),
            }
        }
        if held > MAX_LINES {
            return Err(CommandError::forbidden("statement_too_long"));
        }
        cursor = text(&page["page"], "next_cursor").map(str::to_string);
        if page["page"]["has_more"] != json!(true) || cursor.is_none() {
            return Ok(sections);
        }
    }
}

/// A document a line is about.
struct Document {
    header_id: String,
    number: String,
}

/// The document each line is about: an invoice or a credit note has a number a
/// customer knows. Payment references are ours and stay out.
async fn documents(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: &Uuid,
) -> Result<HashMap<String, Document>, DbErr> {
    let found = rows(
        tx,
        "SELECT open_item_id::text AS id, document_number AS number, \
                origin_header_id::text AS header_id \
         FROM ar_open_items \
         WHERE entity_id = $1::uuid AND party_id = $2::uuid \
         UNION ALL \
         SELECT s.settlement_id::text, h.document_number, h.header_id::text \
         FROM ar_settlement_sources s \
         JOIN commercial_headers_v2 h ON h.header_id::text = s.source_ref \
         WHERE s.entity_id = $1::uuid AND s.party_id = $2::uuid AND s.kind = 'CREDIT_NOTE'",
        vec![id(entity_id), id(party_id)],
    )
    .await?;
    Ok(found
        .iter()
        .filter_map(|r| {
            let document = Document {
                header_id: text(r, "header_id")?.to_string(),
                number: text(r, "number")?.to_string(),
            };
            Some((text(r, "id")?.to_string(), document))
        })
        .collect())
}

/// Income tax collected with each invoice, by open item: part of what the
/// invoice's line adds to the balance.
async fn collected(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: &Uuid,
) -> Result<HashMap<String, String>, DbErr> {
    let found = rows(
        tx,
        "SELECT i.open_item_id::text AS id, w.amount::text AS amount \
         FROM commercial_document_withholdings w \
         JOIN ar_open_items i ON i.origin_header_id = w.header_id \
         WHERE w.entity_id = $1::uuid AND w.party_id = $2::uuid \
           AND w.direction = 'COLLECT' AND w.amount > 0",
        vec![id(entity_id), id(party_id)],
    )
    .await?;
    Ok(found
        .iter()
        .filter_map(|r| Some((text(r, "id")?.to_string(), text(r, "amount")?.to_string())))
        .collect())
}

fn document_of<'d>(line: &Value, known: &'d HashMap<String, Document>) -> Option<&'d Document> {
    let key = match line["kind"].as_str() {
        Some("DOCUMENT_ISSUED") => "open_item_id",
        Some("SETTLEMENT_DECLARED") => "settlement_id",
        _ => return None,
    };
    known.get(text(line, key)?)
}

/// The registrations a statement is about: those its documents were issued
/// under. One with only payments and an opening balance is about the documents
/// issued to the customer by its last day.
async fn registrations(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    spec: &PrepareSpec,
    listed: &[String],
) -> Result<Vec<presentation::Own>, DbErr> {
    let found = presentation::registrations_of(tx, listed).await?;
    if !found.is_empty() {
        return Ok(found);
    }
    let earlier: Vec<String> = rows(
        tx,
        "SELECT header_id::text AS id FROM commercial_headers_v2 \
         WHERE entity_id = $1::uuid AND party_id = $2::uuid AND status = 'ISSUED' \
           AND document_kind IN ('INVOICE', 'CREDIT_NOTE') AND issue_date <= $3::date",
        vec![
            id(entity_id),
            id(&spec.party_id),
            spec.to.to_db_string().into(),
        ],
    )
    .await?
    .iter()
    .filter_map(|r| text(r, "id").map(str::to_string))
    .collect();
    presentation::registrations_of(tx, &earlier).await
}

/// Keep what a customer is shown; our identifiers are dropped before storing.
fn frozen_line(
    line: &Value,
    known: &HashMap<String, Document>,
    collected: &HashMap<String, String>,
) -> Value {
    let number = document_of(line, known).map(|d| &d.number);
    let mut frozen = json!({
        "accounting_date": line["accounting_date"], "kind": line["kind"],
        "source_kind": line["source_kind"], "amount": line["amount"],
        "document_number": number,
    });
    if line["kind"] == json!("DOCUMENT_ISSUED") {
        if let Some(amount) = text(line, "open_item_id").and_then(|i| collected.get(i)) {
            frozen["collected"] = json!(amount);
        }
    }
    frozen
}

pub async fn prepare(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    idempotency_key: &str,
    spec: PrepareSpec,
) -> Result<Execution, CommandError> {
    require(ctx, cap::INVOICE_ISSUE)?;
    require(ctx, cap::PARTY_READ)?;
    let payload = json!({
        "party_id": spec.party_id.to_string(),
        "from": spec.from.to_db_string(), "to": spec.to.to_db_string(),
    });
    let env = envelope(ctx, OP_PREPARE, idempotency_key, payload, None);
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let entity_id = inv.envelope.entity_id;
            let known = row(
                tx,
                "SELECT 1 AS ok FROM parties WHERE entity_id = $1::uuid AND party_id = $2::uuid",
                vec![id(&entity_id), id(&spec.party_id)],
            )
            .await?;
            if known.is_none() {
                return Err(CommandError::not_found("party", spec.party_id));
            }
            let mut sections = collect(tx, entity_id, inv.context.book_id(), &spec).await?;
            let known = documents(tx, &entity_id, &spec.party_id).await?;
            let collected = collected(tx, &entity_id, &spec.party_id).await?;
            let mut listed = Vec::new();
            for section in &mut sections {
                let mut lines = Vec::new();
                for line in section["lines"].as_array().into_iter().flatten() {
                    listed.extend(document_of(line, &known).map(|d| d.header_id.clone()));
                    lines.push(frozen_line(line, &known, &collected));
                }
                *section = json!({
                    "currency": section["currency"],
                    "opening_balance": section["opening_balance"],
                    "closing_balance": section["closing_balance"],
                    "lines": lines,
                });
            }
            let mut missing = Vec::new();
            let owns = registrations(tx, &entity_id, &spec, &listed).await?;
            let seller = presentation::seller_of_many(tx, &entity_id, &owns, &mut missing).await?;
            let buyer = presentation::buyer(tx, &entity_id, &spec.party_id, &mut missing).await?;
            let frozen = json!({
                "from": spec.from.to_db_string(), "to": spec.to.to_db_string(),
                "statements": sections, "facts": { "seller": seller, "buyer": buyer },
            });
            let canonical = digest::canonical_json(&frozen);
            let statement_id = Uuid::new_v4();
            tx.execute(stmt(
                "INSERT INTO customer_statements (statement_id, entity_id, party_id, \
                 period_start, period_end, payload, payload_digest, created_command_id, \
                 created_by_kind, created_by_id) VALUES ($1::uuid, $2::uuid, $3::uuid, \
                 $4::date, $5::date, $6::jsonb, $7, $8::uuid, $9, $10::uuid)",
                vec![
                    id(&statement_id),
                    id(&entity_id),
                    id(&spec.party_id),
                    spec.from.to_db_string().into(),
                    spec.to.to_db_string().into(),
                    canonical.clone().into(),
                    digest::sha256_hex(&canonical).into(),
                    id(&inv.command_id),
                    inv.context.principal().kind_str().into(),
                    inv.context.principal().id().to_string().into(),
                ],
            ))
            .await?;
            let (ids, effects) = changed(KIND, "CUSTOMER_STATEMENT", statement_id);
            Ok(uow::succeeded(
                json!({ "statement_id": statement_id.to_string(), "missing": missing }),
                ids,
                effects,
            ))
        })
    })
    .await
}

/// A prepared statement, checked against its digest.
pub async fn get(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    statement_id: &Uuid,
) -> Result<Option<Value>, CommandError> {
    let found = row(
        tx,
        "SELECT statement_id, party_id, payload, payload_digest, created_at \
         FROM customer_statements WHERE entity_id = $1::uuid AND statement_id = $2::uuid",
        vec![id(entity_id), id(statement_id)],
    )
    .await?;
    if let Some(s) = &found {
        let digest = digest::sha256_hex(&digest::canonical_json(&s["payload"]));
        if text(s, "payload_digest") != Some(digest.as_str()) {
            return Err(CommandError::dependency("statement_digest_mismatch"));
        }
    }
    Ok(found)
}
