//! Consolidation-lane types — the contract-vocabulary constants, command
//! names, spec structs, and row shapes shared by every file in the lane
//! (handoff §14.6 normative; §25 E06 acceptance).
//!
//! A consolidation **group** is group-level reporting config anchored to
//! one consolidating legal entity: reporting currency + pinned rate set,
//! member sources with recorded read-grants, chart mappings, and reviewed
//! elimination rules. A consolidation **run** reads authorized source
//! snapshots (one short read transaction per source plane — ADR-07),
//! writes a manifest of every source cutoff + version, and produces the
//! separate consolidation read model (`cons_journals`/`cons_journal_lines`)
//! on THIS tenant only. It never writes subsidiary ledgers and never
//! claims completeness over missing or unresolved inputs.

use rust_decimal::Decimal;
use uuid::Uuid;

use crate::finance::context::AccountingDate;

/// Contract version every consolidation command envelope carries.
pub const CONTRACT_V1: u32 = 1;

/// Command names (the receipt `operation` + service dispatch keys).
pub mod command {
    pub const GROUP_CREATE: &str = "consolidation.group.create";
    pub const GROUP_ACTIVATE: &str = "consolidation.group.activate";
    pub const GROUP_ARCHIVE: &str = "consolidation.group.archive";
    pub const MEMBER_ADD: &str = "consolidation.member.add";
    pub const MEMBER_UPDATE: &str = "consolidation.member.update";
    pub const MEMBER_REMOVE: &str = "consolidation.member.remove";
    pub const MAPPING_PUT: &str = "consolidation.mapping.put";
    pub const MAPPING_RETIRE: &str = "consolidation.mapping.retire";
    pub const ELIMINATION_RULE_CREATE: &str = "consolidation.elimination_rule.create";
    pub const ELIMINATION_RULE_REVIEW: &str = "consolidation.elimination_rule.review";
    pub const ELIMINATION_RULE_RETIRE: &str = "consolidation.elimination_rule.retire";
    pub const RUN_EXECUTE: &str = "consolidation.run.execute";
}

/// `command_effects.effect_kind` values produced by this lane.
pub mod effect {
    pub const GROUP: &str = "CONS_GROUP";
    pub const MEMBER: &str = "CONS_GROUP_MEMBER";
    pub const MAPPING: &str = "CONS_MAPPING";
    pub const ELIMINATION_RULE: &str = "CONS_ELIMINATION_RULE";
    pub const RUN: &str = "CONS_RUN";
    pub const JOURNAL: &str = "CONS_JOURNAL";
    pub const ELIMINATION: &str = "CONS_ELIMINATION";
}

/// Blocker reason tokens (machine-safe, surfaced on `cons_runs.blockers`
/// and the run result payload).
pub mod blocker {
    /// The recorded source read-grant no longer resolves (membership
    /// ended, bumped, or the granting principal lost liveness) — the
    /// group cannot read that plane.
    pub const GRANT_STALE: &str = "grant_stale";
    /// The source's recorded authorization does not cover this plane at
    /// all (entity moved org, member's tenant rebinding changed, or the
    /// directory row is no longer ACTIVE).
    pub const SOURCE_MISSING: &str = "source_missing";
    /// The source's book head moved while the snapshot was being taken
    /// or before the run committed — the observed prefix is stale.
    pub const SOURCE_STALE: &str = "source_stale";
    /// The member is present but config-excluded from consolidation.
    pub const MEMBER_EXCLUDED: &str = "member_excluded";
    /// The run cutoff is outside the member's effective window.
    pub const MEMBER_NOT_EFFECTIVE: &str = "member_not_effective";
    /// The declared source book was not found / not readable for this
    /// member (archived or wrong entity).
    pub const BOOK_MISSING: &str = "book_missing";
    /// A source journal line hit an account with no chart mapping —
    /// the source cannot be faithfully included.
    pub const UNMAPPED_ACCOUNT: &str = "unmapped_account";
    /// Translating a source functional amount needs a stored rate the
    /// group has not pinned (or the pinned set lacks the pair).
    pub const RATE_REQUIRED: &str = "rate_required";
    /// Translating a source journal left a non-zero HALF_EVEN residual
    /// and the group declares no rounding account.
    pub const TRANSLATION_RESIDUAL: &str = "translation_residual";
    /// Matched intercompany pairs exist but no ACTIVE reviewed
    /// elimination rule authorizes eliminating them.
    pub const ELIMINATION_RULE_MISSING: &str = "elimination_rule_missing";
    /// A mandatory intercompany difference could not be eliminated:
    /// half-open positions, missing counterpart rows, or mismatched
    /// translated amounts.
    pub const IC_UNRESOLVED: &str = "ic_unresolved";
}

