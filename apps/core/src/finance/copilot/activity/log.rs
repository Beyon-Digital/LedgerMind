//! The AI activity log (AI-first surface, requirements 6.1 to 6.6).
//!
//! One newest-first list of what the AI tried to change in a workspace, read
//! from the recorded trail and nothing else. Its unit is the write attempt, and
//! there are three kinds of entry, each with a stable key:
//!
//! - **approval** (key: the approval id). Every AI approval (a `copilot:`
//!   reference recorded on the copilot channel) is exactly one entry, with its
//!   decision, its latest step, its consumed receipt and its follow-ups. How it
//!   ended is [`Outcome`], derived by [`classify_approval`] from those rows;
//!   "done on its own" is [`super::ELIGIBLE`], the same single definition Done
//!   for you uses, and its undone or reversed-separately split comes from the
//!   records ([`super::compensated_state`]).
//! - **decision** (key: the decision id). A recorded AI policy decision that
//!   never produced an approval: a refusal, or a stop before the approval was
//!   requested. Identical attempts share one decision id (`digest.rs`), so this
//!   entry is flagged `grouped` and says "Identical attempts are shown once".
//! - **tool** (key: the audit id). A call of one of the mutation tools that do
//!   not pass the gate ([`UNGATED_MUTATION_TOOLS`]). The audit row records the
//!   call before dispatch and nothing after, so the outcome is "not recorded"
//!   and Undo is not available.
//!
//! Entries merge by `(time descending, kind, key descending)`. The read scans
//! the three sources in chunks by keyset, classifies each chunk, drops what the
//! caller may not see or the filters exclude, and stops as soon as it has one
//! entry more than the page, so a rare outcome costs more rows but never skips
//! any. A scan that reaches its budget without filling the page returns what it
//! found and a cursor at its own frontier: the client continues from there, so
//! nothing is skipped and nothing is read twice.
//!
//! Visibility is [`super::visible`]: ledger-domain entries need `ledger:read`,
//! tax `tax:read`, media `media:read`, and a private memory note is its owner's
//! alone and never carries its text in the shared row. The log is read-only;
//! its Undo, Correct and "Looks right" actions are Done for you's, offered on
//! the entries that executed on their own.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::{DateTime, Utc};
use sea_orm::{DatabaseTransaction, Value as DbValue};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::{
    channel_words, compensated_state, decode_json, decode_uuid, facts, followups, iso, names,
    person, standing, statement, target_of, uuid_array, visibility_of, visible, Facts, Followups,
    Kind, Visibility, ELIGIBLE, MAX_PAGE,
};
use crate::copilot::tools::{self, UNGATED_MUTATION_TOOLS};
use crate::db::{observe, DbRegistry};
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::error::CommandError;
use crate::finance::commercial::documents::service as documents;
use crate::finance::copilot::act_gate;
use crate::finance::copilot::grounding::JOURNAL_OPERATION;
use crate::finance::copilot::reach::registry as reach_registry;
use crate::finance::copilot::readable;
use crate::finance::receivables::service as receivables;
use crate::finance::workflow::{approval, policy};

/// The channels an AI write arrives on, as the gate records them in the
/// `agent_channel` fact.
pub const CHANNELS: &[&str] = &["CHAT", "REST", "MCP", "TRIGGER"];

/// The words of an operation whose tool does not give its own headline.
const PRIVATE_NOTE_OP: &str = "agent.memory.record";

const GROUPED_WORDS: &str = "Identical attempts are shown once";
const TOOL_NOT_RECORDED: &str = "Outcome not recorded";
const TOOL_NO_UNDO: &str = "Undo is not available";

// ---------------------------------------------------------------------------
// Outcomes
// ---------------------------------------------------------------------------

/// How a write attempt ended, in the words of requirement 6.1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Outcome {
    /// The policy let it run and nobody clicked.
    DoneOnItsOwn,
    /// It ran on its own and a person's Undo reversed it.
    Undone,
    /// It ran on its own and its record was compensated outside Undo.
    ReversedSeparately,
    /// A person approved it and it ran.
    Approved,
    /// A person approved it and it never ran (decided before held AI
    /// approvals became reject-only).
    ApprovedNotRun,
    /// It waits for a person.
    Held,
    /// A person rejected it.
    Rejected,
    /// Nobody decided it in time, or its requester withdrew it.
    Expired,
    /// It was allowed and the write failed.
    Failed,
    /// A rule refused it.
    Refused,
    /// A decision was recorded and the approval was never requested.
    StoppedBeforeReview,
    /// A mutation tool that does not pass the gate ran.
    ChangedWithoutReview,
}

/// Where an outcome can come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    Approval,
    Decision,
    Tool,
}

impl Outcome {
    pub const ALL: [Outcome; 12] = [
        Outcome::DoneOnItsOwn,
        Outcome::Undone,
        Outcome::ReversedSeparately,
        Outcome::Approved,
        Outcome::ApprovedNotRun,
        Outcome::Held,
        Outcome::Rejected,
        Outcome::Expired,
        Outcome::Failed,
        Outcome::Refused,
        Outcome::StoppedBeforeReview,
        Outcome::ChangedWithoutReview,
    ];

