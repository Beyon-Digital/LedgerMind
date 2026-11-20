//! Done for you, undo and "Looks right" (AI-first surface, requirements 1.1 to
//! 1.8, ADR-0011 item 6).
//!
//! A governed AI write is "done for you" when the workspace policy let it run
//! with no person's click: its approval carries an AI `copilot:` reference on
//! the copilot channel, was decided by a POLICY step (the recorded decision
//! binds the same operation and digest and says ALLOW), and was consumed by a
//! succeeded command receipt. [`ELIGIBLE`] is that rule, once; every read and
//! command here starts from it. A person's own approval, a held write, a
//! refused write and a failed one never match it.
//!
//! What a person can do about such a write:
//!
//! - [`done_for_you`] lists them (last 30 days, newest first) with the readable
//!   change, the rule in words, who started it, and its current state in words.
//!   The state comes from the records themselves ([`Compensation`]): a journal
//!   with a reversal pointing at it, a draft that no longer exists, a dispute
//!   that is no longer open. A follow-up row never decides it.
//! - [`undo`] runs the write's compensator as that person (`journal.reverse`,
//!   `commercial.document.discard`, `receivables.open_item.resolve_dispute`),
//!   once, by the state of the records: when the record is already compensated
//!   it changes nothing and says who and when.
//! - [`acknowledge`] records "Looks right", append-only, once per item.
//!
//! No key is invented by the server. Undo uses the client's idempotency key
//! `K`; the compensator runs under `{K}:compensate`; the `UNDONE` follow-up is
//! written by the command's own transaction only when the compensating record
//! was produced by that very compensator receipt (same key, same person), so
//! no client can make an item read "Undone" by claiming anything: that word
//! needs a compensated record, which only the compensator commands, under their
//! own capabilities, can produce.
//!
//! Both commands are person-only: [`require_user_principal`] runs first, and
//! `act_gate::excluded_reason` refuses an AI-originated call to either before
//! evaluation.

use std::collections::{HashMap, HashSet};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::{DateTime, Utc};
use sea_orm::{
    sea_query::ArrayType, ConnectionTrait, DatabaseTransaction, DbBackend, QueryResult, Statement,
    Value as DbValue,
};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::{Principal, ResolvedExecutionContext};
use crate::finance::commands::authority;
use crate::finance::commands::envelope::CommandEnvelope;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::principal::require_user_principal;
use crate::finance::commands::types::{BusinessId, ReceiptState};
use crate::finance::commands::uow::{self, Execution};
use crate::finance::commands::SourceRef;
use crate::finance::commercial::documents::service as documents;
use crate::finance::commercial::documents::types::DiscardSpec;
use crate::finance::context::AccountingDate;
use crate::finance::copilot::grounding::JOURNAL_OPERATION;
use crate::finance::copilot::reach::registry;
use crate::finance::copilot::readable;
use crate::finance::posting::{reverse_journal, ReverseJournal, JOURNAL_REVERSE};
use crate::finance::receivables::service as receivables;
use crate::finance::receivables::types::ResolveDisputeSpec;
use crate::finance::workflow::{approval, policy};
use crate::render::format_utc_isoformat;

/// The operation names of the two commands.
pub const OP_UNDO: &str = "agent.activity.undo";
pub const OP_ACKNOWLEDGE: &str = "agent.activity.acknowledge";

/// How far back Done for you lists (requirement 1.1).
pub const WINDOW_DAYS: i64 = 30;
/// The most window rows one read considers. The window is 30 days of writes a
/// policy allowed on its own; this bounds the scan, newest first.
const MAX_WINDOW_ROWS: i64 = 10_000;
pub const DEFAULT_PAGE: usize = 50;
pub const MAX_PAGE: usize = 200;

/// Suffix of the key the compensator runs under.
const COMPENSATE_SUFFIX: &str = ":compensate";

/// The resolution recorded on a dispute that an undo resolves.
const DISPUTE_UNDO_RESOLUTION: &str = "withdrawn by undoing the change Copilot made";

// ---------------------------------------------------------------------------
// Who may see an entry (requirement 6.4, shared with the activity log and with
// `ai_action` context validation)
// ---------------------------------------------------------------------------

/// The read scope an operation's entries need.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Visibility {
    /// A scope the viewer must hold.
    Scope(&'static str),
    /// Only the person whose run it was: a private memory note.
    OwnerOnly,
}

fn visibility_of(op: &str) -> Visibility {
    if op.starts_with("agent.memory.") {
        Visibility::OwnerOnly
    } else if op.starts_with("tax.") {
        Visibility::Scope("tax:read")
    } else if op.starts_with("media.") {
        Visibility::Scope("media:read")
    } else {
        Visibility::Scope("ledger:read")
    }
}

/// May `ctx` see an entry for `op` whose policy decision recorded
/// `decision_principal`? Ledger, receivables, payables and documents need
/// `ledger:read`; tax needs `tax:read`; media needs `media:read`; a private
/// memory note is visible only to the person whose run saved it.
pub fn visible(ctx: &ResolvedExecutionContext, op: &str, decision_principal: &Value) -> bool {
    match visibility_of(op) {
        Visibility::Scope(scope) => ctx.has_scope(scope),
        Visibility::OwnerOnly => match ctx.principal() {
            Principal::User(me) => {
                decision_principal.get("kind").and_then(Value::as_str) == Some("USER")
                    && decision_principal
                        .get("id")
                        .and_then(Value::as_str)
                        .and_then(|s| Uuid::parse_str(s).ok())
                        == Some(me)
            }
            Principal::ServicePrincipal(_) => false,
        },
    }
}

// ---------------------------------------------------------------------------
// Compensators
// ---------------------------------------------------------------------------

/// The compensating command for a governed AI write of kind `op`, if one
/// exists: `journal.reverse` for a journal post (the only non-reach entry), and
/// whatever the reach tool that runs `op` declares beside its `Undo`.
pub fn compensator_for(op: &str) -> Option<&'static str> {
    if op == JOURNAL_OPERATION {
        return Some(JOURNAL_REVERSE);
    }
    registry::all_tools()
        .iter()
        .filter(|t| t.op() == op)
        .find_map(|t| t.compensator())
}

