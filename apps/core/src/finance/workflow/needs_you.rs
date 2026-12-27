//! Needs you (AI-first surface, requirements 2.1 to 2.10): everything that waits
//! for one person, from one server read.
//!
//! Five sources feed it, each answering for the caller only:
//!
//! | Source | Who sees it |
//! |---|---|
//! | workflow approvals in `REQUESTED` | the members the approval's `approver_spec` admits ([`approval::eligibility`], the rule the decision command enforces); the requester under separation of duties sees it with no buttons |
//! | open work items | the members who can act on them ([`actable`]) |
//! | proposals from the caller's own chats | their owner |
//! | the caller's own automatic runs that need a person | their owner |
//! | pending AI suggestions | workspace members, as before |
//!
//! Each underlying thing appears once ([`merge`]): an approval and the work item
//! created with it are one row, and a proposal and the held approval it produced
//! are one row. A held AI approval is never offered for approval: nothing would
//! run the write, so it is Reject only, with "Ask Copilot to do it" (requirement
//! 2.9, [`approval::is_held_ai`]). An AI approval is a row only for a member who
//! may see that write, by the activity log's own visibility rule
//! ([`activity::visible`], requirement 6.4): a private memory note is its
//! owner's alone, a tax write needs `tax:read` and a ledger write `ledger:read`.
//!
//! The read is pure reads in the caller's tenant read transaction, a fixed
//! number of statements whatever the number of items. Every source is read up to
//! a bound ([`SOURCE_CAP`]), folded, ordered `(created_at DESC, key)` and then
//! paged in memory, so a page never depends on which source an item came from.

use std::collections::{HashMap, HashSet};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend, Statement};
use serde::{Serialize, Serializer};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::copilot::conversations::store as conversations;
use crate::copilot::conversations::types::{
    ProposalStatus, RunStatus, TriggerKind, TriggerRunFilter, TriggerRunItem,
};
use crate::copilot::models::Suggestion;
use crate::copilot::store as copilot_store;
use crate::db::DbRegistry;
use crate::finance::authorization::{Principal, ResolvedExecutionContext};
use crate::finance::commands::authority;
use crate::finance::commands::error::CommandError;
use crate::finance::copilot::activity;
use crate::finance::copilot::reach::registry;
use crate::finance::copilot::reach::Review;
use crate::finance::copilot::readable;
use crate::finance::workflow::approval::{self, Eligibility};
use crate::finance::workflow::types::{ApprovalRow, WorkItemRow, WorkItemStatus};
use crate::finance::workflow::{policy, workitem};
use crate::render::format_utc_isoformat;

pub const DEFAULT_PAGE: usize = 50;
pub const MAX_PAGE: usize = 200;

/// The most rows one source contributes to a read, newest first. Needs you is
/// the queue of what is waiting now; a workspace with more than this waiting in
/// one source is shown its newest.
pub const SOURCE_CAP: i64 = 500;

/// Failed and lapsed automatic runs stay listed this long. A run that waits for
/// review is always listed, because it expires on its own.
pub const TRIGGER_RUN_WINDOW_DAYS: i64 = 7;

/// The reason a held AI approval gives for having no Approve.
pub const HELD_AI_WHY: &str = "Approving here would not run it";
/// What a person who requested an approval under separation of duties reads.
pub const SOD_WHY: &str = "Another person must decide this";

// ---------------------------------------------------------------------------
// The item
// ---------------------------------------------------------------------------

/// What kind of thing an item is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Approval,
    WorkItem,
    ChatProposal,
    TriggerRun,
    Suggestion,
}

/// How an inline decision is made: the existing command or route for the kind,
/// and the id it takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Action {
    /// `workflow.approval.decide`, `payables.bill.decide`,
    /// `copilot.proposal.approve`, `copilot.proposal.reject`,
    /// `copilot.suggestion.accept` or `agent.suggestion.reject`.
    pub via: &'static str,
    pub id: String,
}

/// A record in the workspace, by kind and id: the shape of a context reference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RecordRef {
    pub kind: String,
    pub id: String,
}

/// Where the underlying record lives, by kind (the client maps it to a screen).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Open {
    pub href_kind: String,
    pub id: Option<String>,
}

/// What a person can do about an item from the list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Decide {
    /// Approve or reject here, through the existing path for the kind.
    Inline { approve: Action, reject: Action },
    /// Reject here; approving is not on offer, and `why` says so.
    /// `ask_copilot` opens Copilot with the item as context, where a person's
    /// own approval of a new proposal runs through the gate.
    RejectOnly {
        why: String,
        reject: Action,
        ask_copilot: Option<RecordRef>,
    },
    /// The decision belongs to the record's own screen.
    OpenRecord {
        href_kind: String,
        id: Option<String>,
    },
    /// Nothing to decide from here, and `why`.
    #[serde(rename = "none")]
    NoDecision { why: String },
}

/// Why an item waits, as a stable code and words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Waiting {
    /// `floor_rule`, `review_always`, `policy_hold`, `approval`, `work_item`,
    /// `proposal`, `extraction_check`, `suggestion`, `failed` or `expired`.
    pub code: &'static str,
    pub words: String,
}

fn ts<S: Serializer>(at: &DateTime<Utc>, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&format_utc_isoformat(*at))
}

