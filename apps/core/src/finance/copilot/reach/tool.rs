//! The reach tool contract (spec `design-2b.md` section 3).
//!
//! A reach tool is one AI-facing wrapper over one registered command. It owns
//! everything specific to that command: how raw model arguments are normalised
//! and pinned, which facts policy rules may see, how the write executes through
//! the real domain service, and how a person reads it. Nothing generic knows
//! about any particular command; the decision table (`decisions.rs`) decides
//! whether a tool may be offered at all.

use std::future::Future;
use std::pin::Pin;

use serde_json::Value;

use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::Execution;
use crate::finance::copilot::act_gate::ObserveFn;
use crate::finance::copilot::readable::{undo_sentence, Accounts, ReadableChange, Tax};

pub type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// How a policy ALLOW treats this tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Review {
    /// The workspace policy decides (it may ALLOW).
    Policy,
    /// Never allowed without a person, whatever the policy says. Needs the
    /// ADR-0011 amendment before any such tool is offered.
    Always,
}

/// How an autonomous write is undone (ADR-0011 item 6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Undo {
    /// The write only creates something a person can discard.
    CreationOnly,
    /// A person runs the compensating action (text says which).
    Person(&'static str),
    /// No Undo in the app's activity log: the whole sentence is shown as written,
    /// and says what cannot be taken back. Only for `Review::Always` tools, whose
    /// every write a person approved.
    Manual(&'static str),
}

/// Why staging or a gate check refused. The text is safe for a model: a reason
/// class, never a threshold, cap or rule key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReachError {
    /// The arguments are not acceptable (unknown key, float, bad value).
    Invalid(String),
    /// The call is not allowed here (not offered, profile, capability).
    Refused(String),
    /// A read failed (infrastructure).
    Dependency(String),
}

impl std::fmt::Display for ReachError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReachError::Invalid(m) | ReachError::Refused(m) | ReachError::Dependency(m) => {
                write!(f, "{m}")
            }
        }
    }
}

impl std::error::Error for ReachError {}

/// The bound resource a write acts on, so a material change invalidates the
/// approval (`approvals.source_version`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub kind: String,
    pub id: String,
    pub version: Option<i64>,
}

/// What a tool adds to the policy facts, computed read-only at staging.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ToolFacts {
    /// Exact 4-dp money string, when the write has an amount.
    pub amount: Option<String>,
    pub currency: Option<String>,
    /// Extra facts; only keys the tool declares in `fact_keys` are accepted.
    pub extra: serde_json::Map<String, Value>,
    pub source: Option<Source>,
    /// What the approver reads (names, numbers) but policy rules never see. Part
    /// of the facts hash, so a renamed party or a moved number makes a parked
    /// write stale.
    pub display: serde_json::Map<String, Value>,
}

impl ToolFacts {
    /// The canonical JSON the facts hash is taken over.
    pub fn canonical(&self) -> Value {
        serde_json::json!({
            "amount": self.amount,
            "currency": self.currency,
            "extra": self.extra,
            "source": self.source.as_ref().map(|s| serde_json::json!({
                "kind": s.kind, "id": s.id, "version": s.version,
            })),
            "display": self.display,
        })
    }
}

/// One AI-facing wrapper over one command.
pub trait ReachTool: Send + Sync + 'static {
    /// The model-facing name (e.g. `ar.draft_invoice`).
    fn name(&self) -> &'static str;
    /// The registered command it runs (a row in the decision table).
    fn op(&self) -> &'static str;
    /// Capabilities the caller must hold ALL of, stricter than the boundary's
    /// any-of.
    fn caps_all(&self) -> &'static [&'static str] {
        &[]
    }
    fn review(&self) -> Review {
        Review::Policy
    }
    /// The only extra fact keys this tool may add.
    fn fact_keys(&self) -> &'static [&'static str] {
        &[]
    }
    /// Does this write carry money? Defaults to true so a new tool cannot forget:
    /// an amount-bearing tool must produce an exact amount and a currency, or it
    /// is refused rather than silently judged without them (a missing amount
    /// would otherwise defeat every amount cap).
    fn amount_bearing(&self) -> bool {
        true
    }
    fn undo(&self) -> Undo;
    /// The registered command a person runs to undo this write, when it has
    /// one: `Some` exactly when [`Self::undo`] is `Undo::Person`, so the undo
    /// words and the undo command come from one declaration.
    fn compensator(&self) -> Option<&'static str>;
    /// The groups this tool belongs to; a profile's reach grant names the groups
    /// it may use (`grants.rs`).
    fn groups(&self) -> &'static [&'static str];
    /// What the model reads (at most 240 characters).
    fn description(&self) -> &'static str;
    /// JSON Schema for the model-facing arguments (`additionalProperties: false`).
    fn schema(&self) -> Value;
    /// The tenant scope the approving click must hold, re-checked at execution.
    fn required_scope(&self) -> &'static str {
        "ledger:write"
    }
    /// Reject unknown keys, floats and model-supplied pinned keys; apply pins;
    /// canonicalise values. Must be idempotent: `normalise(normalise(x)) ==
    /// normalise(x)`. Never rounds a decimal.
    fn normalise(&self, raw: &Value) -> Result<Value, ReachError>;
    /// Read-only facts for the normalised payload.
    fn facts<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<ToolFacts, ReachError>>;
    /// Run the command through its real domain service. Called only by the gate,
    /// inside an `ActGrant`, with the approval already decided.
    fn exec<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        idempotency_key: &'a str,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<Execution, CommandError>>;
    /// Reads the bound resource's version inside the write's transaction.
    fn observe(&self, _payload: &Value) -> Option<ObserveFn> {
        None
    }
    /// What the approver reads: the readable change (v2). The rule that allowed
    /// or held the write is not part of it; reads add that from the recorded
    /// decision.
    fn readable(&self, _payload: &Value, _facts: &ToolFacts) -> ReadableChange {
        ReadableChange::new(
            self.name(),
            Accounts::None {
                reason: "No ledger account is touched.".to_string(),
            },
            Tax::None {
                reason: "No tax is recorded.".to_string(),
            },
            undo_sentence(self.undo()),
        )
    }
    /// What is frozen into the shared approval row and its review work item,
    /// which other members of the workspace can list. Defaults to the full
    /// preview; a tool whose content is private to one person overrides it so
    /// the content stays in the chat (the parked proposal), not the shared row.
    fn approval_view(&self, payload: &Value, facts: &ToolFacts) -> ReadableChange {
        self.readable(payload, facts)
    }
}