/// What a compensator does to which kind of record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A posted journal, reversed by a mirror journal.
    Journal,
    /// A draft document, discarded.
    Draft,
    /// A disputed open item, resolved.
    Dispute,
}

impl Kind {
    fn of(op: &str) -> Option<Kind> {
        match compensator_for(op)? {
            JOURNAL_REVERSE => Some(Kind::Journal),
            documents::OP_DISCARD => Some(Kind::Draft),
            receivables::OP_RESOLVE_DISPUTE => Some(Kind::Dispute),
            _ => None,
        }
    }

    fn compensator(self) -> &'static str {
        match self {
            Kind::Journal => JOURNAL_REVERSE,
            Kind::Draft => documents::OP_DISCARD,
            Kind::Dispute => receivables::OP_RESOLVE_DISPUTE,
        }
    }

    /// The kind of record the compensation leaves behind, for the link.
    fn compensating_record(self) -> &'static str {
        match self {
            Kind::Journal => "journal",
            Kind::Draft => "document",
            Kind::Dispute => "open_item",
        }
    }

    /// The words for a record this compensator already took care of, when no
    /// Undo recorded it.
    fn separately(self) -> (&'static str, &'static str) {
        match self {
            Kind::Journal => ("reversed_separately", "Reversed separately"),
            Kind::Draft => ("discarded", "Discarded"),
            Kind::Dispute => ("dispute_resolved", "Dispute resolved"),
        }
    }

    /// Why a person without the compensator's capability cannot undo.
    fn permission_words(self) -> &'static str {
        match self {
            Kind::Journal => "Undo needs permission to adjust journals",
            Kind::Draft => "Undo needs permission to draft invoices or bills",
            Kind::Dispute => "Undo needs permission to record payments",
        }
    }
}

/// The words every "no compensator" item carries (requirement 1.8).
const NO_COMPENSATOR: &str = "Undo is not available for this kind of change; use Correct";
const CARRIES_TAX: &str = "This journal carries tax; undo it with Correct";
const NOT_A_DRAFT: &str = "It was issued; use Correct";

fn holds_compensator_capability(ctx: &ResolvedExecutionContext, kind: Kind) -> bool {
    authority::policy_for(kind.compensator()).is_some_and(|policy| {
        policy.capabilities.is_empty() || policy.capabilities.iter().any(|c| ctx.has_capability(c))
    })
}

// ---------------------------------------------------------------------------
// The one definition of "done for you"
// ---------------------------------------------------------------------------

/// `FROM`/`WHERE` of a governed AI write that executed because the workspace
/// policy allowed it (requirements 1.1 and 1.2). `$1` is the entity.
///
/// The `copilot:` reference and the approver spec are written by whoever
/// requests an approval, so neither counts alone: the request must have been
/// recorded on the copilot channel (which a caller cannot choose), a POLICY
/// step must have approved it, the decision that step cites must have been
/// recorded on that channel for the same operation and digest and say ALLOW,
/// and the approval must have been consumed by a succeeded command receipt.
/// Comparing the decision id as text keeps a forged `policy_versions` from
/// failing a cast.
const ELIGIBLE: &str = "\
FROM approvals a \
JOIN command_receipts r ON r.command_id = a.consumed_command_id AND r.state = 'SUCCEEDED' \
JOIN policy_decisions pd ON pd.decision_id::text = a.policy_versions->>'policy_decision_id' \
     AND pd.entity_id = a.entity_id AND pd.channel = 'MCP' \
     AND pd.command_type = a.operation AND pd.payload_digest = a.bound_digest \
     AND pd.outcome = 'ALLOW' \
WHERE a.entity_id = $1::uuid AND a.request_channel = 'MCP' \
  AND a.proposal_ref LIKE 'copilot:%' \
  AND a.approver_spec->>'decider' = 'policy' \
  AND a.state = 'APPROVED' \
  AND EXISTS (SELECT 1 FROM approval_steps s WHERE s.approval_id = a.approval_id \
              AND s.actor->>'kind' = 'POLICY' AND s.decision = 'APPROVE')";

const ELIGIBLE_COLUMNS: &str = "\
a.approval_id::text AS approval_id, a.created_at AS created_at, a.operation AS operation, \
a.source_id AS source_id, r.completed_at AS completed_at, \
r.business_ids::text AS business_ids, pd.principal::text AS decision_principal, \
EXISTS (SELECT 1 FROM ai_activity_followups f \
        WHERE f.approval_id = a.approval_id AND f.kind = 'REVIEWED') AS reviewed";

/// One eligible approval, as the identity columns of [`ELIGIBLE`] return it.
#[derive(Debug, Clone)]
struct Eligible {
    approval_id: Uuid,
    created_at: DateTime<Utc>,
    operation: String,
    source_id: Option<String>,
    completed_at: Option<DateTime<Utc>>,
    business_ids: Value,
    decision_principal: Value,
    reviewed: bool,
}

fn statement(sql: &str, values: Vec<DbValue>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, values)
}

fn text_array(items: impl IntoIterator<Item = String>) -> DbValue {
    DbValue::Array(
        ArrayType::String,
        Some(Box::new(items.into_iter().map(DbValue::from).collect())),
    )
}

fn uuid_array<'a>(ids: impl IntoIterator<Item = &'a Uuid>) -> DbValue {
    text_array(ids.into_iter().map(Uuid::to_string))
}

fn decode_uuid(row: &QueryResult, col: &str) -> Result<Uuid, CommandError> {
    let raw: String = row.try_get("", col)?;
    Uuid::parse_str(&raw).map_err(|_| CommandError::dependency(format!("{col}_decode")))
}

fn decode_json(row: &QueryResult, col: &str) -> Result<Value, CommandError> {
    let raw: String = row.try_get("", col)?;
    serde_json::from_str(&raw).map_err(|_| CommandError::dependency(format!("{col}_decode")))
}

fn decode_eligible(row: &QueryResult) -> Result<Eligible, CommandError> {
    Ok(Eligible {
        approval_id: decode_uuid(row, "approval_id")?,
        created_at: row.try_get("", "created_at")?,
        operation: row.try_get("", "operation")?,
        source_id: row.try_get("", "source_id")?,
        completed_at: row.try_get("", "completed_at")?,
        business_ids: decode_json(row, "business_ids")?,
        decision_principal: decode_json(row, "decision_principal")?,
        reviewed: row.try_get("", "reviewed")?,
    })
}