fn opt_ts<S: Serializer>(at: &Option<DateTime<Utc>>, s: S) -> Result<S::Ok, S::Error> {
    match at {
        Some(at) => s.serialize_str(&format_utc_isoformat(*at)),
        None => s.serialize_none(),
    }
}

/// One row of Needs you.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NeedItem {
    /// Unique across kinds: `approval:<id>`, `work_item:<id>`, `proposal:<id>`,
    /// `trigger:<run id>` or `suggestion:<id>`.
    pub key: String,
    pub kind: Kind,
    /// The id of the underlying record.
    pub id: String,
    /// What is being asked, in words.
    pub title: String,
    /// Why or what, when the record says so.
    pub detail: Option<String>,
    /// Who or what asked: a person's name, "Copilot in your chat", "Copilot,
    /// automatically", "An automation".
    pub who: String,
    #[serde(serialize_with = "ts")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "opt_ts")]
    pub expires_at: Option<DateTime<Utc>>,
    /// A money string, never parsed.
    pub amount: Option<String>,
    pub currency: Option<String>,
    /// What an AI write changes, in words, when the server recorded it.
    pub readable: Value,
    /// The rule that held, allowed or refused it, in words.
    pub rule: Value,
    pub waiting_reason: Waiting,
    pub decide: Decide,
    /// Where the underlying record lives.
    pub open: Option<Open>,
    /// The record Copilot can be opened on for this item.
    pub record: Option<RecordRef>,
}

/// An item with the other keys it is also known by, and how specific it is.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub item: NeedItem,
    /// Keys of the same underlying thing: an approval's work item
    /// (`work_item:<id>`) and the chat proposal behind it (`proposal:<id>`).
    pub also: Vec<String>,
    /// Which row wins when two are the same thing: the more specific one
    /// (a proposal over its approval over its work item).
    pub rank: u8,
}

pub const RANK_WORK_ITEM: u8 = 1;
pub const RANK_APPROVAL: u8 = 2;
pub const RANK_PROPOSAL: u8 = 3;

// ---------------------------------------------------------------------------
// The merge (requirements 2.1, 2.4)
// ---------------------------------------------------------------------------

/// A position in the `(created_at DESC, key)` listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Position {
    micros: i64,
    key: String,
}

impl Position {
    pub fn of(item: &NeedItem) -> Position {
        Position {
            micros: item.created_at.timestamp_micros(),
            key: item.key.clone(),
        }
    }

    /// A position by its parts, for a caller that merges several lists into
    /// one (the firm inbox reads one list per workspace). An empty `key` is
    /// the position before every item created at `micros`.
    pub fn at(micros: i64, key: impl Into<String>) -> Position {
        Position {
            micros,
            key: key.into(),
        }
    }

    pub fn encode(&self) -> String {
        URL_SAFE_NO_PAD.encode(format!("{}|{}", self.micros, self.key))
    }

    /// `None` for anything this module did not write.
    pub fn parse(raw: &str) -> Option<Position> {
        let bytes = URL_SAFE_NO_PAD.decode(raw).ok()?;
        let text = String::from_utf8(bytes).ok()?;
        let (micros, key) = text.split_once('|')?;
        if key.is_empty() {
            return None;
        }
        Some(Position {
            micros: micros.parse().ok()?,
            key: key.to_string(),
        })
    }

    /// Does `item` come after this position?
    fn precedes(&self, item: &NeedItem) -> bool {
        let at = Position::of(item);
        (std::cmp::Reverse(at.micros), at.key.as_str())
            > (std::cmp::Reverse(self.micros), self.key.as_str())
    }
}

/// One page of the merged list.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub items: Vec<NeedItem>,
    /// The cursor of the next page, when there is one.
    pub next: Option<Position>,
    /// Every item in the list, not only this page.
    pub count: usize,
}