/// A group's lifecycle. Only ACTIVE groups consolidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupStatus {
    Draft,
    Active,
    Archived,
}

impl GroupStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            GroupStatus::Draft => "DRAFT",
            GroupStatus::Active => "ACTIVE",
            GroupStatus::Archived => "ARCHIVED",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "DRAFT" => Some(GroupStatus::Draft),
            "ACTIVE" => Some(GroupStatus::Active),
            "ARCHIVED" => Some(GroupStatus::Archived),
            _ => None,
        }
    }
}

/// A member row's lifecycle — REMOVED rows stay for audit but a run
/// ignores them entirely (a removed member is not a missing subsidiary).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberStatus {
    Active,
    Removed,
}

impl MemberStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            MemberStatus::Active => "ACTIVE",
            MemberStatus::Removed => "REMOVED",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "ACTIVE" => Some(MemberStatus::Active),
            "REMOVED" => Some(MemberStatus::Removed),
            _ => None,
        }
    }
}

/// The only elimination rule kind v1 supports: net the due-to/due-from
/// balances of matched E05 correlation pairs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EliminationKind {
    IcDueToDueFrom,
}

impl EliminationKind {
    pub fn as_str(&self) -> &'static str {
        "IC_DUE_TO_DUE_FROM"
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "IC_DUE_TO_DUE_FROM" => Some(EliminationKind::IcDueToDueFrom),
            _ => None,
        }
    }
}

/// Reviewed-rule lifecycle. A rule the creator drafted cannot be armed by
/// the same principal — `rule.review` enforces requester ≠ reviewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleStatus {
    Draft,
    Active,
    Retired,
}

impl RuleStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            RuleStatus::Draft => "DRAFT",
            RuleStatus::Active => "ACTIVE",
            RuleStatus::Retired => "RETIRED",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "DRAFT" => Some(RuleStatus::Draft),
            "ACTIVE" => Some(RuleStatus::Active),
            "RETIRED" => Some(RuleStatus::Retired),
            _ => None,
        }
    }
}

/// Terminal run states — a run row only ever exists in a terminal state;
/// there is no observable "RUNNING" row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunState {
    /// Every member contributed its snapshot; no blockers.
    Complete,
    /// The run committed its partial output with every blocker disclosed
    /// on `cons_runs.blockers` — never a silent partial.
    Incomplete,
}

impl RunState {
    pub fn as_str(&self) -> &'static str {
        match self {
            RunState::Complete => "COMPLETE",
            RunState::Incomplete => "INCOMPLETE",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "COMPLETE" => Some(RunState::Complete),
            "INCOMPLETE" => Some(RunState::Incomplete),
            _ => None,
        }
    }
}

/// Per-source manifest status (the `cons_run_sources.status` vocabulary).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceStatus {
    /// Snapshot read and consolidated.
    Included,
    /// Present in config but deliberately excluded — disclosed, and in
    /// this 100%-ownership-only lane still an incomplete-consolidation
    /// blocker.
    Excluded,
    /// The group could not read the source plane at all (grant gone,
    /// entity/org moved, book missing).
    Missing,
    /// The source's head moved during or after the snapshot — the
    /// observed prefix is disclosed stale.
    Stale,
    /// Readable but unconsolidatable (unmapped account, missing rate,
    /// translation residual) — the blocker names why.
    Blocked,
}

impl SourceStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            SourceStatus::Included => "INCLUDED",
            SourceStatus::Excluded => "EXCLUDED",
            SourceStatus::Missing => "MISSING",
            SourceStatus::Stale => "STALE",
            SourceStatus::Blocked => "BLOCKED",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "INCLUDED" => Some(SourceStatus::Included),
            "EXCLUDED" => Some(SourceStatus::Excluded),
            "MISSING" => Some(SourceStatus::Missing),
            "STALE" => Some(SourceStatus::Stale),
            "BLOCKED" => Some(SourceStatus::Blocked),
            _ => None,
        }
    }
}