/// The id a receipt recorded under `kind` (`{"kind": .., "id": ..}` entries).
fn business_id(business_ids: &Value, kind: &str) -> Option<Uuid> {
    business_ids
        .as_array()?
        .iter()
        .find(|b| b.get("kind").and_then(Value::as_str) == Some(kind))
        .and_then(|b| b.get("id"))
        .and_then(Value::as_str)
        .and_then(|s| Uuid::parse_str(s).ok())
}

/// The compensator and the record it works on for a write of kind `op` whose
/// approval names `source_id` and whose receipt recorded `business_ids`, when
/// there is one.
fn target_of(op: &str, source_id: Option<&str>, business_ids: &Value) -> Option<(Kind, Uuid)> {
    let kind = Kind::of(op)?;
    let record = match kind {
        Kind::Journal => business_id(business_ids, "journal"),
        Kind::Draft => business_id(business_ids, "COMMERCIAL_DOCUMENT"),
        Kind::Dispute => source_id.and_then(|s| Uuid::parse_str(s).ok()),
    }?;
    Some((kind, record))
}

impl Eligible {
    /// The compensator and the record it works on, when there is one.
    fn target(&self) -> Option<(Kind, Uuid)> {
        target_of(
            &self.operation,
            self.source_id.as_deref(),
            &self.business_ids,
        )
    }
}

/// One eligible approval the caller may see, or "not found" (an approval that
/// is not done for you, or is not visible to this person, is indistinguishable
/// from one that does not exist).
async fn load_eligible(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    approval_id: Uuid,
) -> Result<Eligible, CommandError> {
    let row = tx
        .query_one(statement(
            &format!("SELECT {ELIGIBLE_COLUMNS} {ELIGIBLE} AND a.approval_id = $2::uuid"),
            vec![
                ctx.entity_id().to_string().into(),
                approval_id.to_string().into(),
            ],
        ))
        .await?;
    let eligible = row.as_ref().map(decode_eligible).transpose()?;
    eligible
        .filter(|e| visible(ctx, &e.operation, &e.decision_principal))
        .ok_or_else(|| CommandError::not_found("approval", approval_id))
}

// ---------------------------------------------------------------------------
// The compensated state, from the records
// ---------------------------------------------------------------------------

/// The compensation a record carries, read from the records themselves, with
/// the compensating command's receipt when there is one.
#[derive(Debug, Clone)]
struct Compensation {
    /// The compensating record: the reversing journal, the discarded document,
    /// the open item whose dispute was resolved.
    record_id: Uuid,
    /// The compensating command's receipt.
    command_id: Option<Uuid>,
    principal: Option<(String, Uuid)>,
    key: Option<String>,
    at: Option<DateTime<Utc>>,
}

impl Compensation {
    /// The person behind it, when a person did it.
    fn by(&self) -> Option<Uuid> {
        match &self.principal {
            Some((kind, id)) if kind == "USER" => Some(*id),
            _ => None,
        }
    }

    /// Did `ctx` produce this compensation under the compensator key of the
    /// undo whose key is `key`?
    fn is_from_undo(&self, ctx: &ResolvedExecutionContext, key: &str) -> bool {
        let mine = matches!(ctx.principal(), Principal::User(me) if self.by() == Some(me));
        mine && self.key.as_deref() == Some(compensator_key(key).as_str())
    }
}

fn compensator_key(key: &str) -> String {
    format!("{key}{COMPENSATE_SUFFIX}")
}

/// What the records say about a set of targets.
#[derive(Debug, Default)]
struct Facts {
    /// Compensated targets, by the id of the record the AI wrote.
    compensated: HashMap<Uuid, Compensation>,
    /// Journals with a tax snapshot on any line.
    carries_tax: HashSet<Uuid>,
    /// Draft documents that still exist: status and version.
    documents: HashMap<Uuid, (String, i64)>,
}

impl Facts {
    /// Take in what another read found, for a scan that reads in chunks.
    fn merge(&mut self, other: Facts) {
        self.compensated.extend(other.compensated);
        self.carries_tax.extend(other.carries_tax);
        self.documents.extend(other.documents);
    }
}

/// The compensation one row describes: the compensating record and, from the
/// compensating command's receipt columns, who did it, under which key and when.
fn compensation_of(row: &QueryResult, record_id: Uuid) -> Result<Compensation, CommandError> {
    let command_id: Option<String> = row.try_get("", "command_id")?;
    let principal_kind: Option<String> = row.try_get("", "principal_kind")?;
    let principal_id: Option<String> = row.try_get("", "principal_id")?;
    Ok(Compensation {
        record_id,
        command_id: command_id.and_then(|s| Uuid::parse_str(&s).ok()),
        principal: principal_kind.zip(principal_id.and_then(|s| Uuid::parse_str(&s).ok())),
        key: row.try_get("", "idempotency_key")?,
        at: row.try_get("", "at")?,
    })
}