    /// The wire code a client filters by.
    pub fn code(self) -> &'static str {
        match self {
            Outcome::DoneOnItsOwn => "done_on_its_own",
            Outcome::Undone => "undone",
            Outcome::ReversedSeparately => "reversed_separately",
            Outcome::Approved => "approved",
            Outcome::ApprovedNotRun => "approved_not_run",
            Outcome::Held => "held",
            Outcome::Rejected => "rejected",
            Outcome::Expired => "expired",
            Outcome::Failed => "failed",
            Outcome::Refused => "refused",
            Outcome::StoppedBeforeReview => "stopped_before_review",
            Outcome::ChangedWithoutReview => "changed_without_review",
        }
    }

    pub fn parse(code: &str) -> Option<Outcome> {
        Outcome::ALL.into_iter().find(|o| o.code() == code)
    }

    /// The outcome in words, before any name is added.
    fn words(self) -> &'static str {
        match self {
            Outcome::DoneOnItsOwn => "Done on its own",
            Outcome::Undone => "Undone",
            Outcome::ReversedSeparately => "Reversed separately",
            Outcome::Approved => "Approved",
            Outcome::ApprovedNotRun => "Approved but not run",
            Outcome::Held => "Held and waiting",
            Outcome::Rejected => "Rejected",
            Outcome::Expired => "Expired",
            Outcome::Failed => "Failed",
            Outcome::Refused => "Refused",
            Outcome::StoppedBeforeReview => "Stopped before review",
            Outcome::ChangedWithoutReview => "Changed without review",
        }
    }

    fn source(self) -> Source {
        match self {
            Outcome::Refused | Outcome::StoppedBeforeReview => Source::Decision,
            Outcome::ChangedWithoutReview => Source::Tool,
            _ => Source::Approval,
        }
    }
}

/// What the classifier reads of one approval row.
#[derive(Debug, Clone)]
struct ApprovalFacts<'a> {
    /// `REQUESTED`, `APPROVED`, `REJECTED`, `EXPIRED` or `REVOKED`.
    state: &'a str,
    expires_at: DateTime<Utc>,
    now: DateTime<Utc>,
    /// The state of the receipt of the command that consumed the approval.
    receipt_state: Option<&'a str>,
    /// Is the latest step a POLICY step?
    decided_by_policy: bool,
    /// Is the approval "done for you" ([`ELIGIBLE`])?
    eligible: bool,
    /// Why the approval was decided or revoked, as recorded.
    decision_reason: Option<&'a str>,
}

/// How one approval ended, from the rows alone (design, outcome mapping):
///
/// - waiting: `REQUESTED` before its expiry is held, after it expired;
/// - `EXPIRED` and `REVOKED` are expired (a withdrawn request reads
///   "Withdrawn" in words), except a `REVOKED` approval the gate revoked
///   because its staged command did not commit
///   ([`act_gate::NOT_COMMITTED_REASON`]): that write failed, and it was never
///   consumed, so it has no receipt to say so;
/// - `REJECTED` is rejected;
/// - `APPROVED` and eligible is done on its own (the caller refines it by the
///   compensated state); approved and consumed by a succeeded receipt is
///   approved; consumed by any other receipt, or decided by the policy with no
///   receipt, is failed; a person's approval nothing consumed is approved but
///   not run.
fn classify_approval(f: &ApprovalFacts<'_>) -> Outcome {
    match f.state {
        "REQUESTED" if f.now >= f.expires_at => Outcome::Expired,
        "REQUESTED" => Outcome::Held,
        "REVOKED" if f.decision_reason == Some(act_gate::NOT_COMMITTED_REASON) => Outcome::Failed,
        "EXPIRED" | "REVOKED" => Outcome::Expired,
        "REJECTED" => Outcome::Rejected,
        "APPROVED" if f.eligible => Outcome::DoneOnItsOwn,
        "APPROVED" => match f.receipt_state {
            Some("SUCCEEDED") => Outcome::Approved,
            Some(_) => Outcome::Failed,
            None if f.decided_by_policy => Outcome::Failed,
            None => Outcome::ApprovedNotRun,
        },
        _ => Outcome::Failed,
    }
}

/// A recorded decision with no approval: a refusal, or a stop before review.
fn classify_decision(outcome: &str) -> Outcome {
    if outcome == "DENY" {
        Outcome::Refused
    } else {
        Outcome::StoppedBeforeReview
    }
}

// ---------------------------------------------------------------------------
// Ungated tools (requirement 6.6)
// ---------------------------------------------------------------------------

/// The read scope a member needs to see a call of `tool`: the read side of the
/// scope the tool is invoked with (`tax:write` is seen with `tax:read`).
fn tool_read_scope(tool: &str) -> Option<String> {
    let scope = tools::required_scope(tool)?;
    Some(match scope.split_once(':') {
        Some((domain, _)) => format!("{domain}:read"),
        None => scope.to_string(),
    })
}

/// May `ctx` see a recorded call of `tool`? Only a listed ungated tool, and
/// only to a member holding the tool's read scope.
fn tool_visible(ctx: &ResolvedExecutionContext, tool: &str) -> bool {
    UNGATED_MUTATION_TOOLS.contains(&tool)
        && tool_read_scope(tool).is_some_and(|scope| ctx.has_scope(&scope))
}

