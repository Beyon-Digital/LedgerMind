//! Shared row mirrors and input types for the workflow kernel —
//! `policy_sets`/`policy_rules`/`policy_decisions` (the §8.1 surface),
//! `approvals`/`approval_steps` (the §8.2 shared bound authority),
//! `work_items` (the §8.3 durable attention queue), and
//! `action_previews` (the §17.3 materialized plan).
//!
//! No serde derives — the container suite includes this tree without a
//! `serde` dependency; JSON material is hand-encoded where needed.

use chrono::{DateTime, Utc};
use uuid::Uuid;

pub const MAX_NAME_LEN: usize = 128;
pub const MAX_KEY_LEN: usize = 255;
pub const MAX_QUEUE_LEN: usize = 64;
pub const MAX_REASON_LEN: usize = 256;
pub const MAX_TOKEN_LEN: usize = 64;
pub const MAX_JSON_BYTES: usize = 16 * 1024;
/// Default approval TTL when the request does not pin `expires_at`.
pub const DEFAULT_APPROVAL_TTL_SECS: i64 = 7 * 24 * 3600;
/// Default preview TTL — short-lived authority window.
pub const DEFAULT_PREVIEW_TTL_SECS: i64 = 3600;
/// The outbox channel that `substrate.dead_lettered` events arrive on.
pub const WORKITEMS_CHANNEL: &str = "workitems";

// ---------------------------------------------------------------------------
// Enums (mirror the DDL check constraints / enum types)
// ---------------------------------------------------------------------------

/// Effect a policy rule declares when it fires (§8.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicyEffect {
    Allow,
    Deny,
    RequireApproval,
}

impl PolicyEffect {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Allow => "ALLOW",
            Self::Deny => "DENY",
            Self::RequireApproval => "REQUIRE_APPROVAL",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ALLOW" => Some(Self::Allow),
            "DENY" => Some(Self::Deny),
            "REQUIRE_APPROVAL" => Some(Self::RequireApproval),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicySetStatus {
    Draft,
    Active,
    Retired,
}

impl PolicySetStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Draft => "DRAFT",
            Self::Active => "ACTIVE",
            Self::Retired => "RETIRED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "DRAFT" => Some(Self::Draft),
            "ACTIVE" => Some(Self::Active),
            "RETIRED" => Some(Self::Retired),
            _ => None,
        }
    }
}

/// Approval lifecycle (§8.2): REQUESTED → APPROVED | REJECTED | EXPIRED;
/// REVOKED is the explicit withdrawal of a granted or pending authority.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalState {
    Requested,
    Approved,
    Rejected,
    Expired,
    Revoked,
}

impl ApprovalState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Requested => "REQUESTED",
            Self::Approved => "APPROVED",
            Self::Rejected => "REJECTED",
            Self::Expired => "EXPIRED",
            Self::Revoked => "REVOKED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "REQUESTED" => Some(Self::Requested),
            "APPROVED" => Some(Self::Approved),
            "REJECTED" => Some(Self::Rejected),
            "EXPIRED" => Some(Self::Expired),
            "REVOKED" => Some(Self::Revoked),
            _ => None,
        }
    }

    pub fn is_terminal(&self) -> bool {
        !matches!(self, Self::Requested | Self::Approved)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalStepDecision {
    Approve,
    Reject,
}

impl ApprovalStepDecision {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Approve => "APPROVE",
            Self::Reject => "REJECT",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "APPROVE" => Some(Self::Approve),
            "REJECT" => Some(Self::Reject),
            _ => None,
        }
    }
}

/// WorkItem lifecycle (§8.3): OPEN → IN_PROGRESS → RESOLVED, with the
/// documented side states. RESOLVED/DISMISSED/SUPERSEDED are terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkItemStatus {
    Open,
    InProgress,
    Blocked,
    Snoozed,
    Resolved,
    Dismissed,
    Superseded,
}