async fn facts(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    targets: &[(Kind, Uuid)],
) -> Result<Facts, CommandError> {
    let of = |kind: Kind| -> Vec<Uuid> {
        targets
            .iter()
            .filter(|(k, _)| *k == kind)
            .map(|(_, id)| *id)
            .collect()
    };
    let mut out = Facts::default();

    let journals = of(Kind::Journal);
    if !journals.is_empty() {
        // A journal is compensated by the journal whose `reversal_of` names it;
        // the reversal's own command receipt says who did it and under which key.
        let rows = tx
            .query_all(statement(
                "SELECT bj.reversal_of::text AS original, bj.id::text AS record_id, \
                        bj.created_at AS at, r.command_id::text AS command_id, \
                        r.principal_kind AS principal_kind, \
                        r.principal_id::text AS principal_id, \
                        r.idempotency_key AS idempotency_key \
                 FROM book_journals bj \
                 LEFT JOIN command_receipts r ON r.command_id = bj.command_id \
                 WHERE bj.entity_id = $1::uuid AND bj.reversal_of = ANY($2::uuid[])",
                vec![entity_id.to_string().into(), uuid_array(&journals)],
            ))
            .await?;
        for row in &rows {
            out.compensated.insert(
                decode_uuid(row, "original")?,
                compensation_of(row, decode_uuid(row, "record_id")?)?,
            );
        }
        // Reversing tax needs tax-report netting this phase does not add.
        let rows = tx
            .query_all(statement(
                "SELECT DISTINCT journal_id::text AS journal_id FROM book_journal_lines \
                 WHERE journal_id = ANY($1::uuid[]) \
                   AND tax_snapshot IS NOT NULL AND tax_snapshot <> 'null'::jsonb",
                vec![uuid_array(&journals)],
            ))
            .await?;
        for row in &rows {
            out.carries_tax.insert(decode_uuid(row, "journal_id")?);
        }
    }

    let drafts = of(Kind::Draft);
    if !drafts.is_empty() {
        let rows = tx
            .query_all(statement(
                "SELECT header_id::text AS header_id, status, row_version \
                 FROM commercial_headers_v2 \
                 WHERE entity_id = $1::uuid AND header_id = ANY($2::uuid[])",
                vec![entity_id.to_string().into(), uuid_array(&drafts)],
            ))
            .await?;
        for row in &rows {
            out.documents.insert(
                decode_uuid(row, "header_id")?,
                (row.try_get("", "status")?, row.try_get("", "row_version")?),
            );
        }
        // Discarding is the only removal path, so a draft that is gone was
        // discarded; the discard receipt, when it is there, says who and when.
        let gone: Vec<Uuid> = drafts
            .iter()
            .filter(|id| !out.documents.contains_key(id))
            .copied()
            .collect();
        let receipts = latest_receipts(tx, documents::OP_DISCARD, &gone).await?;
        for id in gone {
            out.compensated.insert(
                id,
                receipts.get(&id).cloned().unwrap_or(Compensation {
                    record_id: id,
                    command_id: None,
                    principal: None,
                    key: None,
                    at: None,
                }),
            );
        }
    }

    let disputes = of(Kind::Dispute);
    if !disputes.is_empty() {
        let rows = tx
            .query_all(statement(
                "SELECT open_item_id::text AS open_item_id FROM ar_open_items \
                 WHERE entity_id = $1::uuid AND open_item_id = ANY($2::uuid[]) \
                   AND dispute_state <> 'DISPUTED'",
                vec![entity_id.to_string().into(), uuid_array(&disputes)],
            ))
            .await?;
        let resolved: Vec<Uuid> = rows
            .iter()
            .map(|r| decode_uuid(r, "open_item_id"))
            .collect::<Result<_, _>>()?;
        let receipts = latest_receipts(tx, receivables::OP_RESOLVE_DISPUTE, &resolved).await?;
        for id in resolved {
            out.compensated.insert(
                id,
                receipts.get(&id).cloned().unwrap_or(Compensation {
                    record_id: id,
                    command_id: None,
                    principal: None,
                    key: None,
                    at: None,
                }),
            );
        }
    }
    Ok(out)
}

/// The latest succeeded receipt of `operation` for each target, by the one
/// business id such a command records.
async fn latest_receipts(
    tx: &DatabaseTransaction,
    operation: &str,
    targets: &[Uuid],
) -> Result<HashMap<Uuid, Compensation>, CommandError> {
    if targets.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = tx
        .query_all(statement(
            "SELECT DISTINCT ON (r.business_ids->0->>'id') \
                    r.business_ids->0->>'id' AS target, r.command_id::text AS command_id, \
                    r.principal_kind AS principal_kind, r.principal_id::text AS principal_id, \
                    r.idempotency_key AS idempotency_key, r.completed_at AS at \
             FROM command_receipts r \
             WHERE r.operation = $1 AND r.state = 'SUCCEEDED' \
               AND r.business_ids->0->>'id' = ANY($2::text[]) \
             ORDER BY r.business_ids->0->>'id', r.completed_at DESC",
            vec![
                operation.to_string().into(),
                text_array(targets.iter().map(Uuid::to_string)),
            ],
        ))
        .await?;
    let mut out = HashMap::new();
    for row in &rows {
        let target = decode_uuid(row, "target")?;
        out.insert(target, compensation_of(row, target)?);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// The read
// ---------------------------------------------------------------------------

/// A position in the newest-first listing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    micros: i64,
    approval_id: Uuid,
}

impl Cursor {
    pub fn encode(&self) -> String {
        URL_SAFE_NO_PAD.encode(format!("{}|{}", self.micros, self.approval_id))
    }

    /// `None` for anything this module did not write.
    pub fn parse(raw: &str) -> Option<Cursor> {
        let bytes = URL_SAFE_NO_PAD.decode(raw).ok()?;
        let text = String::from_utf8(bytes).ok()?;
        let (micros, id) = text.split_once('|')?;
        Some(Cursor {
            micros: micros.parse().ok()?,
            approval_id: Uuid::parse_str(id).ok()?,
        })
    }

    fn of(row: &Eligible) -> Cursor {
        Cursor {
            micros: row.created_at.timestamp_micros(),
            approval_id: row.approval_id,
        }
    }

    /// Is `row` after this position in newest-first order?
    fn precedes(&self, row: &Eligible) -> bool {
        let at = Cursor::of(row);
        (at.micros, at.approval_id) < (self.micros, self.approval_id)
    }
}

/// How an AI write reached the gate, in words.
fn channel_words(channel: &str) -> &'static str {
    match channel {
        "REST" => "a tool call over REST",
        "MCP" => "a tool call over MCP",
        "TRIGGER" => "an automatic task",
        _ => "Copilot",
    }
}

fn iso(at: Option<DateTime<Utc>>) -> Value {
    at.map_or(Value::Null, |t| json!(format_utc_isoformat(t)))
}