/// `cons_journals.journal_kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsJournalKind {
    /// One translated source journal (group number → subsidiary journal).
    Source,
    /// One reviewed elimination entry (group number → elimination fact).
    Elimination,
}

impl ConsJournalKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ConsJournalKind::Source => "SOURCE",
            ConsJournalKind::Elimination => "ELIMINATION",
        }
    }
}

/// `cons_journal_lines.line_kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsLineKind {
    /// A mapped + translated subsidiary line.
    Translated,
    /// A leg of a reviewed elimination journal.
    Elimination,
    /// The disclosed HALF_EVEN residual balancing one translated journal.
    Rounding,
}

impl ConsLineKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ConsLineKind::Translated => "TRANSLATED",
            ConsLineKind::Elimination => "ELIMINATION",
            ConsLineKind::Rounding => "ROUNDING",
        }
    }
}

/// `cons_elimination_entries.status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EliminationStatus {
    Eliminated,
    Unresolved,
    /// Both sides' in-window committed positions net to zero (e.g. a
    /// compensated pair) — nothing to eliminate, nothing blocked.
    Neutral,
}

impl EliminationStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            EliminationStatus::Eliminated => "ELIMINATED",
            EliminationStatus::Unresolved => "UNRESOLVED",
            EliminationStatus::Neutral => "NEUTRAL",
        }
    }
}

// ---------------------------------------------------------------------------
// Command specs
// ---------------------------------------------------------------------------

/// `consolidation.group.create`.
#[derive(Debug, Clone)]
pub struct GroupCreateSpec {
    pub code: String,
    pub name: String,
    pub reporting_currency: String,
    /// The pinned `fx_rate_versions` row on THIS plane all non-identity
    /// source translations bind. `None` = only identity translations can
    /// consolidate; anything else is disclosed `rate_required`.
    pub rate_version_id: Option<Uuid>,
    /// The group account that receives disclosed HALF_EVEN translation
    /// residuals. `None` = any residual blocks the source.
    pub rounding_account: Option<String>,
}

/// `consolidation.member.add` — join a subsidiary as a readable source.
/// The actor's own ACTIVE `entity_memberships` row on the SOURCE entity
/// is the recorded grant — a group can never read a plane its members
/// could not.
#[derive(Debug, Clone)]
pub struct MemberAddSpec {
    pub cons_group_id: Uuid,
    pub source_entity_id: Uuid,
    /// The single source book v1 consolidates per member.
    pub source_book_id: Uuid,
    /// v1 bounds consolidation to wholly-owned sources: any value other
    /// than exactly `100.000000` is `FEATURE_UNAVAILABLE` until
    /// accounting-profile review (minority treatments are unsupported).
    pub ownership_pct: Decimal,
    pub effective_from: AccountingDate,
    pub effective_to: Option<AccountingDate>,
    pub included: bool,
}

/// `consolidation.member.update` — adjust the declared scope fields.
#[derive(Debug, Clone)]
pub struct MemberUpdateSpec {
    pub member_id: Uuid,
    pub included: Option<bool>,
    pub effective_from: Option<AccountingDate>,
    pub effective_to: Option<Option<AccountingDate>>,
}

/// `consolidation.mapping.put` — map one source account to a group
/// account (upsert by natural key).
#[derive(Debug, Clone)]
pub struct MappingPutSpec {
    pub cons_group_id: Uuid,
    pub source_entity_id: Uuid,
    pub source_account_number: String,
    pub group_account_number: String,
}

/// `consolidation.elimination_rule.create` — draft a reviewed rule.
#[derive(Debug, Clone)]
pub struct EliminationRuleCreateSpec {
    pub cons_group_id: Uuid,
    /// Group account number that absorbs the counterpart's due-to.
    pub due_to_group_account: String,
    /// Group account number that absorbs the origin's due-from.
    pub due_from_group_account: String,
}