/// Fold candidates that are the same thing into one, keeping the most specific
/// (highest rank, then the smallest key). Two candidates are the same thing
/// when they share a key or an `also` key, directly or through a third.
fn fold(candidates: Vec<Candidate>) -> Vec<NeedItem> {
    let mut parent: Vec<usize> = (0..candidates.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let mut owner: HashMap<&str, usize> = HashMap::new();
    for (i, c) in candidates.iter().enumerate() {
        for name in std::iter::once(c.item.key.as_str()).chain(c.also.iter().map(String::as_str)) {
            match owner.get(name) {
                Some(&j) => {
                    let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                    if a != b {
                        parent[a] = b;
                    }
                }
                None => {
                    owner.insert(name, i);
                }
            }
        }
    }
    let mut best: HashMap<usize, usize> = HashMap::new();
    for i in 0..candidates.len() {
        let r = root(&mut parent, i);
        let better = match best.get(&r) {
            None => true,
            Some(&j) => {
                (
                    candidates[i].rank,
                    std::cmp::Reverse(&candidates[i].item.key),
                ) > (
                    candidates[j].rank,
                    std::cmp::Reverse(&candidates[j].item.key),
                )
            }
        };
        if better {
            best.insert(r, i);
        }
    }
    let winners: HashSet<usize> = best.into_values().collect();
    candidates
        .into_iter()
        .enumerate()
        .filter(|(i, _)| winners.contains(i))
        .map(|(_, c)| c.item)
        .collect()
}

/// Merge the candidates of every source into the one ordered list and cut one
/// page from it: fold the same thing into one row, order `(created_at DESC,
/// key)`, drop what the cursor has passed, take `limit`. A pure function, so the
/// pages of any limit concatenate to the whole list with no duplicate and no gap.
pub fn merge(candidates: Vec<Candidate>, after: Option<&Position>, limit: usize) -> Page {
    let mut items = fold(candidates);
    items.sort_by(|a, b| {
        (std::cmp::Reverse(a.created_at.timestamp_micros()), &a.key)
            .cmp(&(std::cmp::Reverse(b.created_at.timestamp_micros()), &b.key))
    });
    let count = items.len();
    let limit = limit.max(1);
    let mut rest: Vec<NeedItem> = items
        .into_iter()
        .filter(|item| after.is_none_or(|p| p.precedes(item)))
        .collect();
    let next = (rest.len() > limit).then(|| Position::of(&rest[limit - 1]));
    rest.truncate(limit);
    Page {
        items: rest,
        next,
        count,
    }
}

// ---------------------------------------------------------------------------
// Work items the caller can act on (requirement 2.10)
// ---------------------------------------------------------------------------

/// The operation names an item's `available_actions` mention. An entry is an
/// operation name, a free verb ("acknowledge", "renew") or an object whose
/// `command_type` is an operation name.
fn action_names(available: &Value) -> Vec<&str> {
    available
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| match entry {
                    Value::String(name) => Some(name.as_str()),
                    Value::Object(o) => o.get("command_type").and_then(Value::as_str),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Can `ctx` act on this work item now? It is `OPEN` or `BLOCKED`; not snoozed
/// past `now`; not claimed by someone else under an unexpired lease; and either
/// none of its `available_actions` names a registered operation (a free verb
/// every member may see) or the caller holds the capability of at least one that
/// does. A registered operation that names no static capability is open to every
/// member at the boundary, so it counts as held.
pub fn actable(ctx: &ResolvedExecutionContext, item: &WorkItemRow, now: DateTime<Utc>) -> bool {
    if !matches!(item.status, WorkItemStatus::Open | WorkItemStatus::Blocked) {
        return false;
    }
    if item.snoozed_until.is_some_and(|until| until > now) {
        return false;
    }
    if !item.claimed_by.is_null() {
        let mine = item.claimed_by.get("id").and_then(Value::as_str)
            == Some(ctx.principal().id().to_string().as_str());
        if !mine && item.lease_expiry.is_some_and(|expiry| expiry > now) {
            return false;
        }
    }
    let registered: Vec<_> = action_names(&item.available_actions)
        .into_iter()
        .filter_map(authority::policy_for)
        .collect();
    registered.is_empty()
        || registered.iter().any(|policy| {
            policy.capabilities.is_empty()
                || policy
                    .capabilities
                    .iter()
                    .any(|cap| ctx.has_capability(cap))
        })
}

// ---------------------------------------------------------------------------
// Words
// ---------------------------------------------------------------------------

fn humanize(raw: &str) -> String {
    let spaced = raw.replace(['_', '-'], " ");
    let spaced = spaced.trim().to_lowercase();
    let mut chars = spaced.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => raw.to_string(),
    }
}

fn clean(text: Option<&str>) -> Option<String> {
    text.map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

fn string_at(value: &Value, key: &str) -> Option<String> {
    clean(value.get(key).and_then(Value::as_str))
}

/// What the approval's preview says in a line, for a row with no readable change.
fn preview_text(preview: &Value) -> Option<String> {
    ["summary", "description", "memo", "title", "reason"]
        .iter()
        .find_map(|key| string_at(preview, key))
}

/// The readable change when the stored preview is one (it has a headline).
fn readable_of(preview: &Value) -> Value {
    match preview.get("headline") {
        Some(Value::String(h)) if !h.trim().is_empty() => preview.clone(),
        _ => Value::Null,
    }
}

fn failure_words(code: Option<&str>) -> &'static str {
    match code.unwrap_or_default() {
        "provider_unavailable" => "The AI service could not be reached.",
        "provider_timeout" => "The AI service took too long to answer.",
        "model_not_configured" => "No AI model is set up for this workspace.",
        "invalid_model_response" => "The AI gave an answer that could not be used.",
        "ai_record_unavailable" => "The AI call could not be recorded, so it was not made.",
        "ai_blocked" => "AI has been turned off for the person this runs as.",
        "ai_content_blocked" => "A content check stopped the AI call.",
        "ai_check_unavailable" => "Content could not be checked, so the AI call was not made.",
        "budget_exceeded" => "The task used up its allowance before it finished.",
        "deadline_exceeded" => "The task took too long and was stopped.",
        "interrupted" => "The task was interrupted before it finished.",
        "trigger_owner_unauthorized" => "The person who turned this on no longer has access.",
        "trigger_tenant_unsupported" => "Automatic tasks are not available for this workspace.",
        "execution_unknown" => {
            "An approved change could not be confirmed. Check the records before you try again."
        }
        "stale_proposal" => "The draft was out of date by the time it was reviewed.",
        _ => {
            "Something went wrong. Open the conversation to see what finished before you try again."
        }
    }
}

fn trigger_kind_words(kind: TriggerKind) -> &'static str {
    match kind {
        TriggerKind::DocumentRegistered => "supplier bill uploaded",
        TriggerKind::BankImportCommitted => "bank import",
        TriggerKind::DailySweep => "daily review",
        TriggerKind::TaxReturnPrep => "GST return",
    }
}

/// What an automatic run needs from a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attention {
    /// It drafted a change that waits for review.
    Awaiting,
    /// It stopped with an error.
    Failed,
    /// Its draft lapsed before anyone reviewed it.
    Expired,
}