/// Display names of the members of an entity, for "who" in words. A name is the
/// person's first and last name; nobody else's details are read.
pub(crate) async fn names(
    registry: &DbRegistry,
    entity_id: Uuid,
    users: &HashSet<Uuid>,
) -> Result<HashMap<Uuid, String>, CommandError> {
    if users.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = registry
        .catalog
        .query_all(statement(
            "SELECT u.id::text AS id, u.first_name AS first_name, u.last_name AS last_name \
             FROM global_catalog.users u \
             JOIN global_catalog.entity_memberships m \
               ON m.user_id = u.id AND m.entity_id = $1::uuid \
             WHERE u.id = ANY($2::uuid[])",
            vec![entity_id.to_string().into(), uuid_array(users)],
        ))
        .await?;
    let mut out = HashMap::new();
    for row in &rows {
        let first: Option<String> = row.try_get("", "first_name")?;
        let last: Option<String> = row.try_get("", "last_name")?;
        let name = format!(
            "{} {}",
            first.unwrap_or_default().trim(),
            last.unwrap_or_default().trim()
        );
        out.insert(
            decode_uuid(row, "id")?,
            if name.trim().is_empty() {
                "A team member".to_string()
            } else {
                name.trim().to_string()
            },
        );
    }
    Ok(out)
}

fn person(by: Option<Uuid>, names: &HashMap<Uuid, String>) -> Value {
    by.map_or(Value::Null, |id| {
        json!({
            "user_id": id.to_string(),
            "name": names.get(&id).cloned().unwrap_or_else(|| "A team member".to_string()),
        })
    })
}

