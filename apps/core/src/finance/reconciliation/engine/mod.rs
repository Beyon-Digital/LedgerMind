//! K02 — the bounded reconciliation candidate/match engine (handoff §12.2,
//! §25 acceptance).
//!
//! A pure, in-memory matching engine over [`ReconciliationSubject`]s:
//! domain adapters (bank statement, book journal, open items) normalize
//! ledger artefacts into subjects — sign-normalized amounts, available
//! residual, dates, tokens, source version — and this engine proposes
//! bounded match candidates under a versioned [`TolerancePolicy`], then
//! validates a selection into the lock set K03's commit transaction takes.
//!
//! Contract:
//! - **Bounded, indexed, deterministic.** Per-currency index, plausible
//!   window, capped subset enumeration — `ManyToMany` is never searched,
//!   it reports the typed [`MatchTruth::Unsupported`] truth.
//! - **Rules propose; ranking orders; validation accepts.** Ranking is a
//!   sort order, never an acceptance decision.
//! - **Conserving.** Every allocation sits within its subject's observed
//!   residual; `difference` (Σ right − Σ left) is recorded, never plugged.
//! - **Stable ids.** Candidate ids are content-derived sha256 digests over
//!   (rule, policy identity, sorted member content) — order-independent.
//! - **No fallback.** An unknown candidate id is rejected; the engine
//!   never substitutes candidate zero, a first candidate, or a "closest".

pub mod candidates;
pub mod digest;
pub mod error;
pub mod generate;
pub mod policy;
pub mod types;
pub mod validate;

pub use candidates::{CandidateSet, MatchAllocation, MatchCandidate, RankKey, SubjectOutcome};
pub use error::MatchError;
pub use generate::generate_candidates;
pub use policy::{
    TolerancePolicy, MAX_CANDIDATES_PER_ANCHOR, MAX_GROUP_SIZE, MAX_SUBSET_EVALUATIONS,
    MAX_WINDOW_SIZE,
};
pub use types::{MatchRule, MatchTruth, ReconciliationSubject, Side, SubjectKind, SubjectRef};
pub use validate::{validate_match, SubjectLock, ValidatedMatch};