/// Whether (and why) an automatic run is something a person should look at. A
/// run that finished with nothing to decide, is still working or was cancelled
/// is not a task. A draft still `pending` after its expiry has lapsed, the
/// sweeper not having marked it yet, is read as expired: offering Approve on it
/// would be an action that cannot win (`resolve_proposal` decides only under
/// `expires_at > now`, which is also how the chat-proposal source is read).
pub fn attention(run: &TriggerRunItem, now: DateTime<Utc>) -> Option<Attention> {
    let proposal = run.proposal.as_ref();
    match (run.status, proposal.map(|p| p.status)) {
        (RunStatus::AwaitingApproval, Some(ProposalStatus::Pending)) => {
            let lapsed = proposal
                .and_then(|p| p.expires_at)
                .is_some_and(|expires| expires <= now);
            Some(if lapsed {
                Attention::Expired
            } else {
                Attention::Awaiting
            })
        }
        (RunStatus::Failed, _) => Some(Attention::Failed),
        (RunStatus::Completed, Some(ProposalStatus::Expired)) => Some(Attention::Expired),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// The sources
// ---------------------------------------------------------------------------

/// What kind of approval this is, and how it is decided from a list.
struct ApprovalKind {
    title: &'static str,
    inline: Option<Action>,
    open: Option<Open>,
}

fn approval_kind(row: &ApprovalRow) -> ApprovalKind {
    let op = row.operation.as_str();
    let source = row.source_kind.as_deref();
    let open = |href_kind: &str, id: Option<&String>| {
        Some(Open {
            href_kind: href_kind.to_string(),
            id: id.cloned(),
        })
    };
    if op.starts_with("payments.") || source == Some("payment_intents") {
        return ApprovalKind {
            title: "Approve a payment",
            inline: None,
            open: open("payment_approval", row.source_id.as_ref()),
        };
    }
    if op.starts_with("payables.bill.") || source == Some("ap_bills") {
        return ApprovalKind {
            title: "Approve a bill",
            inline: row.source_id.as_ref().map(|bill| Action {
                via: "payables.bill.decide",
                id: bill.clone(),
            }),
            open: open("bill", row.source_id.as_ref()),
        };
    }
    if op.starts_with("payroll.") {
        // Decided on the payroll screen only (`service::DECIDED_ELSEWHERE`).
        return ApprovalKind {
            title: "Approve a month's payroll",
            inline: None,
            open: open("payroll_run", row.source_id.as_ref()),
        };
    }
    if op.starts_with("expenses.") || source == Some("expense_claim") {
        return ApprovalKind {
            title: "Approve an expense claim",
            inline: None,
            open: open("expense_claims", None),
        };
    }
    if op.starts_with("procurement.") {
        // A purchase order's approval opens that order, where it is decided; any
        // other procurement approval opens the purchases list.
        let order = (source == Some("proc_purchase_orders"))
            .then_some(row.source_id.as_ref())
            .flatten();
        return ApprovalKind {
            title: "Approve a purchase",
            inline: None,
            open: match order {
                Some(po) => open("purchase_order", Some(po)),
                None => open("procurement", None),
            },
        };
    }
    let reopen = op == "close.period.reopen";
    ApprovalKind {
        title: if reopen {
            "Approve reopening a closed period"
        } else {
            "Approve a change"
        },
        inline: Some(Action {
            via: "workflow.approval.decide",
            id: row.approval_id.to_string(),
        }),
        open: reopen.then(|| Open {
            href_kind: "period_close".into(),
            id: None,
        }),
    }
}

/// Who asked, for an approval: a held AI write names Copilot (and the person it
/// acted for when that is known), a person is their name, and a service
/// principal is an automation.
fn approval_who(
    row: &ApprovalRow,
    me: Option<Uuid>,
    names: &HashMap<Uuid, String>,
    ai: bool,
) -> String {
    let requester = row
        .requester
        .get("id")
        .and_then(Value::as_str)
        .and_then(|s| Uuid::parse_str(s).ok());
    let service = row.requester.get("kind").and_then(Value::as_str) == Some("SERVICE_PRINCIPAL");
    let person = requester.filter(|_| !service).map(|id| {
        if Some(id) == me {
            "you".to_string()
        } else {
            names
                .get(&id)
                .cloned()
                .unwrap_or_else(|| "a team member".to_string())
        }
    });
    let subject = match (ai, person) {
        (true, Some(person)) => format!("Copilot, acting for {person}"),
        (true, None) => "Copilot".to_string(),
        (false, Some(person)) => person,
        (false, None) if service => "an automation".to_string(),
        (false, None) => "a team member".to_string(),
    };
    let mut chars = subject.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or(subject)
}

/// Why an approval waits.
fn approval_waiting(row: &ApprovalRow, ai: bool, rule: &Value) -> Waiting {
    if let Some(words) = readable::floor_words(&row.operation) {
        return Waiting {
            code: "floor_rule",
            words,
        };
    }
    if ai && registry::review_for_op(&row.operation) == Review::Always {
        return Waiting {
            code: "review_always",
            words: "This kind of change always needs a person".to_string(),
        };
    }
    if ai {
        return Waiting {
            code: "policy_hold",
            words: rule.get("text").and_then(Value::as_str).map_or_else(
                || "The workspace policy holds this for a person".to_string(),
                str::to_string,
            ),
        };
    }
    Waiting {
        code: "approval",
        words: "Waiting for your decision".to_string(),
    }
}

/// Everything read before approvals become items.
struct ApprovalFacts {
    decisions: std::collections::BTreeMap<Uuid, crate::finance::workflow::types::PolicyDecisionRow>,
    rules: std::collections::BTreeMap<Uuid, Vec<crate::finance::workflow::types::PolicyRuleRow>>,
    names: HashMap<Uuid, String>,
}

fn approval_candidate(
    ctx: &ResolvedExecutionContext,
    row: ApprovalRow,
    eligibility: &Eligibility,
    facts: &ApprovalFacts,
) -> Option<Candidate> {
    if matches!(eligibility, Eligibility::NotEligible) {
        return None;
    }
    let me = match ctx.principal() {
        Principal::User(id) => Some(id),
        Principal::ServicePrincipal(_) => None,
    };
    let ai = readable::is_ai_approval(&row);
    let decision = ai
        .then(|| readable::decision_id_of(&row))
        .flatten()
        .and_then(|id| facts.decisions.get(&id));
    let rules = decision
        .and_then(|d| d.policy_set_id)
        .and_then(|set| facts.rules.get(&set))
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let (readable_change, rule) = readable::approval_words(&row, decision, rules);
    let kind = approval_kind(&row);
    let held_ai = approval::is_held_ai(&row);
    let id = row.approval_id.to_string();
    // The activity log's visibility rule (requirement 6.4) governs the whole
    // row, not only the link to Copilot: a held private memory note, or a tax
    // write held for a member without `tax:read`, reads (summary, detail, rule)
    // and can be rejected only by someone who may see it.
    if ai
        && !activity::visible(
            ctx,
            &row.operation,
            decision.map_or(&Value::Null, |d| &d.principal),
        )
    {
        return None;
    }
    // Copilot can be opened on an AI write (visible, checked above) and on a bill
    // by its id.
    let ai_action = ai.then(|| RecordRef {
        kind: "ai_action".into(),
        id: id.clone(),
    });
    let decide = match eligibility {
        Eligibility::SodBlocked => Decide::NoDecision {
            why: SOD_WHY.to_string(),
        },
        _ if held_ai => Decide::RejectOnly {
            why: HELD_AI_WHY.to_string(),
            reject: Action {
                via: "workflow.approval.decide",
                id: id.clone(),
            },
            ask_copilot: ai_action.clone(),
        },
        _ => match (&kind.inline, &kind.open) {
            (Some(action), _) => Decide::Inline {
                approve: action.clone(),
                reject: action.clone(),
            },
            (None, Some(open)) => Decide::OpenRecord {
                href_kind: open.href_kind.clone(),
                id: open.id.clone(),
            },
            (None, None) => Decide::NoDecision {
                why: "Open the record to decide this".to_string(),
            },
        },
    };
    let record = if ai {
        ai_action
    } else if row.source_kind.as_deref() == Some("ap_bills") {
        row.source_id.as_ref().map(|bill| RecordRef {
            kind: "bill".into(),
            id: bill.clone(),
        })
    } else {
        None
    };
    let waiting = approval_waiting(&row, ai, &rule);
    let detail = readable_change
        .get("headline")
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| preview_text(&row.impact_preview));
    let mut also = Vec::new();
    if let Some(work) = row.work_item_id {
        also.push(format!("work_item:{work}"));
    }
    if let Some(proposal) = row
        .proposal_ref
        .as_deref()
        .and_then(|r| r.strip_prefix(approval::AI_PROPOSAL_REF_PREFIX))
        .and_then(|anchor| Uuid::parse_str(anchor).ok())
    {
        also.push(format!("proposal:{proposal}"));
    }
    let title = if ai {
        "Review a change Copilot wants to make"
    } else {
        kind.title
    };
    Some(Candidate {
        item: NeedItem {
            key: format!("approval:{id}"),
            kind: Kind::Approval,
            id,
            title: title.to_string(),
            detail,
            who: approval_who(&row, me, &facts.names, ai),
            created_at: row.created_at.unwrap_or(DateTime::UNIX_EPOCH),
            expires_at: row.expires_at,
            amount: row.amount.clone(),
            currency: row.currency.clone(),
            readable: readable_change,
            rule,
            waiting_reason: waiting,
            decide,
            open: kind.open,
            record,
        },
        also,
        rank: RANK_APPROVAL,
    })
}

/// What an item is about, in words a person can act on. The rest are named by
/// their key.
fn work_item_title(item: &WorkItemRow) -> String {
    let told = |name: &str| {
        item.safe_parameters
            .get(name)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
    };
    // One month by its name, a quarter by its label.
    let period = || {
        let one_month = item.safe_parameters.get("period_months") == Some(&Value::from(1));
        told("period_start")
            .filter(|_| one_month)
            .and_then(|month| {
                chrono::NaiveDate::parse_from_str(&format!("{month}-01"), "%Y-%m-%d").ok()
            })
            .map(|day| day.format("%b %Y").to_string())
            .or_else(|| told("period").map(str::to_string))
    };
    let gst = |what: &str| match (told("form"), period()) {
        (Some(form), Some(period)) => {
            // Stored as `GSTR3B`, printed on the portal as `GSTR-3B`.
            format!("{} for {period} {what}", form.replace("GSTR", "GSTR-"))
        }
        _ => format!("A GST return {what}"),
    };
    match item.title_key.as_str() {
        "workitem.bank.import.row_malformed" => {
            "A line of a bank statement could not be read".to_string()
        }
        "workitem.bank.import.unmapped_fields" => {
            "Some columns of a bank statement were not used".to_string()
        }
        "tax.return.ready" => gst("is ready to check"),
        "tax.return.due" => gst("is due"),
        "tax.return.overdue" => gst("is overdue"),
        key => humanize(key.rsplit('.').next().unwrap_or(key)),
    }
}

/// The statement line itself, for one that could not be read.
fn work_item_detail(item: &WorkItemRow) -> Option<String> {
    let raw = item.safe_parameters.get("raw_preview")?.as_str()?;
    let line = serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|v| v.get("line").and_then(Value::as_str).map(str::to_string));
    clean(line.as_deref())
}