/// `done_for_you`: the governed AI writes of the last 30 days that ran with no
/// person's click and that the caller may see, newest first, each with its
/// readable change, the rule in words, the channel, its state in words and
/// whether Undo is on offer. `unreviewed` counts every visible item in the
/// window that nobody marked "Looks right" (requirement 1.7).
pub async fn done_for_you(
    tx: &DatabaseTransaction,
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    limit: usize,
    cursor: Option<Cursor>,
) -> Result<Value, CommandError> {
    let entity_id = ctx.entity_id();
    let rows = tx
        .query_all(statement(
            &format!(
                "SELECT {ELIGIBLE_COLUMNS} {ELIGIBLE} \
                   AND a.created_at >= now() - make_interval(days => $2::int) \
                 ORDER BY a.created_at DESC, a.approval_id DESC LIMIT $3"
            ),
            vec![
                entity_id.to_string().into(),
                (WINDOW_DAYS as i32).into(),
                MAX_WINDOW_ROWS.into(),
            ],
        ))
        .await?;
    let mut window: Vec<Eligible> = rows.iter().map(decode_eligible).collect::<Result<_, _>>()?;
    window.retain(|e| visible(ctx, &e.operation, &e.decision_principal));
    let unreviewed = window.iter().filter(|e| !e.reviewed).count();
    if let Some(after) = cursor {
        window.retain(|e| after.precedes(e));
    }
    let limit = limit.clamp(1, MAX_PAGE);
    let more = window.len() > limit;
    window.truncate(limit);
    let next_cursor = more
        .then(|| window.last().map(|e| Cursor::of(e).encode()))
        .flatten();

    let ids: Vec<Uuid> = window.iter().map(|e| e.approval_id).collect();
    let approvals: HashMap<Uuid, _> = approval::get_many(tx, entity_id, &ids)
        .await?
        .into_iter()
        .map(|a| (a.approval_id, a))
        .collect();
    let decision_ids: Vec<Uuid> = approvals
        .values()
        .filter_map(readable::decision_id_of)
        .collect();
    let decisions: HashMap<Uuid, _> = policy::decisions_by_ids(tx, entity_id, &decision_ids)
        .await?
        .into_iter()
        .map(|d| (d.decision_id, d))
        .collect();
    let mut set_ids: Vec<Uuid> = decisions.values().filter_map(|d| d.policy_set_id).collect();
    set_ids.sort();
    set_ids.dedup();
    let mut rules: HashMap<Uuid, Vec<_>> = HashMap::new();
    for rule in policy::rules_for_sets(tx, &set_ids).await? {
        rules.entry(rule.policy_set_id).or_default().push(rule);
    }

    let targets: Vec<(Kind, Uuid)> = window.iter().filter_map(Eligible::target).collect();
    let facts = facts(tx, entity_id, &targets).await?;
    let followups = followups(tx, &ids).await?;

    let mut people: HashSet<Uuid> = HashSet::new();
    for (_, who, _) in followups.values().flatten() {
        people.insert(*who);
    }
    for comp in facts.compensated.values() {
        people.extend(comp.by());
    }
    let names = names(registry, entity_id, &people).await?;

    let mut items = Vec::with_capacity(window.len());
    for e in &window {
        let approval = approvals.get(&e.approval_id);
        let decision = approval
            .and_then(readable::decision_id_of)
            .and_then(|id| decisions.get(&id));
        let set_rules = decision
            .and_then(|d| d.policy_set_id)
            .and_then(|set| rules.get(&set))
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let (readable_change, rule) = approval
            .map(|a| readable::approval_words(a, decision, set_rules))
            .unwrap_or((Value::Null, Value::Null));
        let channel = decision
            .and_then(|d| d.input_facts.get("agent_channel"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let mut item = Map::new();
        let compensated = standing(
            &mut item,
            ctx,
            e.target(),
            &facts,
            followups.get(&e.approval_id),
            &names,
        );
        let (state, state_words) = compensated.unwrap_or(if item["reviewed"].is_null() {
            ("done", "Done")
        } else {
            ("reviewed", "Reviewed")
        });
        item.insert("approval_id".into(), json!(e.approval_id.to_string()));
        item.insert("operation".into(), json!(e.operation));
        item.insert(
            "amount".into(),
            approval
                .and_then(|a| a.amount.clone())
                .map_or(Value::Null, Value::String),
        );
        item.insert(
            "currency".into(),
            approval
                .and_then(|a| a.currency.clone())
                .map_or(Value::Null, Value::String),
        );
        item.insert("requested_at".into(), iso(Some(e.created_at)));
        item.insert("ran_at".into(), iso(e.completed_at));
        item.insert("channel".into(), json!(channel));
        item.insert("channel_words".into(), json!(channel_words(channel)));
        item.insert("readable".into(), readable_change);
        item.insert("rule".into(), rule);
        item.insert("state".into(), json!(state));
        item.insert("state_words".into(), json!(state_words));
        items.push(Value::Object(item));
    }
    Ok(json!({
        "items": items,
        "next_cursor": next_cursor,
        "unreviewed": unreviewed,
        "window_days": WINDOW_DAYS,
    }))
}

/// What the records and the follow-ups say about one write that executed on
/// its own, as the five fields every Done for you item and every such activity
/// entry carries: `reviewed`, `undone`, `compensated`, `undo` and `record`.
/// Returns the compensated state when the record is compensated, `None` while
/// it stands.
fn standing(
    item: &mut Map<String, Value>,
    ctx: &ResolvedExecutionContext,
    target: Option<(Kind, Uuid)>,
    facts: &Facts,
    followups: Option<&Vec<(String, Uuid, DateTime<Utc>)>>,
    names: &HashMap<Uuid, String>,
) -> Option<(&'static str, &'static str)> {
    let compensation = target.and_then(|(_, record)| facts.compensated.get(&record));
    let undone = followups.and_then(|list| list.iter().find(|(kind, _, _)| kind == "UNDONE"));
    let reviewed = followups.and_then(|list| list.iter().find(|(kind, _, _)| kind == "REVIEWED"));
    item.insert(
        "reviewed".into(),
        reviewed.map_or(
            Value::Null,
            |(_, who, at)| json!({"by": person(Some(*who), names), "at": iso(Some(*at))}),
        ),
    );
    item.insert(
        "undone".into(),
        match (undone, compensation) {
            (Some((_, who, at)), Some(c)) => json!({
                "by": person(Some(*who), names),
                "at": iso(Some(*at)),
                "record": {"kind": target.map(|(k, _)| k.compensating_record()), "id": c.record_id.to_string()},
            }),
            _ => Value::Null,
        },
    );
    item.insert(
        "compensated".into(),
        match (target, compensation) {
            (Some((kind, _)), Some(c)) => json!({
                "by": person(c.by(), names),
                "at": iso(c.at),
                "record": {"kind": kind.compensating_record(), "id": c.record_id.to_string()},
            }),
            _ => Value::Null,
        },
    );
    item.insert(
        "undo".into(),
        undo_offer(ctx, target, compensation.is_some(), facts),
    );
    item.insert(
        "record".into(),
        target.map_or(
            Value::Null,
            |(kind, id)| json!({"kind": kind.compensating_record(), "id": id.to_string()}),
        ),
    );
    compensated_state(target, compensation, undone.is_some())
}

/// The state the records give a write that executed on its own, once its
/// record is compensated: "undone" when a person's Undo produced the
/// compensation, else the compensator's "separately" words. `None` while the
/// record stands. One definition for Done for you and the activity log.
fn compensated_state(
    target: Option<(Kind, Uuid)>,
    compensation: Option<&Compensation>,
    undone: bool,
) -> Option<(&'static str, &'static str)> {
    match (target, compensation) {
        (Some(_), Some(_)) if undone => Some(("undone", "Undone")),
        (Some((kind, _)), Some(_)) => Some(kind.separately()),
        _ => None,
    }
}

/// The follow-ups of a set of approvals: kind, the person, when.
type Followups = HashMap<Uuid, Vec<(String, Uuid, DateTime<Utc>)>>;

async fn followups(tx: &DatabaseTransaction, ids: &[Uuid]) -> Result<Followups, CommandError> {
    let mut out: Followups = HashMap::new();
    if ids.is_empty() {
        return Ok(out);
    }
    let rows = tx
        .query_all(statement(
            "SELECT approval_id::text AS approval_id, kind, actor_user_id::text AS actor_user_id, \
                    recorded_at FROM ai_activity_followups WHERE approval_id = ANY($1::uuid[])",
            vec![uuid_array(ids)],
        ))
        .await?;
    for row in &rows {
        out.entry(decode_uuid(row, "approval_id")?)
            .or_default()
            .push((
                row.try_get("", "kind")?,
                decode_uuid(row, "actor_user_id")?,
                row.try_get("", "recorded_at")?,
            ));
    }
    Ok(out)
}

/// Whether Undo is on offer for an item, and if not, why in words
/// (requirements 1.3, 1.4, 1.5 and 1.8). The command refuses on the same
/// grounds; this is what a person reads before clicking.
fn undo_offer(
    ctx: &ResolvedExecutionContext,
    target: Option<(Kind, Uuid)>,
    compensated: bool,
    facts: &Facts,
) -> Value {
    let refused =
        |reason: &str, words: &str| json!({"available": false, "reason": reason, "words": words});
    let Some((kind, record)) = target else {
        return refused("no_compensator", NO_COMPENSATOR);
    };
    if compensated {
        return refused("compensated", "Already undone");
    }
    if kind == Kind::Journal && facts.carries_tax.contains(&record) {
        return refused("journal_carries_tax", CARRIES_TAX);
    }
    if kind == Kind::Draft
        && facts
            .documents
            .get(&record)
            .is_some_and(|(s, _)| s != "DRAFT")
    {
        return refused("document_not_a_draft", NOT_A_DRAFT);
    }
    if !holds_compensator_capability(ctx, kind) {
        return refused("missing_capability", kind.permission_words());
    }
    json!({
        "available": true,
        "reason": null,
        "words": "Undo",
        "compensator": kind.compensator(),
        "date_choice": kind == Kind::Journal,
    })
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

fn envelope(
    ctx: &ResolvedExecutionContext,
    operation: &str,
    key: &str,
    payload: Value,
    approval_id: Uuid,
) -> CommandEnvelope {
    CommandEnvelope {
        command_type: operation.into(),
        contract_version: 1,
        idempotency_key: key.to_string(),
        entity_id: ctx.entity_id(),
        book_id: ctx.book_id(),
        target: None,
        payload,
        source_refs: vec![SourceRef {
            kind: "approval".into(),
            id: approval_id.to_string(),
            version: None,
        }],
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: ctx.causation_id().map(str::to_string),
        approval_id: None,
        policy_revision: None,
        claim_id: None,
        posting: None,
    }
}

/// Run a read in its own transaction, as the caller.
async fn read<T, F>(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    f: F,
) -> Result<T, CommandError>
where
    T: 'static,
    F: 'static
        + Send
        + for<'c> FnOnce(
            &'c DatabaseTransaction,
            ResolvedExecutionContext,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<T, CommandError>> + Send + 'c>,
        >,
{
    let target = crate::finance::authorization::open_routing_target(registry, ctx.route()).await?;
    let owned = ctx.clone();
    crate::db::routing::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move {
            crate::finance::authorization::verify_execution_binding(tx, &owned).await?;
            f(tx, owned).await
        })
    })
    .await
}