fn humanize(name: &str) -> String {
    let spaced = name.replace(['.', '_'], " ");
    let mut chars = spaced.trim().chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// An ungated tool in words.
fn tool_words(tool: &str) -> String {
    match tool {
        "create_tax_code" => "Create a tax code".to_string(),
        "deactivate_tax_code" => "Deactivate a tax code".to_string(),
        "enable_tax_pack" => "Turn on a tax pack".to_string(),
        "delete_media" => "Delete a stored file".to_string(),
        other => humanize(other),
    }
}

/// A governed operation in words, for entries that have no readable headline.
pub fn operation_words(op: &str) -> String {
    match op {
        JOURNAL_OPERATION => "Post a journal entry".to_string(),
        documents::OP_DRAFT => "Draft an invoice or bill".to_string(),
        receivables::OP_DISPUTE => "Mark an invoice as disputed".to_string(),
        PRIVATE_NOTE_OP => "Save a note".to_string(),
        "commercial.document.issue" => "Issue an invoice".to_string(),
        "payables.bill.post" => "Post an approved supplier bill".to_string(),
        "purchases.expense.record" => "Record an expense already paid".to_string(),
        "banking.line.categorize" => "Categorise a bank line".to_string(),
        "payments.unapplied.apply" => "Apply a payment to what is owed".to_string(),
        "commercial.party.update" => "Edit a customer or vendor".to_string(),
        "commercial.catalog.upsert" => "Edit an item or its price".to_string(),
        "tax.return.prepare" => "Prepare a GST return".to_string(),
        other => humanize(other),
    }
}

// ---------------------------------------------------------------------------
// Filters, position and tuning
// ---------------------------------------------------------------------------

/// What the caller asked to see (requirement 6.2). `from` is inclusive and `to`
/// exclusive, both instants.
#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub outcome: Option<Outcome>,
    pub channel: Option<String>,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
    /// Only this approval's entry (and no decision or tool entry): how a record
    /// context reference to one AI action finds it, through the same visibility
    /// and classification as the log.
    pub approval: Option<Uuid>,
}

/// How the scan reads: rows per chunk and the most rows one call looks at. The
/// read passes [`Scan::DEFAULT`]; tests pass small values to exercise chunk
/// boundaries and the budget.
#[derive(Debug, Clone, Copy)]
pub struct Scan {
    pub chunk: usize,
    pub budget: usize,
}

impl Scan {
    pub const DEFAULT: Scan = Scan {
        chunk: 100,
        budget: 5_000,
    };
}

const RANK_APPROVAL: u8 = 0;
const RANK_DECISION: u8 = 1;
const RANK_TOOL: u8 = 2;

/// A position in the merged newest-first listing: the time, the kind of entry
/// and its key. Opaque to clients as a cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    micros: i64,
    rank: u8,
    key: Uuid,
}

impl Position {
    fn of(at: DateTime<Utc>, rank: u8, key: Uuid) -> Position {
        Position {
            micros: at.timestamp_micros(),
            rank,
            key,
        }
    }

    pub fn encode(&self) -> String {
        URL_SAFE_NO_PAD.encode(format!("{}|{}|{}", self.micros, self.rank, self.key))
    }

    /// `None` for anything this module did not write.
    pub fn parse(raw: &str) -> Option<Position> {
        let bytes = URL_SAFE_NO_PAD.decode(raw).ok()?;
        let text = String::from_utf8(bytes).ok()?;
        let mut parts = text.splitn(3, '|');
        let micros: i64 = parts.next()?.parse().ok()?;
        let rank: u8 = parts.next()?.parse().ok()?;
        let key = Uuid::parse_str(parts.next()?).ok()?;
        DateTime::from_timestamp_micros(micros)?;
        (rank <= RANK_TOOL).then_some(Position { micros, rank, key })
    }

    fn at(&self) -> DateTime<Utc> {
        DateTime::from_timestamp_micros(self.micros).unwrap_or_default()
    }

    /// The sort key of the merged order: newest first, then kind, then the key
    /// descending.
    fn order(&self) -> (Reverse<i64>, u8, Reverse<Uuid>) {
        (Reverse(self.micros), self.rank, Reverse(self.key))
    }
}

/// A statement being built: its parameters, numbered as they are bound.
struct Sql {
    params: Vec<DbValue>,
}

impl Sql {
    fn new() -> Sql {
        Sql { params: Vec::new() }
    }

    fn bind(&mut self, value: impl Into<DbValue>) -> String {
        self.params.push(value.into());
        format!("${}", self.params.len())
    }

    fn uuid(&mut self, id: Uuid) -> String {
        format!("{}::uuid", self.bind(id.to_string()))
    }

    fn finish(self, sql: &str) -> sea_orm::Statement {
        statement(sql, self.params)
    }
}

/// The date range and the keyset position, as predicates on a source's time and
/// key columns. `rank` is the source's kind: at the position's own instant, a
/// later kind follows it and the same kind follows by key.
fn window(
    sql: &mut Sql,
    at: &str,
    key: &str,
    rank: u8,
    filter: &Filter,
    after: Option<&Position>,
) -> String {
    let mut out = String::new();
    if let Some(from) = filter.from {
        out += &format!(" AND {at} >= {}", sql.bind(from));
    }
    if let Some(to) = filter.to {
        out += &format!(" AND {at} < {}", sql.bind(to));
    }
    if let Some(p) = after {
        let t = sql.bind(p.at());
        let k = sql.uuid(p.key);
        // `at <= t` is the bound an index can start from; the rest says which
        // rows at exactly `t` follow the position.
        out += &format!(
            " AND {at} <= {t} AND ({at} < {t} OR {} OR ({} AND {key} < {k}))",
            rank > p.rank,
            rank == p.rank
        );
    }
    out
}

// ---------------------------------------------------------------------------
// The three sources
// ---------------------------------------------------------------------------