fn work_item_candidate(item: WorkItemRow) -> Candidate {
    let title = work_item_title(&item);
    let detail = work_item_detail(&item);
    let id = item.work_item_id.to_string();
    let words = match item.reason_code.as_deref() {
        Some("malformed_source_row") => Some("Correct it in the file and import it again".into()),
        Some("unmapped_source_fields") => Some("Check that nothing you need is missing".into()),
        reason => reason.map(humanize),
    };
    let words = words.unwrap_or_else(|| "A person needs to look at this".to_string());
    Candidate {
        item: NeedItem {
            key: format!("work_item:{id}"),
            kind: Kind::WorkItem,
            id: id.clone(),
            title,
            detail,
            who: "Raised automatically".to_string(),
            created_at: item.created_at.unwrap_or(DateTime::UNIX_EPOCH),
            expires_at: item.due_at,
            amount: None,
            currency: None,
            readable: Value::Null,
            rule: Value::Null,
            waiting_reason: Waiting {
                code: "work_item",
                words,
            },
            decide: Decide::OpenRecord {
                href_kind: "work_item".into(),
                id: Some(id.clone()),
            },
            open: Some(Open {
                href_kind: "work_item".into(),
                id: Some(id),
            }),
            record: None,
        },
        also: Vec::new(),
        rank: RANK_WORK_ITEM,
    }
}