/// What the first read of an undo found: the compensator and its record, and
/// whether the record is already compensated.
struct Plan {
    kind: Kind,
    record: Uuid,
    compensated: Option<Compensation>,
    /// A draft's current version, for the discard.
    document_version: Option<i64>,
}

/// Decide what an undo of `approval_id` has to do, refusing before anything is
/// written or minted when it cannot be done: the write is not done for the
/// caller, has no compensator (requirement 1.8), a date is given for something
/// that has none, the journal carries tax (1.4), the document is no longer a
/// draft, or the caller lacks the compensator's capability (1.5).
async fn plan(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    approval_id: Uuid,
    date: Option<AccountingDate>,
) -> Result<Plan, CommandError> {
    read(registry, ctx, move |tx, ctx| {
        Box::pin(async move {
            let eligible = load_eligible(tx, &ctx, approval_id).await?;
            let Some((kind, record)) = eligible.target() else {
                return Err(CommandError::forbidden("undo_not_available"));
            };
            if date.is_some() && kind != Kind::Journal {
                return Err(CommandError::forbidden("date_not_applicable"));
            }
            let facts = facts(tx, ctx.entity_id(), &[(kind, record)]).await?;
            let compensated = facts.compensated.get(&record).cloned();
            let document = facts.documents.get(&record).cloned();
            if compensated.is_none() {
                if !holds_compensator_capability(&ctx, kind) {
                    return Err(CommandError::forbidden(format!(
                        "capability:{}",
                        kind.compensator()
                    )));
                }
                if kind == Kind::Journal && facts.carries_tax.contains(&record) {
                    return Err(CommandError::forbidden("journal_carries_tax"));
                }
                if document
                    .as_ref()
                    .is_some_and(|(status, _)| status != "DRAFT")
                {
                    return Err(CommandError::forbidden("document_not_a_draft"));
                }
            }
            Ok(Plan {
                kind,
                record,
                compensated,
                document_version: document.map(|(_, version)| version),
            })
        })
    })
    .await
}

/// Is `record` compensated now?
async fn is_compensated(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    kind: Kind,
    record: Uuid,
) -> Result<bool, CommandError> {
    read(registry, ctx, move |tx, ctx| {
        Box::pin(async move {
            let facts = facts(tx, ctx.entity_id(), &[(kind, record)]).await?;
            Ok(facts.compensated.contains_key(&record))
        })
    })
    .await
}

/// Run the compensator as the caller, under `{key}:compensate`.
async fn compensate(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
    plan: &Plan,
    date: Option<AccountingDate>,
) -> Result<(), CommandError> {
    let key = compensator_key(key);
    let execution = match plan.kind {
        Kind::Journal => {
            reverse_journal(
                registry,
                ctx,
                ReverseJournal {
                    idempotency_key: key,
                    journal_id: plan.record,
                    accounting_date: date,
                    description: None,
                    correlation_id: None,
                    causation_id: None,
                },
            )
            .await?
        }
        Kind::Draft => {
            let expected_version = plan
                .document_version
                .ok_or_else(|| CommandError::dependency("document_version_unread"))?;
            documents::discard_document(
                registry,
                ctx,
                &key,
                DiscardSpec {
                    header_id: plan.record,
                    expected_version,
                },
            )
            .await?
        }
        Kind::Dispute => {
            receivables::resolve_dispute(
                registry,
                ctx,
                &key,
                ResolveDisputeSpec {
                    open_item_id: plan.record,
                    resolution: DISPUTE_UNDO_RESOLUTION.to_string(),
                },
            )
            .await?
        }
    };
    let (Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. }) = execution;
    if receipt.state == ReceiptState::Succeeded {
        Ok(())
    } else {
        Err(CommandError::forbidden(
            receipt
                .error_reason
                .unwrap_or_else(|| "undo_refused".to_string()),
        ))
    }
}

/// `agent.activity.undo`: undo one thing Copilot did on its own, as the person
/// the context resolves, with the client's idempotency key `key`.
///
/// 1. Read what the record says. A refusal that does not depend on a race (not
///    done for the caller, no compensator, tax, not a draft, a missing
///    capability) ends here with nothing written.
/// 2. When the record is not yet compensated, run the compensator under
///    `{key}:compensate`. It enforces its own capability and refuses a second
///    compensation (the reversal-once index, a draft that is gone, a dispute
///    that is not open). On a refusal the record is read again: compensated
///    now means another person won the race, so this call only reports it;
///    otherwise the refusal is returned and nothing was written.
/// 3. Record the outcome in this command's own unit of work under `key`: it
///    reads the compensated state again, writes the `UNDONE` follow-up only if
///    the compensating record came from this person's `{key}:compensate`
///    receipt, and answers `already: true` with who and when otherwise. A crash
///    between 2 and 3 leaves the record compensated and the item reading
///    "Reversed separately" until a retry with `key` completes this step.
pub async fn undo(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
    approval_id: Uuid,
    accounting_date: Option<AccountingDate>,
) -> Result<Execution, CommandError> {
    require_user_principal(ctx)?;
    if compensator_key(key).len() > crate::finance::commands::MAX_IDEMPOTENCY_KEY_LEN {
        return Err(CommandError::forbidden("idempotency_key_bounds"));
    }
    let plan = plan(registry, ctx, approval_id, accounting_date).await?;
    if plan.compensated.is_none() {
        if let Err(refusal) = compensate(registry, ctx, key, &plan, accounting_date).await {
            if !is_compensated(registry, ctx, plan.kind, plan.record).await? {
                return Err(refusal);
            }
        }
    }
    record_undo(registry, ctx, key, approval_id, accounting_date).await
}

