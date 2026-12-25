//! Bank rules on the wire (spec `.kiro/specs/bank-rules/`): the four commands,
//! and the decoding and matching `banking/preview_rules` shares with them. The
//! reads themselves are in `reads.rs`, where the Copilot read registry is
//! generated from.

use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::post;
use axum::Router;
use sea_orm::DatabaseTransaction;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::api::v2::wire::{self, ApiErr, ParseEnum};
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::banking::rules::matcher::{LineFacts, Matcher};
use crate::finance::banking::rules::{
    self, store, ApplyLine, Direction, RuleDraft, TextOp, OP_APPLY, OP_ARCHIVE, OP_REORDER,
    OP_SET_PAUSED, OP_UPSERT,
};
use crate::finance::banking::BankingError;
use crate::finance::quick_entry;
use crate::AppState;

impl ParseEnum for Direction {
    fn parse_wire(s: &str) -> Option<Self> {
        Direction::parse(s)
    }
}

impl ParseEnum for TextOp {
    fn parse_wire(s: &str) -> Option<Self> {
        TextOp::parse(s)
    }
}

/// What a person fills in, from a command payload or a preview candidate.
fn draft(v: &Value) -> Result<RuleDraft, ApiErr> {
    if v.get("itc_override").is_some_and(|o| !o.is_null()) {
        // Said aloud rather than ignored: they would think it was kept.
        return Err(ApiErr::invalid_field(
            "itc_override",
            "decided_for_each_line",
        ));
    }
    Ok(RuleDraft {
        name: wire::string_field(v, "name")?,
        direction: wire::enum_field(v, "direction")?,
        text_op: wire::enum_field(v, "text_op")?,
        text_value: wire::string_field(v, "text_value")?,
        amount_min: wire::opt_money_field(v, "amount_min")?,
        amount_max: wire::opt_money_field(v, "amount_max")?,
        bank_account_id: wire::opt_uuid_field(v, "bank_account_id")?,
        account_id: wire::uuid_field(v, "account_id")?,
        tax_code: wire::opt_string_field(v, "tax_code")?,
        catalog_item_id: wire::opt_uuid_field(v, "catalog_item_id")?,
        hsn_sac: wire::opt_string_field(v, "hsn_sac")?,
        party_id: wire::opt_uuid_field(v, "party_id")?,
        memo: wire::opt_string_field(v, "memo")?,
        priority: wire::opt_i32_field(v, "priority")?,
        auto_apply: wire::opt_bool_field(v, "auto_apply")?.unwrap_or(false),
    })
}

/// A candidate for the preview. Only what decides which lines match has to be
/// there: the name and where to file them may still be missing.
fn candidate_draft(v: &Value) -> Result<RuleDraft, ApiErr> {
    let mut filled = v.clone();
    if let Some(fields) = filled.as_object_mut() {
        for (field, stand_in) in [("name", json!("")), ("account_id", json!(Uuid::nil()))] {
            if fields.get(field).is_none_or(Value::is_null) {
                fields.insert(field.to_string(), stand_in);
            }
        }
    }
    draft(&filled)
}

/// `banking.rule.upsert` — create, or replace at `expected_version`.
async fn upsert(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, OP_UPSERT, |c| {
        Box::pin(async move {
            let existing = match c.opt_uuid("rule_id")? {
                Some(id) => Some((id, c.i64("expected_version")?)),
                None => None,
            };
            let draft = draft(c.payload)?;
            Ok(rules::upsert(c.registry, c.ctx, c.key(), existing, draft).await?)
        })
    })
    .await
}

/// `banking.rule.archive`.
async fn archive(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, OP_ARCHIVE, |c| {
        Box::pin(async move {
            let (id, version) = (c.uuid("rule_id")?, c.i64("expected_version")?);
            Ok(rules::archive(c.registry, c.ctx, c.key(), id, version).await?)
        })
    })
    .await
}

/// `banking.rule.set_paused`.
async fn set_paused(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, OP_SET_PAUSED, |c| {
        Box::pin(async move {
            let (id, version) = (c.uuid("rule_id")?, c.i64("expected_version")?);
            let paused = c.bool("paused")?;
            Ok(rules::set_paused(c.registry, c.ctx, c.key(), id, version, paused).await?)
        })
    })
    .await
}