/// `consolidation.run.execute` — one coordinated-cutoff consolidation.
#[derive(Debug, Clone)]
pub struct RunExecuteSpec {
    pub cons_group_id: Uuid,
    /// The coordinated cutoff: source journals with `accounting_date`
    /// after this date are out of scope for every source.
    pub cutoff_date: AccountingDate,
}

// ---------------------------------------------------------------------------
// Stored rows
// ---------------------------------------------------------------------------

/// `cons_groups` row.
#[derive(Debug, Clone)]
pub struct ConsGroup {
    pub cons_group_id: Uuid,
    pub entity_id: Uuid,
    pub code: String,
    pub name: String,
    pub reporting_currency: String,
    pub rate_version_id: Option<Uuid>,
    pub rounding_account: Option<String>,
    pub status: GroupStatus,
    pub next_group_seq: i64,
    pub version: i64,
    pub created_by: Uuid,
    pub created_command_id: Uuid,
}

/// `cons_group_members` row.
#[derive(Debug, Clone)]
pub struct ConsMember {
    pub member_id: Uuid,
    pub cons_group_id: Uuid,
    pub source_entity_id: Uuid,
    /// The source tenant observed at grant time (provenance; the run
    /// re-resolves the directory binding and flags a change).
    pub source_tenant_id: Uuid,
    pub source_book_id: Uuid,
    pub ownership_pct: Decimal,
    pub effective_from: AccountingDate,
    pub effective_to: Option<AccountingDate>,
    pub included: bool,
    pub status: MemberStatus,
    /// The recorded read-grant: the granting principal's own ACTIVE
    /// `entity_memberships` row on the source at add time.
    pub authorized_by: Uuid,
    pub authorized_principal_kind: String,
    pub authorized_membership_id: Uuid,
    pub authorized_version: i32,
    pub version: i64,
    pub created_command_id: Uuid,
}

/// `cons_mappings` row.
#[derive(Debug, Clone)]
pub struct ConsMapping {
    pub cons_group_id: Uuid,
    pub source_entity_id: Uuid,
    pub source_account_number: String,
    pub group_account_number: String,
    pub status: String,
    pub version: i64,
}

/// `cons_elimination_rules` row.
#[derive(Debug, Clone)]
pub struct ConsEliminationRule {
    pub rule_id: Uuid,
    pub cons_group_id: Uuid,
    pub kind: EliminationKind,
    pub due_to_group_account: String,
    pub due_from_group_account: String,
    pub status: RuleStatus,
    pub created_by: Uuid,
    pub reviewed_by: Option<Uuid>,
    pub version: i64,
}

/// `cons_runs` row — one terminal consolidation run + its manifest head.
#[derive(Debug, Clone)]
pub struct ConsRun {
    pub run_id: Uuid,
    pub cons_group_id: Uuid,
    pub cutoff_date: AccountingDate,
    pub state: RunState,
    pub reporting_currency: String,
    pub rate_version_id: Option<Uuid>,
    pub blockers: serde_json::Value,
    pub manifest_digest: String,
    pub source_count: i32,
    pub journal_count: i32,
    pub line_count: i32,
    pub elimination_count: i32,
    pub created_command_id: Uuid,
    pub created_by: Uuid,
}

/// `cons_run_sources` row — the manifest's per-source fact.
#[derive(Debug, Clone)]
pub struct ConsRunSource {
    pub run_id: Uuid,
    pub member_id: Uuid,
    pub source_entity_id: Uuid,
    pub source_tenant_id: Option<Uuid>,
    pub source_book_id: Uuid,
    pub status: SourceStatus,
    pub reason: Option<String>,
    pub cutoff_date: AccountingDate,
    /// The `book_heads.head` watermark the snapshot observed (prefix).
    pub head_seq: Option<i64>,
    pub book_kind: Option<String>,
    pub book_lifecycle: Option<String>,
    pub book_version: Option<i32>,
    pub book_currency: Option<String>,
    pub book_policy_version: Option<String>,
    /// `legal_entity_profile.version` observed on the source plane.
    pub entity_config_version: Option<i32>,
    pub authorized_membership_id: Option<Uuid>,
    pub authorized_version: Option<i32>,
    pub mapping_digest: Option<String>,
    pub journals_read: i32,
    pub lines_read: i32,
    pub ic_rows_read: i32,
    pub observed_at: String,
}