impl WorkItemStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Open => "OPEN",
            Self::InProgress => "IN_PROGRESS",
            Self::Blocked => "BLOCKED",
            Self::Snoozed => "SNOOZED",
            Self::Resolved => "RESOLVED",
            Self::Dismissed => "DISMISSED",
            Self::Superseded => "SUPERSEDED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "OPEN" => Some(Self::Open),
            "IN_PROGRESS" => Some(Self::InProgress),
            "BLOCKED" => Some(Self::Blocked),
            "SNOOZED" => Some(Self::Snoozed),
            "RESOLVED" => Some(Self::Resolved),
            "DISMISSED" => Some(Self::Dismissed),
            "SUPERSEDED" => Some(Self::Superseded),
            _ => None,
        }
    }

    pub fn is_terminal(&self) -> bool {
        matches!(self, Self::Resolved | Self::Dismissed | Self::Superseded)
    }
}

/// Preview lifecycle (§17.3): VALID → EXECUTED | STALE | EXPIRED. A stale
/// or expired preview never binds — execution fails closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewStatus {
    Valid,
    Executed,
    Stale,
    Expired,
}

impl PreviewStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Valid => "VALID",
            Self::Executed => "EXECUTED",
            Self::Stale => "STALE",
            Self::Expired => "EXPIRED",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "VALID" => Some(Self::Valid),
            "EXECUTED" => Some(Self::Executed),
            "STALE" => Some(Self::Stale),
            "EXPIRED" => Some(Self::Expired),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// Row mirrors
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct PolicySetRow {
    pub policy_set_id: Uuid,
    pub entity_id: Uuid,
    pub name: String,
    pub revision: i32,
    pub status: PolicySetStatus,
    pub description: Option<String>,
    pub default_effect: PolicyEffect,
    pub rules_digest: String,
    pub created_by: serde_json::Value,
    pub created_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

#[derive(Debug, Clone)]
pub struct PolicyRuleRow {
    pub rule_id: Uuid,
    pub policy_set_id: Uuid,
    pub ordinal: i32,
    pub effect: PolicyEffect,
    pub rule_key: String,
    pub name: String,
    /// The allowlisted declarative condition — a JSON array of condition
    /// objects evaluated in declaration order.
    pub condition: serde_json::Value,
    /// For REQUIRE_APPROVAL rules: quorum / approver set / SoD / TTL.
    pub approval_spec: Option<serde_json::Value>,
    pub created_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone)]
pub struct PolicyDecisionRow {
    pub decision_id: Uuid,
    pub entity_id: Uuid,
    pub book_id: Option<Uuid>,
    pub policy_set_id: Option<Uuid>,
    pub policy_revision: String,
    pub principal: serde_json::Value,
    pub membership_id: Option<Uuid>,
    pub authorization_version: i32,
    pub scopes: serde_json::Value,
    pub capabilities: serde_json::Value,
    pub command_type: String,
    pub contract_version: i32,
    pub target: serde_json::Value,
    pub payload_digest: String,
    pub channel: Option<String>,
    pub input_hash: String,
    pub input_facts: serde_json::Value,
    pub outcome: PolicyEffect,
    pub matched_rules: serde_json::Value,
    pub explanation: serde_json::Value,
    pub command_id: Option<Uuid>,
    pub created_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone)]