/// One AI approval, with what the classifier and the visibility rule need.
#[derive(Debug, Clone)]
struct ApprovalRaw {
    approval_id: Uuid,
    at: DateTime<Utc>,
    operation: String,
    state: String,
    expires_at: DateTime<Utc>,
    now: DateTime<Utc>,
    source_id: Option<String>,
    receipt_state: Option<String>,
    ran_at: Option<DateTime<Utc>>,
    business_ids: Value,
    decision_principal: Value,
    channel: Option<String>,
    step_policy: bool,
    step_user: Option<Uuid>,
    step_at: Option<DateTime<Utc>>,
    decision_reason: Option<String>,
}

/// One recorded AI decision that has no approval.
#[derive(Debug, Clone)]
struct DecisionRaw {
    decision_id: Uuid,
    at: DateTime<Utc>,
    operation: String,
    outcome: String,
    principal: Value,
    channel: Option<String>,
}

/// One recorded call of an ungated mutation tool.
#[derive(Debug, Clone)]
struct ToolRaw {
    audit_id: Uuid,
    at: DateTime<Utc>,
    tool: String,
    user_id: Uuid,
}

#[derive(Debug, Clone)]
enum Raw {
    Approval(Box<ApprovalRaw>),
    Decision(DecisionRaw),
    Tool(ToolRaw),
}

impl Raw {
    fn position(&self) -> Position {
        match self {
            Raw::Approval(a) => Position::of(a.at, RANK_APPROVAL, a.approval_id),
            Raw::Decision(d) => Position::of(d.at, RANK_DECISION, d.decision_id),
            Raw::Tool(t) => Position::of(t.at, RANK_TOOL, t.audit_id),
        }
    }
}

fn wanted(filter: &Filter, source: Source) -> bool {
    filter.outcome.is_none_or(|o| o.source() == source)
        && (filter.approval.is_none() || source == Source::Approval)
}

async fn approvals_after(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    filter: &Filter,
    after: Option<&Position>,
    limit: usize,
) -> Result<Vec<Raw>, CommandError> {
    if !wanted(filter, Source::Approval) {
        return Ok(Vec::new());
    }
    let mut sql = Sql::new();
    let entity = sql.uuid(entity_id);
    let mut clauses = window(
        &mut sql,
        "a.created_at",
        "a.approval_id",
        RANK_APPROVAL,
        filter,
        after,
    );
    if let Some(channel) = &filter.channel {
        clauses += &format!(
            " AND pd.input_facts->>'agent_channel' = {}",
            sql.bind(channel.clone())
        );
    }
    if let Some(approval) = filter.approval {
        clauses += &format!(" AND a.approval_id = {}", sql.uuid(approval));
    }
    let limit = sql.bind(limit as i64);
    // The decision an approval cites is a value the requester wrote, so it is
    // joined only when it is a well-formed id; a malformed one is no decision.
    let rows = observe::query_all(
        tx,
        sql.finish(&format!(
            "SELECT a.approval_id::text AS approval_id, a.created_at AS at, \
                    a.operation AS operation, a.state::text AS state, \
                    a.expires_at AS expires_at, now() AS now, a.source_id AS source_id, \
                    r.state::text AS receipt_state, r.completed_at AS ran_at, \
                    COALESCE(r.business_ids, '[]'::jsonb)::text AS business_ids, \
                    COALESCE(pd.principal, 'null'::jsonb)::text AS decision_principal, \
                    pd.input_facts->>'agent_channel' AS channel, \
                    st.actor->>'kind' AS step_kind, st.actor->>'id' AS step_user, \
                    st.decided_at AS step_at, a.decision_reason AS decision_reason \
             FROM approvals a \
             LEFT JOIN command_receipts r ON r.command_id = a.consumed_command_id \
             LEFT JOIN policy_decisions pd ON pd.entity_id = a.entity_id \
                  AND pd.decision_id = CASE WHEN a.policy_versions->>'policy_decision_id' \
                      ~* '^[0-9a-f]{{8}}-[0-9a-f]{{4}}-[0-9a-f]{{4}}-[0-9a-f]{{4}}-[0-9a-f]{{12}}$' \
                      THEN (a.policy_versions->>'policy_decision_id')::uuid END \
             LEFT JOIN LATERAL (SELECT s.actor, s.decided_at FROM approval_steps s \
                                WHERE s.approval_id = a.approval_id \
                                ORDER BY s.seq DESC LIMIT 1) st ON true \
             WHERE a.entity_id = {entity} AND a.proposal_ref LIKE 'copilot:%' \
               AND a.request_channel = 'MCP'{clauses} \
             ORDER BY a.created_at DESC, a.approval_id DESC LIMIT {limit}"
        )),
    )
    .await?;
    rows.iter()
        .map(|row| {
            let step_kind: Option<String> = row.try_get("", "step_kind")?;
            let step_user: Option<String> = row.try_get("", "step_user")?;
            Ok(Raw::Approval(Box::new(ApprovalRaw {
                approval_id: decode_uuid(row, "approval_id")?,
                at: row.try_get("", "at")?,
                operation: row.try_get("", "operation")?,
                state: row.try_get("", "state")?,
                expires_at: row.try_get("", "expires_at")?,
                now: row.try_get("", "now")?,
                source_id: row.try_get("", "source_id")?,
                receipt_state: row.try_get("", "receipt_state")?,
                ran_at: row.try_get("", "ran_at")?,
                business_ids: decode_json(row, "business_ids")?,
                decision_principal: decode_json(row, "decision_principal")?,
                channel: row.try_get("", "channel")?,
                step_policy: step_kind.as_deref() == Some("POLICY"),
                step_user: step_kind
                    .as_deref()
                    .filter(|k| *k == "USER")
                    .and(step_user)
                    .and_then(|id| Uuid::parse_str(&id).ok()),
                step_at: row.try_get("", "step_at")?,
                decision_reason: row.try_get("", "decision_reason")?,
            })))
        })
        .collect()
}