fn proposal_actions(id: &str) -> (Action, Action) {
    (
        Action {
            via: "copilot.proposal.approve",
            id: id.to_string(),
        },
        Action {
            via: "copilot.proposal.reject",
            id: id.to_string(),
        },
    )
}

fn proposal_candidate(p: conversations::PendingProposal) -> Candidate {
    let id = p.id.to_string();
    let preview = p.preview.unwrap_or(Value::Null);
    let readable_change = readable_of(&preview);
    let (approve, reject) = proposal_actions(&id);
    Candidate {
        item: NeedItem {
            key: format!("proposal:{id}"),
            kind: Kind::ChatProposal,
            id,
            title: "Review what Copilot proposed".to_string(),
            detail: string_at(&readable_change, "headline"),
            who: "Copilot in your chat".to_string(),
            created_at: p.created_at,
            expires_at: p.expires_at,
            amount: string_at(&readable_change, "amount"),
            currency: string_at(&readable_change, "currency"),
            readable: readable_change,
            rule: Value::Null,
            waiting_reason: Waiting {
                code: "proposal",
                words: "Copilot proposed this in your chat and is waiting for you".to_string(),
            },
            decide: Decide::Inline { approve, reject },
            open: Some(Open {
                href_kind: "conversation".into(),
                id: Some(p.conversation_id.to_string()),
            }),
            record: None,
        },
        also: Vec::new(),
        rank: RANK_PROPOSAL,
    }
}

fn trigger_candidate(run: TriggerRunItem, state: Attention) -> Candidate {
    let id = run.run_id.to_string();
    let open = Open {
        href_kind: "conversation".into(),
        id: Some(run.conversation_id.to_string()),
    };
    let proposal = run.proposal.clone();
    let headline = proposal.as_ref().and_then(|p| p.headline.clone());
    let expires_at = proposal.as_ref().and_then(|p| p.expires_at);
    let to_conversation = || Decide::OpenRecord {
        href_kind: open.href_kind.clone(),
        id: open.id.clone(),
    };
    let (title, detail, waiting, decide) = match state {
        Attention::Awaiting => (
            "Review what the AI drafted",
            headline,
            Waiting {
                code: "proposal",
                words: "Copilot drafted this automatically and is waiting for you".to_string(),
            },
            proposal.as_ref().map_or_else(to_conversation, |p| {
                let (approve, reject) = proposal_actions(&p.id.to_string());
                Decide::Inline { approve, reject }
            }),
        ),
        Attention::Failed => {
            let words = failure_words(run.error_code.as_deref());
            (
                "An automatic AI task failed",
                Some(words.to_string()),
                Waiting {
                    code: "failed",
                    words: words.to_string(),
                },
                to_conversation(),
            )
        }
        Attention::Expired => (
            "An AI draft expired unreviewed",
            headline,
            Waiting {
                code: "expired",
                words: "Nobody reviewed the draft before it expired".to_string(),
            },
            to_conversation(),
        ),
    };
    let also = proposal
        .iter()
        .map(|p| format!("proposal:{}", p.id))
        .collect();
    Candidate {
        item: NeedItem {
            key: format!("trigger:{id}"),
            kind: Kind::TriggerRun,
            id,
            title: title.to_string(),
            detail,
            who: format!("Copilot, automatically ({})", trigger_kind_words(run.kind)),
            created_at: run.created_at,
            expires_at,
            amount: None,
            currency: None,
            readable: Value::Null,
            rule: Value::Null,
            waiting_reason: waiting,
            decide,
            open: Some(open),
            record: None,
        },
        also,
        rank: RANK_PROPOSAL,
    }
}