pub struct ApprovalRow {
    pub approval_id: Uuid,
    pub entity_id: Uuid,
    pub book_id: Option<Uuid>,
    pub request_nonce: i64,
    pub operation: String,
    pub contract_version: i32,
    /// The canonical intent digest the approval binds — the would-be
    /// command's payload digest computed with `approval_id = None`.
    pub bound_digest: String,
    pub source_kind: Option<String>,
    pub source_id: Option<String>,
    pub source_version: Option<i64>,
    pub amount: Option<String>,
    pub currency: Option<String>,
    pub beneficiary_id: Option<Uuid>,
    pub beneficiary_revision: Option<i64>,
    /// {tax, fx, accounting_policy, policy_revision} pins.
    pub policy_versions: serde_json::Value,
    /// {kind: memberships|capability|any_member, membership_ids?,
    ///   capability?, quorum, sod} — normalized at request time.
    pub approver_spec: serde_json::Value,
    pub expires_at: Option<DateTime<Utc>>,
    /// Bound structured impact preview (§8.2 — "A structured impact
    /// preview is part of the approval binding").
    pub impact_preview: serde_json::Value,
    pub requester: serde_json::Value,
    pub requester_membership_id: Option<Uuid>,
    pub requester_auth_version: Option<i32>,
    pub request_channel: Option<String>,
    /// 1:1 link to the source intent/proposal (e.g. a Copilot proposal id).
    pub proposal_ref: Option<String>,
    pub state: ApprovalState,
    pub decided_at: Option<DateTime<Utc>>,
    pub decision_reason: Option<String>,
    pub consumed_command_id: Option<Uuid>,
    pub work_item_id: Option<Uuid>,
    pub evidence_id: Option<Uuid>,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

#[derive(Debug, Clone)]
pub struct ApprovalStepRow {
    pub step_id: Uuid,
    pub approval_id: Uuid,
    pub seq: i32,
    /// {kind, id, membership_id} — canonical actor tuple.
    pub actor: serde_json::Value,
    pub actor_membership_id: Uuid,
    /// The actor's authorization revision at decision time (§8.2).
    pub authorization_version: i32,
    pub decision: ApprovalStepDecision,
    pub reason: Option<String>,
    pub decided_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone)]