async fn decisions_after(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    filter: &Filter,
    after: Option<&Position>,
    limit: usize,
) -> Result<Vec<Raw>, CommandError> {
    if !wanted(filter, Source::Decision) {
        return Ok(Vec::new());
    }
    let mut sql = Sql::new();
    let entity = sql.uuid(entity_id);
    let mut clauses = window(
        &mut sql,
        "pd.created_at",
        "pd.decision_id",
        RANK_DECISION,
        filter,
        after,
    );
    if let Some(channel) = &filter.channel {
        clauses += &format!(
            " AND pd.input_facts->>'agent_channel' = {}",
            sql.bind(channel.clone())
        );
    }
    let limit = sql.bind(limit as i64);
    // Only an AI approval counts as the decision's approval: a person's own
    // request that names the decision must not hide a refusal from the log.
    let rows = observe::query_all(
        tx,
        sql.finish(&format!(
            "SELECT pd.decision_id::text AS decision_id, pd.created_at AS at, \
                    pd.command_type AS operation, pd.outcome::text AS outcome, \
                    pd.principal::text AS principal, \
                    pd.input_facts->>'agent_channel' AS channel \
             FROM policy_decisions pd \
             WHERE pd.entity_id = {entity} AND pd.channel = 'MCP' \
               AND pd.input_facts ? 'agent_channel' \
               AND NOT EXISTS (SELECT 1 FROM approvals a \
                               WHERE a.policy_versions->>'policy_decision_id' = pd.decision_id::text \
                                 AND a.entity_id = pd.entity_id \
                                 AND a.proposal_ref LIKE 'copilot:%' AND a.request_channel = 'MCP')\
               {clauses} \
             ORDER BY pd.created_at DESC, pd.decision_id DESC LIMIT {limit}"
        )),
    )
    .await?;
    rows.iter()
        .map(|row| {
            Ok(Raw::Decision(DecisionRaw {
                decision_id: decode_uuid(row, "decision_id")?,
                at: row.try_get("", "at")?,
                operation: row.try_get("", "operation")?,
                outcome: row.try_get("", "outcome")?,
                principal: decode_json(row, "principal")?,
                channel: row.try_get("", "channel")?,
            }))
        })
        .collect()
}

/// The ungated tools as an SQL list of literals, written as the partial index
/// of migration 000170 writes it so the planner can prove the index applies.
/// The names are compile-time identifiers (`[a-z_]`, checked by a test).
fn ungated_tool_list() -> String {
    UNGATED_MUTATION_TOOLS
        .iter()
        .map(|tool| format!("'{tool}'"))
        .collect::<Vec<_>>()
        .join(", ")
}

async fn tools_after(
    tx: &DatabaseTransaction,
    tenant_id: Uuid,
    filter: &Filter,
    after: Option<&Position>,
    limit: usize,
) -> Result<Vec<Raw>, CommandError> {
    // A tool call records no channel, so a channel filter matches none.
    if !wanted(filter, Source::Tool) || filter.channel.is_some() {
        return Ok(Vec::new());
    }
    let mut sql = Sql::new();
    let tenant = sql.uuid(tenant_id);
    let clauses = window(&mut sql, "created_at", "id", RANK_TOOL, filter, after);
    let limit = sql.bind(limit as i64);
    let listed = ungated_tool_list();
    let rows = observe::query_all(
        tx,
        sql.finish(&format!(
            "SELECT id::text AS audit_id, created_at AS at, operation_ref AS tool, \
                    user_id::text AS user_id \
             FROM ai_action_audit \
             WHERE tenant_id = {tenant} AND action_kind = 'TOOL_INVOKED' \
               AND operation_ref IN ({listed}){clauses} \
             ORDER BY created_at DESC, id DESC LIMIT {limit}"
        )),
    )
    .await?;
    rows.iter()
        .map(|row| {
            Ok(Raw::Tool(ToolRaw {
                audit_id: decode_uuid(row, "audit_id")?,
                at: row.try_get("", "at")?,
                tool: row.try_get("", "tool")?,
                user_id: decode_uuid(row, "user_id")?,
            }))
        })
        .collect()
}

/// The next stretch of the merged listing after `after`, at most `chunk` rows,
/// and whether the listing ends with it. Taking the first `chunk` of the three
/// sources' next `chunk` rows each is exactly the next `chunk` of the merged
/// listing: a source that returned fewer rows has no more, and a source that
/// returned a full chunk has nothing before its last row left unread.
async fn next_chunk(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    filter: &Filter,
    after: Option<&Position>,
    chunk: usize,
) -> Result<(Vec<Raw>, bool), CommandError> {
    let mut rows = approvals_after(tx, ctx.entity_id(), filter, after, chunk).await?;
    let mut full = rows.len() >= chunk;
    for more in [
        decisions_after(tx, ctx.entity_id(), filter, after, chunk).await?,
        tools_after(tx, ctx.tenant_id(), filter, after, chunk).await?,
    ] {
        full |= more.len() >= chunk;
        rows.extend(more);
    }
    rows.sort_by_key(|r| r.position().order());
    if full {
        rows.truncate(chunk);
    }
    Ok((rows, !full))
}

