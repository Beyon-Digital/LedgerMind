//! X04 — lane vocabulary: command operations, status vocabulary, caller
//! specs, resource limits, and the enforced disclosure string (§15.4,
//! §25).
//!
//! Vocabulary rules mirror the sibling lanes: operation names are fixed
//! strings (`simulation.scenario.*`), statuses are CHECK-constrained
//! VARCHAR sets (no new enum types), and every persisted scenario
//! artifact carries the same disclosure — a hypothetical fold is never a
//! booked fact.

use serde_json::Value;
use uuid::Uuid;

/// Projection/spec version stamped on artifacts the lane emits.
pub const SPEC_VERSION: &str = "x04.simulation/1";

/// Command-operation names (§8.1 routing vocabulary — these ride the
/// shared command kernel as real commands; only their *payload effects*
/// are quarantined to the simulation namespace).
pub mod command {
    /// Pin a snapshot and open a scenario over it.
    pub const SCENARIO_OPEN: &str = "simulation.scenario.open";
    /// Append one validated hypothetical journal batch.
    pub const SCENARIO_POST: &str = "simulation.scenario.post";
    /// Execute the bounded fold → run row + diff report.
    pub const SCENARIO_RUN: &str = "simulation.scenario.run";
    /// Promote hypothetical batches to reviewed real-world proposals.
    pub const SCENARIO_APPLY: &str = "simulation.scenario.apply";
}

/// The disclosure every scenario artifact carries — CHECK-enforced at
/// the column, echoed on every command result. A scenario answer is a
/// hypothetical estimate, never a booked fact.
pub const SCENARIO_DISCLOSURE: &str = "HYPOTHETICAL_SCENARIO_NOT_BOOKED";

/// The session GUC the run/post/apply transactions set before any work.
/// Guard triggers on the authoritative financial tables reject *any*
/// write while it is `on` — the storage-level isolation proof: even
/// code running inside a scenario transaction cannot reach the real
/// ledger. (`SET LOCAL` only — it dies with the transaction.)
pub const SIMULATION_GUC: &str = "app.simulation_run";

/// Scenario lifecycle — `OPEN` accepts hypothetical batches and runs;
/// `PROMOTED` means its batches were packaged into proposals (the
/// scenario stays readable; it is never a merge into the books);
/// `ABANDONED` is a caller-declared dead end.
pub const STATUS_OPEN: &str = "OPEN";
pub const STATUS_PROMOTED: &str = "PROMOTED";
pub const STATUS_ABANDONED: &str = "ABANDONED";

/// Run outcomes — a run row is written once, terminal: either the
/// bounded fold completed or a resource cap parked it. Nothing in the
/// lane mutates a written run.
pub const RUN_COMPLETED: &str = "COMPLETED";
pub const RUN_PARKED: &str = "PARKED";

/// Batch lifecycle — `HYPOTHETICAL` until promoted into a proposal.
pub const BATCH_HYPOTHETICAL: &str = "HYPOTHETICAL";
pub const BATCH_PROMOTED: &str = "PROMOTED";

/// Hard ceilings for one scenario run — an unbounded simulation is a
/// defect (§15.4). Stored on the scenario at open; every run snapshots
/// the limits it enforced.
#[derive(Debug, Clone, PartialEq)]
pub struct SimulationLimits {
    /// Max pinned baseline lines materialized into the scenario store.
    pub max_baseline_lines: i64,
    /// Max hypothetical journal lines folded in one run.
    pub max_hypothetical_lines: i64,
    /// Max hypothetical batches folded in one run.
    pub max_batches: i64,
    /// `statement_timeout` for the run transaction, milliseconds.
    /// `None` disables the database-side time cap (row caps still hold).
    pub max_statement_ms: Option<i64>,
}

impl Default for SimulationLimits {
    fn default() -> Self {
        Self {
            max_baseline_lines: 100_000,
            max_hypothetical_lines: 50_000,
            max_batches: 500,
            max_statement_ms: Some(30_000),
        }
    }
}