pub struct WorkItemRow {
    pub work_item_id: Uuid,
    pub entity_id: Uuid,
    pub book_id: Option<Uuid>,
    pub item_type: String,
    /// Typed provenance: (kind, id, version) of the domain fact that
    /// created the work — `dead_letters` rows, `approvals`, etc.
    pub source_kind: Option<String>,
    pub source_id: Option<String>,
    pub source_version: Option<i64>,
    /// Localization key, never rendered prose (§8.3).
    pub title_key: String,
    /// Safe parameters only — never raw payload internals.
    pub safe_parameters: serde_json::Value,
    pub reason_code: Option<String>,
    pub priority: i32,
    pub due_at: Option<DateTime<Utc>>,
    pub queue: String,
    pub status: WorkItemStatus,
    /// Semantic action descriptors — typed dispatch info, not closures.
    pub available_actions: serde_json::Value,
    pub blocked_reasons: serde_json::Value,
    pub evidence_refs: serde_json::Value,
    /// Required controls may not be dismissed to empty the task list.
    pub required: bool,
    pub dedupe_key: String,
    /// Single-owner claim state (the P08 lease triple applied to work).
    pub claimed_by: serde_json::Value,
    pub lease_owner: Option<String>,
    pub lease_expiry: Option<DateTime<Utc>>,
    pub fencing: i64,
    pub snoozed_until: Option<DateTime<Utc>>,
    pub resolved_by: Option<String>,
    pub resolved_at: Option<DateTime<Utc>>,
    pub resolution: Option<String>,
    pub resolution_command_id: Option<Uuid>,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

#[derive(Debug, Clone)]
pub struct ActionPreviewRow {
    pub preview_id: Uuid,
    pub entity_id: Uuid,
    pub book_id: Option<Uuid>,
    pub attempt_no: i32,
    /// Canonical principal tuple {kind, id} of the previewer.
    pub principal: serde_json::Value,
    pub principal_id: Uuid,
    /// The preview binds the authority snapshot it was materialized under.
    pub membership_id: Uuid,
    pub authorization_version: i32,
    pub command_type: String,
    pub contract_version: i32,
    /// Digest of the intended command material (the `preview_id` slot of
    /// the payload normalized to the derived id — see `digest::intent_*`).
    pub bound_digest: String,
    /// {resource_kind, resource_id, expected_version} the plan was built
    /// against — the "entity state moved" staleness anchor.
    pub target: serde_json::Value,
    pub policy_set_id: Option<Uuid>,
    pub policy_revision: Option<String>,
    pub policy_decision_id: Option<Uuid>,
    pub policy_outcome: Option<PolicyEffect>,
    /// The materialized plan: resolved context, intended effects, policy
    /// decision, eligibility and blocked reasons (§17.3).
    pub plan: serde_json::Value,
    pub intended_effects: serde_json::Value,
    pub evidence_refs: serde_json::Value,
    pub status: PreviewStatus,
    pub expires_at: Option<DateTime<Utc>>,
    pub executed_command_id: Option<Uuid>,
    pub staleness_reason: Option<String>,
    /// The evidence object making this preview a citeable artifact.
    pub evidence_id: Option<Uuid>,
    pub created_at: Option<DateTime<Utc>>,
    pub updated_at: Option<DateTime<Utc>>,
    pub row_version: i64,
}

// ---------------------------------------------------------------------------
// Inputs
// ---------------------------------------------------------------------------

/// A policy-set revision's declarative rules (§8.1). `condition` is the
/// allowlisted predicate array evaluated by `policy::evaluate`.
#[derive(Debug, Clone)]
pub struct NewPolicyRule {
    pub rule_key: String,
    pub name: String,
    pub ordinal: i32,
    pub effect: PolicyEffect,
    pub condition: serde_json::Value,
    pub approval_spec: Option<serde_json::Value>,
}

#[derive(Debug, Clone)]
pub struct NewPolicySet {
    pub name: String,
    pub description: Option<String>,
    /// Outcome when no rule fires (defaults to DENY — fail closed).
    pub default_effect: PolicyEffect,
    pub rules: Vec<NewPolicyRule>,
    /// `true` activates this revision and retires the current ACTIVE one.
    pub activate: bool,
}

/// The evaluation input — what the policy decides over. `facts` carries
/// the declared payload-derived values the allowlisted predicates read
/// (amount, currency, beneficiary, domain booleans); missing facts never
/// grant (§8.1 "missing input is not a grant").
#[derive(Debug, Clone)]
pub struct PolicyInput {
    pub command_type: String,
    pub contract_version: i32,
    pub book_id: Option<Uuid>,
    pub target: Option<serde_json::Value>,
    pub payload_digest: String,
    /// {amount, currency, beneficiary_id, beneficiary_revision, ...} —
    /// caller-declared facts; absent keys evaluate as UNKNOWN.
    pub facts: serde_json::Value,
}

/// The verdict of one evaluation — outcome plus the explanation that makes
/// it auditable (matched/unknown rules, deny precedence order).
#[derive(Debug, Clone)]
pub struct PolicyVerdict {
    pub outcome: PolicyEffect,
    /// Merged approver spec when outcome is REQUIRE_APPROVAL.
    pub approval_requirements: Option<serde_json::Value>,
    /// Per-rule evaluation detail [{rule_key, verdict, unknown_conditions}].
    pub matched_rules: serde_json::Value,
    /// Inputs that could not be evaluated (missing/mismatched) — §8.1's
    /// "unknown currency/rate creates review-required or denial".
    pub unknowns: Vec<String>,
    pub explanation: serde_json::Value,
}

/// The facts a bound command re-observes at execution claim — the
/// "material change → APPROVAL_STALE" check (§8.2).
#[derive(Debug, Clone, Default)]
pub struct ObservedFacts {
    /// Current version of the bound source resource (None = unchanged
    /// or unversioned).
    pub source_version: Option<i64>,
    /// Current beneficiary revision (e.g. payee bank-detail version).
    pub beneficiary_revision: Option<i64>,
}

/// The intent an approval binds — supplied at request time as the exact
/// command material the caller intends to execute.
#[derive(Debug, Clone)]
pub struct NewApproval {
    /// Command type + contract version of the bound intent
    /// (e.g. `bill.approve`).
    pub operation: String,
    pub contract_version: i32,
    /// The canonical intent digest (computed from the bound material with
    /// `approval_id = None`).
    pub bound_digest: String,
    /// Bound resource + the version observed at request.
    pub source_kind: Option<String>,
    pub source_id: Option<String>,
    pub source_version: Option<i64>,
    /// Bound amount/currency (NUMERIC(28,4) string — never floats).
    pub amount: Option<String>,
    pub currency: Option<String>,
    pub beneficiary_id: Option<Uuid>,
    /// Bound beneficiary revision — a payee bank-detail change moves it.
    pub beneficiary_revision: Option<i64>,
    /// {tax_version, fx_version, accounting_policy_version, policy_revision}.
    pub policy_versions: serde_json::Value,
    /// {kind, membership_ids?|capability?, quorum, sod} approver spec.
    pub approver_spec: serde_json::Value,
    /// TTL seconds; `expires_at` derives deterministically at request.
    pub ttl_secs: Option<i64>,
    /// Bound structured impact preview material.
    pub impact_preview: serde_json::Value,
    /// 1:1 link to the source intent/proposal (copilot proposal id etc.).
    pub proposal_ref: Option<String>,
    /// Re-request nonce — bump to request a fresh approval for the same
    /// intent after a terminal state.
    pub request_nonce: i64,
    /// Spawn a WorkItem for the approver queue in the same UoW.
    pub create_work_item: bool,
    /// Book scope the approval binds to (`None` = entity-wide command).
    pub book_id: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NewWorkItem {
    pub item_type: String,
    pub book_id: Option<Uuid>,
    pub source_kind: Option<String>,
    pub source_id: Option<String>,
    pub source_version: Option<i64>,
    pub title_key: String,
    pub safe_parameters: serde_json::Value,
    pub reason_code: Option<String>,
    pub priority: i32,
    pub due_at: Option<DateTime<Utc>>,
    pub queue: String,
    pub available_actions: serde_json::Value,
    pub blocked_reasons: serde_json::Value,
    pub evidence_refs: serde_json::Value,
    /// A required control cannot be dismissed (§8.3).
    pub required: bool,
    pub dedupe_key: String,
}

/// Materialized-plan input — the would-be command material plus the plan
/// surface (intended effects, evidence refs, validity).
#[derive(Debug, Clone)]
pub struct NewPreview {
    pub command_type: String,
    pub contract_version: i32,
    pub book_id: Option<Uuid>,
    /// The intent digest as the eventual command will compute it —
    /// including its `approval_id` when the preview binds an approval.
    pub bound_digest: String,
    /// {resource_kind, resource_id, expected_version} — pinned entity state.
    pub target: Option<serde_json::Value>,
    /// The intended effect descriptors the domain command would emit.
    pub intended_effects: serde_json::Value,
    /// Extra plan material merged into the recorded plan object.
    pub plan_extra: serde_json::Value,
    /// Evidence references the plan cites (ContextRef-shaped values).
    pub evidence_refs: serde_json::Value,
    /// Policy set name evaluated at materialize time ("default").
    pub policy_set_name: String,
    /// Declared facts the policy evaluation reads (same shape as
    /// `PolicyInput.facts`).
    pub policy_facts: serde_json::Value,
    pub ttl_secs: Option<i64>,
}

/// What `workflow.execute` carries — the intended domain command material
/// (the `intent` object is what approval/preview digests bind to).
#[derive(Debug, Clone)]
pub struct ExecuteInput {
    /// The intended command material — {command_type, contract_version,
    ///   book_id, target, source_refs, approval_id, policy_revision,
    ///   payload} exactly as the domain command's envelope would carry it.
    pub intent: serde_json::Value,
    /// The action preview this execution consumes, when bound.
    pub preview_id: Option<Uuid>,
    /// The approval this execution consumes, when bound.
    pub approval_id: Option<Uuid>,
    /// Facts the handler re-observed inside the UoW.
    pub observed: ObservedFacts,
}

/// What a claim attempt yields.
#[derive(Debug)]
pub struct ClaimOutcome {
    pub item: WorkItemRow,
    pub lease: crate::finance::jobs::Lease,
}

/// What `workflow.workitem.transition` carries — the lifecycle move plus
/// the lease fencing and terminal-resolution fields the transition needs.
#[derive(Debug, Clone)]
pub struct TransitionSpec {
    /// The target status.
    pub to: WorkItemStatus,
    /// The claiming worker (required when the item is IN_PROGRESS).
    pub worker: Option<String>,
    /// The lease fencing token the caller holds.
    pub fencing: Option<i64>,
    /// Terminal resolution token (required for terminal targets).
    pub resolution: Option<String>,
    /// Snooze-until timestamp for the SNOOZED target.
    pub snoozed_until: Option<DateTime<Utc>>,
    /// Structured blocked reasons for the BLOCKED target.
    pub blocked_reasons: Option<serde_json::Value>,
}