// ---------------------------------------------------------------------------
// Classification
// ---------------------------------------------------------------------------

/// One entry the caller may see and the filters admit.
#[derive(Debug, Clone)]
struct Entry {
    position: Position,
    outcome: Outcome,
    raw: Raw,
    /// "Withdrawn" rather than "Expired" for a revoked approval.
    withdrawn: bool,
}

/// What a scan has learned about the records of the entries it kept, so
/// rendering a page needs no second read of them.
#[derive(Default)]
struct Learned {
    facts: Facts,
    followups: Followups,
    /// The approvals that are done for you.
    eligible: HashSet<Uuid>,
}

/// Which of these approvals are done for you: [`ELIGIBLE`] restricted to them.
async fn eligible_among(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    ids: &[Uuid],
) -> Result<HashSet<Uuid>, CommandError> {
    if ids.is_empty() {
        return Ok(HashSet::new());
    }
    let rows = observe::query_all(
        tx,
        statement(
            &format!(
                "SELECT a.approval_id::text AS approval_id {ELIGIBLE} \
                 AND a.approval_id = ANY($2::uuid[])"
            ),
            vec![entity_id.to_string().into(), uuid_array(ids)],
        ),
    )
    .await?;
    rows.iter().map(|r| decode_uuid(r, "approval_id")).collect()
}

/// Classify one chunk: what the caller may not see is dropped, the outcome is
/// derived, and the outcome filter applied. Records of the kept entries are
/// read once for the whole chunk.
async fn classify(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    filter: &Filter,
    chunk: Vec<Raw>,
    learned: &mut Learned,
) -> Result<Vec<Entry>, CommandError> {
    let seen: Vec<Raw> = chunk
        .into_iter()
        .filter(|raw| match raw {
            Raw::Approval(a) => visible(ctx, &a.operation, &a.decision_principal),
            Raw::Decision(d) => visible(ctx, &d.operation, &d.principal),
            Raw::Tool(t) => tool_visible(ctx, &t.tool),
        })
        .collect();

    let approvals: Vec<&ApprovalRaw> = seen
        .iter()
        .filter_map(|raw| match raw {
            Raw::Approval(a) if a.state == "APPROVED" => Some(a.as_ref()),
            _ => None,
        })
        .collect();
    let ids: Vec<Uuid> = approvals.iter().map(|a| a.approval_id).collect();
    let eligible = eligible_among(tx, ctx.entity_id(), &ids).await?;
    let targets: Vec<(Kind, Uuid)> = approvals
        .iter()
        .filter(|a| eligible.contains(&a.approval_id))
        .filter_map(|a| target_of(&a.operation, a.source_id.as_deref(), &a.business_ids))
        .collect();
    let eligible_ids: Vec<Uuid> = eligible.iter().copied().collect();
    learned
        .facts
        .merge(facts(tx, ctx.entity_id(), &targets).await?);
    learned
        .followups
        .extend(followups(tx, &eligible_ids).await?);
    learned.eligible.extend(eligible.iter().copied());

    let mut entries = Vec::new();
    for raw in seen {
        let position = raw.position();
        let (outcome, withdrawn) = match &raw {
            Raw::Approval(a) => {
                let base = classify_approval(&ApprovalFacts {
                    state: &a.state,
                    expires_at: a.expires_at,
                    now: a.now,
                    receipt_state: a.receipt_state.as_deref(),
                    decided_by_policy: a.step_policy,
                    eligible: eligible.contains(&a.approval_id),
                    decision_reason: a.decision_reason.as_deref(),
                });
                let outcome = if base == Outcome::DoneOnItsOwn {
                    let target = target_of(&a.operation, a.source_id.as_deref(), &a.business_ids);
                    let compensation =
                        target.and_then(|(_, record)| learned.facts.compensated.get(&record));
                    let undone = learned
                        .followups
                        .get(&a.approval_id)
                        .is_some_and(|list| list.iter().any(|(kind, _, _)| kind == "UNDONE"));
                    match compensated_state(target, compensation, undone) {
                        Some(("undone", _)) => Outcome::Undone,
                        Some(_) => Outcome::ReversedSeparately,
                        None => Outcome::DoneOnItsOwn,
                    }
                } else {
                    base
                };
                (outcome, outcome == Outcome::Expired && a.state == "REVOKED")
            }
            Raw::Decision(d) => (classify_decision(&d.outcome), false),
            Raw::Tool(_) => (Outcome::ChangedWithoutReview, false),
        };
        if filter.outcome.is_some_and(|wanted| wanted != outcome) {
            continue;
        }
        entries.push(Entry {
            position,
            outcome,
            raw,
            withdrawn,
        });
    }
    Ok(entries)
}

// ---------------------------------------------------------------------------
// The read
// ---------------------------------------------------------------------------