/// `banking.rule.reorder` — every active rule id, first to last. A workspace
/// may hold more rules than the API's batch limit, so the bound is its own.
async fn reorder(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, OP_REORDER, |c| {
        Box::pin(async move {
            let ids = c
                .payload
                .get("rule_ids")
                .and_then(Value::as_array)
                .ok_or_else(|| ApiErr::invalid_field("rule_ids", "expected_array"))?;
            if ids.len() > rules::MAX_ACTIVE_RULES {
                return Err(ApiErr::invalid_field("rule_ids", "too_many_rules"));
            }
            let ids = ids
                .iter()
                .map(|v| wire::uuid_v(v).map_err(|e| e.field("rule_ids")))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rules::reorder(c.registry, c.ctx, c.key(), ids).await?)
        })
    })
    .await
}

/// `banking.rule.apply` — at most `wire::MAX_BATCH_ITEMS` lines.
async fn apply(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, OP_APPLY, |c| {
        Box::pin(async move {
            let book_id = c.uuid("book_id")?;
            let lines = c.list("lines", |v| {
                Ok(ApplyLine {
                    bank_line_id: wire::uuid_field(v, "bank_line_id")?,
                    rule_id: wire::uuid_field(v, "rule_id")?,
                    expected_rule_version: wire::opt_i64_field(v, "expected_rule_version")?,
                })
            })?;
            Ok(rules::apply(c.registry, c.ctx, c.key(), book_id, lines).await?)
        })
    })
    .await
}

/// Turn a page of review-queue lines into the lines the rules match. Adds
/// `matches` and `winner` to each, `scanned` to the page, and keeps the page's
/// cursor, which walks the lines rather than the matches. `input_credit` says
/// what tax the rule under test would claim, when it makes a bill.
pub(crate) async fn preview(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    rule_id: Option<Uuid>,
    candidate: Option<Value>,
    page: &mut Value,
) -> Result<(), ApiErr> {
    let entity_id = ctx.entity_id();
    let mut saved = store::active_rules(tx, entity_id).await?;
    let current = match rule_id {
        Some(id) => Some(
            store::get(tx, entity_id, id)
                .await?
                .ok_or_else(|| BankingError::not_found("bank_rules", id))?,
        ),
        None => None,
    };
    // The rule whose lines are wanted; `None` shows every match.
    let mut only = rule_id;
    let mut tested = current.as_ref().map(|r| r.draft.clone());
    if let Some(candidate) = candidate {
        if !candidate.is_object() {
            return Err(ApiErr::invalid_field("candidate", "expected_object"));
        }
        let mut tried = candidate_draft(&candidate)
            .map_err(|e| e.field("candidate"))?
            .checked_condition()?
            .into_unsaved();
        if let Some(current) = current {
            // An edit: it takes the saved rule's place in the order.
            saved.retain(|r| r.rule_id != current.rule_id);
            tried.priority = tried.draft.priority.unwrap_or(current.priority);
            tried.created_at = current.created_at;
            tried.rule_id = current.rule_id;
            tried.row_version = current.row_version;
        }
        only = Some(tried.rule_id);
        tested = Some(tried.draft.clone());
        saved.push(tried);
    }
    let bill = tested.filter(|d| d.direction == Direction::Out && d.makes_a_document());
    page["input_credit"] = match bill {
        Some(d) => {
            let code = d.tax_code.as_deref();
            quick_entry::preview_rule(tx, ctx, d.party_id, code, &d.purchase()).await?
        }
        None => Value::Null,
    };
    let matcher = Matcher::new(&saved);
    let lines = page["items"].as_array_mut().map(std::mem::take);
    let lines = lines.unwrap_or_default();
    page["scanned"] = json!(lines.len());
    let matched: Vec<Value> = lines
        .into_iter()
        .filter_map(|mut item| {
            let found = matcher.matching(&LineFacts::from_item(&item)?);
            let winner = *found.first()?;
            if only.is_some_and(|id| !found.iter().any(|r| r.rule_id == id)) {
                return None;
            }
            item["matches"] = found
                .iter()
                .map(|r| {
                    json!({
                        "rule_id": r.id_text(),
                        "name": r.draft.name,
                        "priority": (r.priority != i32::MAX).then_some(r.priority),
                        "wins": std::ptr::eq(*r, winner),
                    })
                })
                .collect();
            item["winner"] = winner.suggestion();
            Some(item)
        })
        .collect();
    page["items"] = json!(matched);
    Ok(())
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v2/finance/commands/banking.rule.upsert", post(upsert))
        .route(
            "/api/v2/finance/commands/banking.rule.archive",
            post(archive),
        )
        .route(
            "/api/v2/finance/commands/banking.rule.reorder",
            post(reorder),
        )
        .route(
            "/api/v2/finance/commands/banking.rule.set_paused",
            post(set_paused),
        )
        .route("/api/v2/finance/commands/banking.rule.apply", post(apply))
}