async fn record_undo(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
    approval_id: Uuid,
    accounting_date: Option<AccountingDate>,
) -> Result<Execution, CommandError> {
    let payload = json!({
        "approval_id": approval_id.to_string(),
        "accounting_date": accounting_date.map(AccountingDate::to_db_string),
    });
    let envelope = envelope(ctx, OP_UNDO, key, payload, approval_id);
    let key = key.to_string();
    uow::execute(registry, ctx, envelope, move |tx, inv| {
        Box::pin(async move {
            let ctx = &inv.context;
            let eligible = load_eligible(tx, ctx, approval_id).await?;
            let (kind, record) = eligible
                .target()
                .ok_or_else(|| CommandError::forbidden("undo_not_available"))?;
            let facts = facts(tx, ctx.entity_id(), &[(kind, record)]).await?;
            let Some(compensation) = facts.compensated.get(&record) else {
                return Err(CommandError::retryable("compensation_not_visible"));
            };
            let by_this_undo = compensation.is_from_undo(ctx, &key);
            if by_this_undo {
                tx.execute(statement(
                    "INSERT INTO ai_activity_followups \
                     (approval_id, kind, entity_id, actor_membership_id, actor_user_id, command_id) \
                     VALUES ($1::uuid, 'UNDONE', $2::uuid, $3::uuid, $4::uuid, $5::uuid) \
                     ON CONFLICT (approval_id, kind) DO NOTHING",
                    vec![
                        approval_id.to_string().into(),
                        ctx.entity_id().to_string().into(),
                        ctx.membership_id().to_string().into(),
                        ctx.principal().id().to_string().into(),
                        compensation.command_id.map(|c| c.to_string()).into(),
                    ],
                ))
                .await?;
            }
            let undone = tx
                .query_one(statement(
                    "SELECT actor_user_id::text AS actor_user_id, recorded_at \
                     FROM ai_activity_followups WHERE approval_id = $1::uuid AND kind = 'UNDONE'",
                    vec![approval_id.to_string().into()],
                ))
                .await?;
            let (state, state_words) = if undone.is_some() {
                ("undone", "Undone")
            } else {
                kind.separately()
            };
            let (by, at) = match &undone {
                Some(row) => (
                    Some(decode_uuid(row, "actor_user_id")?),
                    Some(row.try_get::<DateTime<Utc>>("", "recorded_at")?),
                ),
                None => (compensation.by(), compensation.at),
            };
            let result = json!({
                "approval_id": approval_id.to_string(),
                "already": !by_this_undo,
                "state": state,
                "state_words": state_words,
                "by": by.map(|id| id.to_string()),
                "at": iso(at),
                "compensating_record": {
                    "kind": kind.compensating_record(),
                    "id": compensation.record_id.to_string(),
                },
            });
            Ok(uow::succeeded(
                result,
                vec![
                    BusinessId {
                        kind: "approval".into(),
                        id: approval_id.to_string(),
                    },
                    BusinessId {
                        kind: kind.compensating_record().into(),
                        id: compensation.record_id.to_string(),
                    },
                ],
                vec![],
            ))
        })
    })
    .await
}

/// The scope a person needs to record "Looks right". Seeing an item takes only
/// `ledger:read`, but the review is a permanent write that every later reader
/// sees as someone's attestation, so a read-only member or token (an external
/// auditor, a narrowed token) cannot make it. It is a scope, not a compensator
/// capability, because an item with no compensator still offers "Looks right"
/// (requirement 1.8).
const REVIEW_SCOPE: &str = "ledger:write";

/// `agent.activity.acknowledge`: "Looks right". Records, append-only and at
/// most once per item, that a person looked at something Copilot did on its
/// own. It needs the person to see the item (else not found) and to hold
/// `ledger:write` (else `FORBIDDEN scope:ledger:write`, nothing written). A
/// later call by anyone, with any key, changes nothing and reports who
/// reviewed it and when.
pub async fn acknowledge(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
    approval_id: Uuid,
) -> Result<Execution, CommandError> {
    require_user_principal(ctx)?;
    let envelope = envelope(
        ctx,
        OP_ACKNOWLEDGE,
        key,
        json!({"approval_id": approval_id.to_string()}),
        approval_id,
    );
    uow::execute(registry, ctx, envelope, move |tx, inv| {
        Box::pin(async move {
            let ctx = &inv.context;
            load_eligible(tx, ctx, approval_id).await?;
            if !ctx.has_scope(REVIEW_SCOPE) {
                return Err(CommandError::forbidden(format!("scope:{REVIEW_SCOPE}")));
            }
            let inserted = tx
                .execute(statement(
                    "INSERT INTO ai_activity_followups \
                     (approval_id, kind, entity_id, actor_membership_id, actor_user_id) \
                     VALUES ($1::uuid, 'REVIEWED', $2::uuid, $3::uuid, $4::uuid) \
                     ON CONFLICT (approval_id, kind) DO NOTHING",
                    vec![
                        approval_id.to_string().into(),
                        ctx.entity_id().to_string().into(),
                        ctx.membership_id().to_string().into(),
                        ctx.principal().id().to_string().into(),
                    ],
                ))
                .await?
                .rows_affected()
                == 1;
            let reviewed = tx
                .query_one(statement(
                    "SELECT actor_user_id::text AS actor_user_id, recorded_at \
                     FROM ai_activity_followups WHERE approval_id = $1::uuid AND kind = 'REVIEWED'",
                    vec![approval_id.to_string().into()],
                ))
                .await?
                .ok_or_else(|| CommandError::dependency("review_not_recorded"))?;
            let by = decode_uuid(&reviewed, "actor_user_id")?;
            let at: DateTime<Utc> = reviewed.try_get("", "recorded_at")?;
            Ok(uow::succeeded(
                json!({
                    "approval_id": approval_id.to_string(),
                    "already": !inserted,
                    "by": by.to_string(),
                    "at": format_utc_isoformat(at),
                }),
                vec![BusinessId {
                    kind: "approval".into(),
                    id: approval_id.to_string(),
                }],
                vec![],
            ))
        })
    })
    .await
}

mod log;
pub use log::{ai_activity, operation_words, Filter, Outcome, Position, Scan, CHANNELS};

#[cfg(test)]
mod tests;