/// `ai_activity`: the AI's write attempts in this workspace, newest first, for
/// what the caller may see, filtered by outcome, channel and date range, paged
/// by an opaque cursor. `{items, next_cursor}`; `next_cursor` is present
/// whenever more may follow, and a page can hold fewer than `limit` items while
/// it is (a filter that matches rarely): follow the cursor until it is absent.
pub async fn ai_activity(
    tx: &DatabaseTransaction,
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    filter: &Filter,
    limit: usize,
    cursor: Option<Position>,
    scan: Scan,
) -> Result<Value, CommandError> {
    let limit = limit.clamp(1, MAX_PAGE);
    let chunk = scan.chunk.max(1);
    let mut learned = Learned::default();
    let mut kept: Vec<Entry> = Vec::new();
    let mut after = cursor;
    let mut scanned = 0usize;
    let mut resume: Option<Position> = None;
    loop {
        let (rows, exhausted) = next_chunk(tx, ctx, filter, after.as_ref(), chunk).await?;
        scanned += rows.len();
        let frontier = rows.last().map(Raw::position);
        kept.extend(classify(tx, ctx, filter, rows, &mut learned).await?);
        if kept.len() > limit || exhausted {
            break;
        }
        after = frontier;
        if scanned >= scan.budget {
            resume = frontier;
            break;
        }
    }
    let next_cursor = if kept.len() > limit {
        kept.truncate(limit);
        kept.last().map(|e| e.position.encode())
    } else {
        resume.map(|p| p.encode())
    };
    let items = render(tx, registry, ctx, &kept, &learned).await?;
    Ok(json!({"items": items, "next_cursor": next_cursor}))
}

fn user_of(principal: &Value) -> Option<Uuid> {
    (principal.get("kind").and_then(Value::as_str) == Some("USER"))
        .then(|| {
            principal
                .get("id")
                .and_then(Value::as_str)
                .and_then(|s| Uuid::parse_str(s).ok())
        })
        .flatten()
}

fn named(words: &str, who: Option<Uuid>, names: &HashMap<Uuid, String>) -> String {
    match who.and_then(|id| names.get(&id)) {
        Some(name) => format!("{words} by {name}"),
        None => words.to_string(),
    }
}