/// The words for a suggestion by its type.
fn suggestion_title(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "JOURNAL_ENTRY" => ("Post a suggested journal entry", "journal"),
        "JOURNAL_DRAFT" => ("Review a draft journal entry", "journal"),
        "CATEGORIZATION" => ("Review a suggested category", ""),
        "RECONCILIATION" => ("Match a bank transaction", "bank"),
        "DOCUMENT" => ("Check an extracted document", "evidence"),
        "INVOICE" => ("Review an invoice", "invoice"),
        "BILL" => ("Approve a bill", "bill"),
        _ => ("Review a suggestion", ""),
    }
}

fn suggestion_candidate(s: Suggestion, currency: Option<&str>) -> Option<Candidate> {
    let id = s.id?.to_string();
    let kind = s.suggestion_type.to_uppercase();
    let (title, href) = suggestion_title(&kind);
    let acceptable = kind == crate::copilot::engine::SUGGESTION_TYPE_JOURNAL_ENTRY;
    let extraction = matches!(kind.as_str(), "DOCUMENT" | "INVOICE" | "BILL");
    let reject = Action {
        via: "agent.suggestion.reject",
        id: id.clone(),
    };
    let decide = if acceptable {
        Decide::Inline {
            approve: Action {
                via: "copilot.suggestion.accept",
                id: id.clone(),
            },
            reject,
        }
    } else {
        Decide::RejectOnly {
            why: "Review it on its own page. You can dismiss it here".to_string(),
            reject,
            ask_copilot: None,
        }
    };
    let waiting = if extraction {
        Waiting {
            code: "extraction_check",
            words: "Copilot read this document and its figures need checking".to_string(),
        }
    } else {
        Waiting {
            code: "suggestion",
            words: "Copilot suggested this and is waiting for you".to_string(),
        }
    };
    Some(Candidate {
        item: NeedItem {
            key: format!("suggestion:{id}"),
            kind: Kind::Suggestion,
            id: id.clone(),
            title: title.to_string(),
            detail: string_at(&s.payload, "title").or_else(|| string_at(&s.payload, "description")),
            who: "Copilot".to_string(),
            created_at: s.created_at.unwrap_or(DateTime::UNIX_EPOCH),
            expires_at: None,
            currency: s.proposed_amount.as_ref().and(currency.map(str::to_string)),
            amount: s.proposed_amount,
            readable: Value::Null,
            rule: Value::Null,
            waiting_reason: waiting,
            decide,
            open: (!href.is_empty()).then(|| Open {
                href_kind: href.to_string(),
                id: None,
            }),
            record: None,
        },
        also: Vec::new(),
        rank: 0,
    })
}

// ---------------------------------------------------------------------------
// The read
// ---------------------------------------------------------------------------

fn dependency(source: &str, e: impl std::fmt::Display) -> CommandError {
    CommandError::dependency(format!("needs_you:{source}:{e}"))
}

/// The workspace's base currency, which a suggestion's amount is in.
async fn base_currency(tx: &DatabaseTransaction) -> Result<Option<String>, CommandError> {
    let row = tx
        .query_one(Statement::from_string(
            DbBackend::Postgres,
            "SELECT base_currency FROM workspace_preferences LIMIT 1".to_string(),
        ))
        .await?;
    Ok(row
        .map(|r| r.try_get::<String>("", "base_currency"))
        .transpose()?)
}

/// Approvals first, since they carry the facts the others do not: which of
/// them the caller may decide, the rule in words, and the names behind "who".
async fn approvals(
    tx: &DatabaseTransaction,
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
) -> Result<Vec<Candidate>, CommandError> {
    let entity = ctx.entity_id();
    let rows =
        approval::list_open_for_member(tx, entity, ctx.membership_id(), SOURCE_CAP * 2).await?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let members = if rows.iter().any(|r| approval::waiver_needs_members(ctx, r)) {
        approval::load_entity_members(&registry.catalog, entity).await?
    } else {
        Vec::new()
    };
    let verdicts: Vec<Eligibility> = rows
        .iter()
        .map(|row| approval::eligibility(ctx, row, &members))
        .collect();
    let shown: Vec<&ApprovalRow> = rows
        .iter()
        .zip(&verdicts)
        .filter(|(_, v)| !matches!(v, Eligibility::NotEligible))
        .map(|(row, _)| row)
        .collect();
    let decision_ids: Vec<Uuid> = shown
        .iter()
        .filter(|r| readable::is_ai_approval(r))
        .filter_map(|r| readable::decision_id_of(r))
        .collect();
    let decisions = policy::decisions_by_ids(tx, entity, &decision_ids).await?;
    let mut set_ids: Vec<Uuid> = decisions.iter().filter_map(|d| d.policy_set_id).collect();
    set_ids.sort();
    set_ids.dedup();
    let mut rules: std::collections::BTreeMap<Uuid, Vec<_>> = std::collections::BTreeMap::new();
    for rule in policy::rules_for_sets(tx, &set_ids).await? {
        rules.entry(rule.policy_set_id).or_default().push(rule);
    }
    let requesters: HashSet<Uuid> = shown
        .iter()
        .filter(|r| r.requester.get("kind").and_then(Value::as_str) == Some("USER"))
        .filter_map(|r| {
            r.requester
                .get("id")
                .and_then(Value::as_str)
                .and_then(|s| Uuid::parse_str(s).ok())
        })
        .collect();
    let facts = ApprovalFacts {
        decisions: decisions.into_iter().map(|d| (d.decision_id, d)).collect(),
        rules,
        names: activity::names(registry, entity, &requesters).await?,
    };
    Ok(rows
        .into_iter()
        .zip(verdicts)
        .filter_map(|(row, verdict)| approval_candidate(ctx, row, &verdict, &facts))
        .collect())
}