impl SimulationLimits {
    /// Parse a caller-supplied limits block; absent fields default.
    /// Bounds are themselves bounded — a caller can only ever *tighten*
    /// below the compiled ceiling, never widen it.
    pub fn from_json(v: &Value) -> Result<Self, &'static str> {
        let obj = v.as_object().ok_or("limits_not_object")?;
        let get = |k: &str| -> Result<Option<i64>, &'static str> {
            match obj.get(k) {
                None | Some(Value::Null) => Ok(None),
                Some(n) => n
                    .as_i64()
                    .map(Some)
                    .ok_or("limit_not_integer"),
            }
        };
        let d = Self::default();
        let ms = match obj.get("max_statement_ms") {
            None => d.max_statement_ms,
            Some(Value::Null) => None,
            Some(n) => Some(n.as_i64().ok_or("limit_not_integer")?),
        };
        let out = Self {
            max_baseline_lines: get("max_baseline_lines")?.unwrap_or(d.max_baseline_lines),
            max_hypothetical_lines: get("max_hypothetical_lines")?
                .unwrap_or(d.max_hypothetical_lines),
            max_batches: get("max_batches")?.unwrap_or(d.max_batches),
            max_statement_ms: ms,
        };
        out.validate()?;
        Ok(out)
    }

    /// The ceilings are compile-time constants a caller cannot exceed —
    /// only tighten.
    pub const CEILING_BASELINE_LINES: i64 = 100_000;
    pub const CEILING_HYPOTHETICAL_LINES: i64 = 50_000;
    pub const CEILING_BATCHES: i64 = 500;
    pub const CEILING_STATEMENT_MS: i64 = 60_000;

    fn validate(&self) -> Result<(), &'static str> {
        if self.max_baseline_lines < 1 || self.max_baseline_lines > Self::CEILING_BASELINE_LINES {
            return Err("max_baseline_lines_out_of_range");
        }
        if self.max_hypothetical_lines < 1
            || self.max_hypothetical_lines > Self::CEILING_HYPOTHETICAL_LINES
        {
            return Err("max_hypothetical_lines_out_of_range");
        }
        if self.max_batches < 1 || self.max_batches > Self::CEILING_BATCHES {
            return Err("max_batches_out_of_range");
        }
        if let Some(ms) = self.max_statement_ms {
            if !(1..=Self::CEILING_STATEMENT_MS).contains(&ms) {
                return Err("max_statement_ms_out_of_range");
            }
        }
        Ok(())
    }

    /// Persisted form — round-trips through [`Self::from_json`].
    pub fn to_json(&self) -> Value {
        serde_json::json!({
            "max_baseline_lines": self.max_baseline_lines,
            "max_hypothetical_lines": self.max_hypothetical_lines,
            "max_batches": self.max_batches,
            "max_statement_ms": self.max_statement_ms,
        })
    }
}

/// `simulation.scenario.open` input.
#[derive(Debug, Clone)]
pub struct OpenSpec {
    /// The pinned X03 manifest the scenario reads — never live tables.
    pub manifest_id: Uuid,
    /// Caller-facing label (stored, bounded).
    pub label: String,
    /// Declared assumptions — free-shape JSON echoed on every artifact.
    pub assumptions: Value,
    /// Optional tighter limits (compiled ceilings still apply).
    pub limits: Option<SimulationLimits>,
}

/// `simulation.scenario.post` input — `journal_payload` is exactly the
/// `journal.post` payload shape; the lane reuses the posting validator
/// and stores it verbatim so promotion can re-issue it unchanged.
#[derive(Debug, Clone)]
pub struct PostSpec {
    pub scenario_id: Uuid,
    /// Canonical `journal.post` payload (`book_id`, `accounting_date`,
    /// `description`, `lines[]`) — validated by `posting::plan::decode`.
    pub journal_payload: Value,
    /// Optional source refs recorded on the scenario command envelope.
    pub source_refs: Vec<crate::finance::commands::SourceRef>,
}

/// `simulation.scenario.run` input.
#[derive(Debug, Clone)]
pub struct RunSpec {
    pub scenario_id: Uuid,
}

/// `simulation.scenario.apply` input — the caller declares the approver
/// quorum the promoted proposals must satisfy (the approval kernel
/// stores it verbatim as the `approver_spec`).
#[derive(Debug, Clone)]
pub struct ApplySpec {
    pub scenario_id: Uuid,
    /// `{"kind":..., "membership_ids"?|"capability"?, "quorum"?, "sod"?}`.
    pub approver_spec: Value,
    /// Approval TTL seconds (`None` → kernel default).
    pub ttl_secs: Option<i64>,
    /// Re-request nonce for the approval identity derivation (≥1).
    pub request_nonce: i64,
}

/// A promotable intent the apply path emits: the bound payload and its
/// canonical digest computed with `approval_id = None` — exactly the
/// digest the approval kernel binds.
#[derive(Debug, Clone)]
pub struct PromotionPlan {
    pub batch_id: Uuid,
    /// `journal.post` payload as stored on the batch (verbatim).
    pub payload: Value,
    /// `payload_digest` over the bound view — what the approval binds.
    pub bound_digest: String,
    /// Bound amount (journal total debits, `format_money` rendered).
    pub amount: String,
    /// Bound currency (the book's functional code).
    pub currency: String,
    /// Structured impact preview carried onto the approval row.
    pub impact_preview: Value,
}