/// Build the entries of one page.
async fn render(
    tx: &DatabaseTransaction,
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    entries: &[Entry],
    learned: &Learned,
) -> Result<Vec<Value>, CommandError> {
    let entity_id = ctx.entity_id();
    let approval_ids: Vec<Uuid> = entries
        .iter()
        .filter_map(|e| match &e.raw {
            Raw::Approval(a) => Some(a.approval_id),
            _ => None,
        })
        .collect();
    let approvals: HashMap<Uuid, _> = approval::get_many(tx, entity_id, &approval_ids)
        .await?
        .into_iter()
        .map(|a| (a.approval_id, a))
        .collect();
    let mut decision_ids: Vec<Uuid> = approvals
        .values()
        .filter_map(readable::decision_id_of)
        .collect();
    decision_ids.extend(entries.iter().filter_map(|e| match &e.raw {
        Raw::Decision(d) => Some(d.decision_id),
        _ => None,
    }));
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

    let mut people: HashSet<Uuid> = HashSet::new();
    for entry in entries {
        match &entry.raw {
            Raw::Approval(a) => {
                people.extend(a.step_user);
                people.extend(
                    approvals
                        .get(&a.approval_id)
                        .and_then(|r| user_of(&r.requester)),
                );
            }
            Raw::Decision(d) => people.extend(user_of(&d.principal)),
            Raw::Tool(t) => {
                people.insert(t.user_id);
            }
        }
    }
    for (_, who, _) in learned.followups.values().flatten() {
        people.insert(*who);
    }
    for compensation in learned.facts.compensated.values() {
        people.extend(compensation.by());
    }
    let names = names(registry, entity_id, &people).await?;

    let mut items = Vec::with_capacity(entries.len());
    for entry in entries {
        let mut item = Map::new();
        item.insert("at".into(), iso(Some(entry.position.at())));
        item.insert("outcome".into(), json!(entry.outcome.code()));
        for field in [
            "approval_id",
            "decision_id",
            "audit_id",
            "readable",
            "rule",
            "channel",
            "amount",
            "currency",
            "record",
            "decided",
            "ran_at",
            "reviewed",
            "undone",
            "compensated",
            "undo",
            "note",
        ] {
            item.insert(field.into(), Value::Null);
        }
        item.insert("grouped".into(), json!(false));
        match &entry.raw {
            Raw::Approval(a) => {
                let row = approvals.get(&a.approval_id);
                let decision = row
                    .and_then(readable::decision_id_of)
                    .and_then(|id| decisions.get(&id));
                let set_rules = decision
                    .and_then(|d| d.policy_set_id)
                    .and_then(|set| rules.get(&set))
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let (readable_change, rule) = row
                    .map(|r| readable::approval_words(r, decision, set_rules))
                    .unwrap_or((Value::Null, Value::Null));
                // A private note's text never goes into the shared row.
                let private = visibility_of(&a.operation) == Visibility::OwnerOnly;
                let headline = readable_change
                    .get("headline")
                    .and_then(Value::as_str)
                    .filter(|_| !private)
                    .map_or_else(|| operation_words(&a.operation), str::to_string);
                let target = target_of(&a.operation, a.source_id.as_deref(), &a.business_ids);
                let outcome_words = match entry.outcome {
                    Outcome::ReversedSeparately => target
                        .map_or(entry.outcome.words(), |(kind, _)| kind.separately().1)
                        .to_string(),
                    Outcome::Approved | Outcome::Rejected => {
                        named(entry.outcome.words(), a.step_user, &names)
                    }
                    Outcome::Expired if entry.withdrawn => "Withdrawn".to_string(),
                    other => other.words().to_string(),
                };
                item.insert("kind".into(), json!("approval"));
                item.insert("key".into(), json!(format!("approval:{}", a.approval_id)));
                item.insert("approval_id".into(), json!(a.approval_id.to_string()));
                item.insert("operation".into(), json!(a.operation));
                item.insert(
                    "operation_words".into(),
                    json!(operation_words(&a.operation)),
                );
                item.insert("headline".into(), json!(headline));
                item.insert("outcome_words".into(), json!(outcome_words));
                item.insert(
                    "amount".into(),
                    row.and_then(|r| r.amount.clone())
                        .filter(|_| !private)
                        .map_or(Value::Null, Value::String),
                );
                item.insert(
                    "currency".into(),
                    row.and_then(|r| r.currency.clone())
                        .filter(|_| !private)
                        .map_or(Value::Null, Value::String),
                );
                let channel = a.channel.as_deref().unwrap_or("");
                item.insert(
                    "channel".into(),
                    a.channel.as_deref().map_or(Value::Null, |c| json!(c)),
                );
                item.insert("channel_words".into(), json!(channel_words(channel)));
                item.insert(
                    "readable".into(),
                    if private {
                        Value::Null
                    } else {
                        readable_change
                    },
                );
                item.insert("rule".into(), rule);
                item.insert(
                    "started_by".into(),
                    person(row.and_then(|r| user_of(&r.requester)), &names),
                );
                item.insert(
                    "decided".into(),
                    match a.step_user {
                        Some(who)
                            if matches!(
                                entry.outcome,
                                Outcome::Approved | Outcome::ApprovedNotRun | Outcome::Rejected
                            ) =>
                        {
                            json!({"by": person(Some(who), &names), "at": iso(a.step_at)})
                        }
                        _ => Value::Null,
                    },
                );
                item.insert("ran_at".into(), iso(a.ran_at));
                if learned.eligible.contains(&a.approval_id) {
                    // The five fields Done for you carries, for the same write.
                    standing(
                        &mut item,
                        ctx,
                        target,
                        &learned.facts,
                        learned.followups.get(&a.approval_id),
                        &names,
                    );
                } else if let Some((kind, id)) =
                    target.filter(|_| a.receipt_state.as_deref() == Some("SUCCEEDED"))
                {
                    item.insert(
                        "record".into(),
                        json!({"kind": kind.compensating_record(), "id": id.to_string()}),
                    );
                }
            }
            Raw::Decision(d) => {
                let decision = decisions.get(&d.decision_id);
                let set_rules = decision
                    .and_then(|row| row.policy_set_id)
                    .and_then(|set| rules.get(&set))
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let rule = decision
                    .filter(|_| entry.outcome == Outcome::Refused)
                    .map(|row| {
                        readable::rule_words(
                            &d.operation,
                            reach_registry::review_for_op(&d.operation),
                            row,
                            &json!({}),
                            set_rules,
                        )
                        .to_value()
                    })
                    .unwrap_or(Value::Null);
                let fact = |key: &str| {
                    decision
                        .and_then(|row| row.input_facts.get(key))
                        .and_then(Value::as_str)
                        .map_or(Value::Null, |s| json!(s))
                };
                let channel = d.channel.as_deref().unwrap_or("");
                item.insert("kind".into(), json!("decision"));
                item.insert("key".into(), json!(format!("decision:{}", d.decision_id)));
                item.insert("decision_id".into(), json!(d.decision_id.to_string()));
                item.insert("operation".into(), json!(d.operation));
                item.insert(
                    "operation_words".into(),
                    json!(operation_words(&d.operation)),
                );
                item.insert("headline".into(), json!(operation_words(&d.operation)));
                item.insert("outcome_words".into(), json!(entry.outcome.words()));
                item.insert("amount".into(), fact("amount"));
                item.insert("currency".into(), fact("currency"));
                item.insert(
                    "channel".into(),
                    d.channel.as_deref().map_or(Value::Null, |c| json!(c)),
                );
                item.insert("channel_words".into(), json!(channel_words(channel)));
                item.insert("rule".into(), rule);
                item.insert("started_by".into(), person(user_of(&d.principal), &names));
                item.insert("grouped".into(), json!(true));
                item.insert("note".into(), json!(GROUPED_WORDS));
            }
            Raw::Tool(t) => {
                let words = tool_words(&t.tool);
                let lowered = {
                    let mut chars = words.chars();
                    chars
                        .next()
                        .map(|first| first.to_lowercase().chain(chars).collect::<String>())
                        .unwrap_or_default()
                };
                item.insert("kind".into(), json!("tool"));
                item.insert("key".into(), json!(format!("tool:{}", t.audit_id)));
                item.insert("audit_id".into(), json!(t.audit_id.to_string()));
                item.insert("operation".into(), json!(t.tool));
                item.insert("operation_words".into(), json!(words));
                item.insert(
                    "headline".into(),
                    json!(format!("Changed without review: {lowered}")),
                );
                item.insert("outcome_words".into(), json!(entry.outcome.words()));
                item.insert("channel_words".into(), json!("a tool call"));
                item.insert("started_by".into(), person(Some(t.user_id), &names));
                item.insert("note".into(), json!(TOOL_NOT_RECORDED));
                item.insert(
                    "undo".into(),
                    json!({"available": false, "reason": "not_recorded", "words": TOOL_NO_UNDO}),
                );
            }
        }
        items.push(Value::Object(item));
    }
    Ok(items)
}

#[cfg(test)]
#[path = "log_tests.rs"]
mod tests;