/// What waits for the caller and can lapse: approvals they see, their own chat
/// proposals and their own automatic runs. The one place those three are read,
/// shared by the whole list and by Coming up's expiry sources.
async fn lapsing(
    tx: &DatabaseTransaction,
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    now: DateTime<Utc>,
) -> Result<Vec<Candidate>, CommandError> {
    let mut out = approvals(tx, registry, ctx).await?;

    // The sources a chat or a trigger owns answer only for their owner, so a
    // service principal, which owns none, reads none.
    if let Principal::User(owner) = ctx.principal() {
        out.extend(
            conversations::pending_proposals_for_owner_in(tx, owner, SOURCE_CAP)
                .await
                .map_err(|e| dependency("proposals", e))?
                .into_iter()
                .map(proposal_candidate),
        );
        let since = now - chrono::Duration::days(TRIGGER_RUN_WINDOW_DAYS);
        let runs = [
            TriggerRunFilter {
                status: Some(RunStatus::AwaitingApproval),
                ..TriggerRunFilter::default()
            },
            TriggerRunFilter {
                status: Some(RunStatus::Failed),
                since: Some(since),
                ..TriggerRunFilter::default()
            },
            TriggerRunFilter {
                status: Some(RunStatus::Completed),
                proposal_status: Some(ProposalStatus::Expired),
                since: Some(since),
            },
        ];
        for filter in runs {
            for run in conversations::list_trigger_runs_in(tx, owner, filter, 100)
                .await
                .map_err(|e| dependency("trigger_runs", e))?
            {
                if let Some(state) = attention(&run, now) {
                    out.push(trigger_candidate(run, state));
                }
            }
        }
    }
    Ok(out)
}

/// The whole list for the caller, before it is paged.
pub(super) async fn candidates(
    tx: &DatabaseTransaction,
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    now: DateTime<Utc>,
) -> Result<Vec<Candidate>, CommandError> {
    let mut out = lapsing(tx, registry, ctx, now).await?;

    out.extend(
        workitem::list_unlinked_open(tx, ctx.entity_id(), SOURCE_CAP)
            .await?
            .into_iter()
            .filter(|item| actable(ctx, item, now))
            .map(work_item_candidate),
    );

    let suggestions = copilot_store::pending_suggestions_in(tx, SOURCE_CAP as u32)
        .await
        .map_err(|e| dependency("suggestions", e))?;
    if !suggestions.is_empty() {
        let currency = base_currency(tx).await?;
        out.extend(
            suggestions
                .into_iter()
                .filter_map(|s| suggestion_candidate(s, currency.as_deref())),
        );
    }
    Ok(out)
}

/// The rows of Needs you that will lapse on their own and have not yet: the
/// caller's approvals, chat proposals and automatic runs with an expiry still
/// ahead of `now`, each underlying thing once (a proposal absorbs the held
/// approval it produced), as they read in Needs you. Coming up's two expiry
/// sources start here, so what is about to lapse and what waits are one list.
pub async fn expiring_items(
    tx: &DatabaseTransaction,
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    now: DateTime<Utc>,
) -> Result<Vec<NeedItem>, CommandError> {
    Ok(fold(lapsing(tx, registry, ctx, now).await?)
        .into_iter()
        .filter(|item| item.expires_at.is_some_and(|at| at > now))
        .collect())
}

/// One page of what waits for the caller, with the count of everything that
/// does. The typed form of [`needs_you`], for a caller that puts several
/// workspaces' lists together.
pub async fn page(
    tx: &DatabaseTransaction,
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    limit: usize,
    cursor: Option<Position>,
) -> Result<Page, CommandError> {
    let candidates = candidates(tx, registry, ctx, Utc::now()).await?;
    Ok(merge(candidates, cursor.as_ref(), limit.clamp(1, MAX_PAGE)))
}

/// `reads/workflow/needs_you`: one page of what waits for the caller, with the
/// count of everything that does. `{items, next_cursor, count}`.
pub async fn needs_you(
    tx: &DatabaseTransaction,
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    limit: usize,
    cursor: Option<Position>,
) -> Result<Value, CommandError> {
    let page = page(tx, registry, ctx, limit, cursor).await?;
    Ok(json!({
        "items": page.items,
        "next_cursor": page.next.map(|p| p.encode()),
        "count": page.count,
    }))
}

#[cfg(test)]
mod tests;
