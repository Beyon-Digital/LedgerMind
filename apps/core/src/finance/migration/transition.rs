//! The §7 operator-protocol transition spec — explicit and versioned.
//!
//! §7 names the machine
//! `DISCOVERED → PREFLIGHTED → QUIESCED → BACKFILLED → VERIFIED
//!  → APPROVED_FOR_CUTOVER → CANONICAL_ACTIVE` with failures falling to
//! `BLOCKED`. The kernel's persisted enum keeps its established names
//! (renaming persisted states would corrupt in-flight operations), so the
//! mapping lives here — in code — rather than in a comment:
//!
//! | §7 phase             | persisted state(s)                          |
//! |----------------------|---------------------------------------------|
//! | DISCOVERED           | PLANNED                                     |
//! | PREFLIGHTED          | PREFLIGHTED                                 |
//! | QUIESCED             | QUIESCED                                    |
//! | (fenced backfill)    | EXPANDED → BACKFILLING (durable substeps)   |
//! | BACKFILLED           | BACKFILLED                                  |
//! | VERIFIED             | VERIFIED                                    |
//! | APPROVED_FOR_CUTOVER | APPROVED_FOR_CUTOVER                        |
//! | CANONICAL_ACTIVE     | ACTIVATED                                   |
//! | BLOCKED              | FAILED (resume_state = durable checkpoint)  |
//!
//! `TRANSITION_SPEC` is the complete legal edge set. Commands do not pick
//! `from` states ad hoc: each command asserts its edge via
//! `spec_allows`/`require_edge`, so a new edge is a spec-version change,
//! never a casual UPDATE.

use super::types::OperationState;

/// Bumped when the legal edge set changes — recorded in operator evidence
/// so a report names the spec it ran under.
pub const TRANSITION_SPEC_VERSION: u32 = 2;

/// §7-name → persisted-state mapping (documentation in code).
pub const SPEC_STATE_MAP: &[(&str, OperationState)] = &[
    ("DISCOVERED", OperationState::Planned),
    ("PREFLIGHTED", OperationState::Preflighted),
    ("QUIESCED", OperationState::Quiesced),
    ("BACKFILLING(substate)", OperationState::Expanded),
    ("BACKFILLING(substate)", OperationState::Backfilling),
    ("BACKFILLED", OperationState::Backfilled),
    ("VERIFIED", OperationState::Verified),
    ("APPROVED_FOR_CUTOVER", OperationState::ApprovedForCutover),
    ("CANONICAL_ACTIVE", OperationState::Activated),
    ("BLOCKED", OperationState::Failed),
    ("ROLLED_BACK", OperationState::RolledBack),
];

/// One legal transition. `command` names the edge's driver for evidence.
#[derive(Debug, Clone, Copy)]
pub struct TransitionRule {
    pub from: &'static [OperationState],
    pub to: OperationState,
    pub command: &'static str,
}

use OperationState as S;

/// The legal edge set (spec v2). Edges are a superset of the strict §7
/// chain: every pre-activation state may roll back, a FAILED op resumes
/// into its checkpoint, and the legacy VERIFIED→ACTIVATED edge is kept so
/// operations approved under spec v1 (P09 parity + P10 binding) still land.
pub const TRANSITION_SPEC: &[TransitionRule] = &[
    // §7.1 preflight (PLANNED is re-runnable until PASS or accepted review).
    TransitionRule {
        from: &[S::Planned],
        to: S::Preflighted,
        command: "migration.preflight",
    },
    // §7.2 quiesce + fence engagement.
    TransitionRule {
        from: &[S::Preflighted],
        to: S::Quiesced,
        command: "migration.quiesce",
    },
    // Book expansion is lawful from PLANNED (pre-fence dry path, spec v1)
    // and from QUIESCED (the fenced §7 path).
    TransitionRule {
        from: &[S::Planned, S::Quiesced],
        to: S::Expanded,
        command: "migration.expand",
    },
    TransitionRule {
        from: &[S::Expanded],
        to: S::Backfilling,
        command: "migration.backfill.batch",
    },
    TransitionRule {
        from: &[S::Backfilling],
        to: S::Backfilled,
        command: "migration.backfill.batch",
    },
    TransitionRule {
        from: &[S::Backfilled],
        to: S::Verified,
        command: "migration.verify",
    },
    // §7.6 operator approval bound to exact inputs.
    TransitionRule {
        from: &[S::Verified],
        to: S::ApprovedForCutover,
        command: "migration.approve",
    },
    // §7.7 activation — the approved path (spec v2) and the legacy
    // verified+activation-intent path (spec v1, preserved).
    TransitionRule {
        from: &[S::ApprovedForCutover],
        to: S::Activated,
        command: "migration.activate",
    },
    TransitionRule {
        from: &[S::Verified],
        to: S::Activated,
        command: "migration.activate",
    },
    // Failure → BLOCKED-equivalent: mark_failed is legal from every
    // non-terminal state (the transition itself carries the checkpoint).
    TransitionRule {
        from: &[
            S::Planned,
            S::Preflighted,
            S::Quiesced,
            S::Expanded,
            S::Backfilling,
            S::Backfilled,
            S::Verified,
            S::ApprovedForCutover,
        ],
        to: S::Failed,
        command: "*mark_failed",
    },
    // Resume restores the checkpointed phase (to = resume_state, handled
    // dynamically in activate::resume — the edge is declared for audit).
    // Coordinated pre-activation rollback (§7 recovery path).
    TransitionRule {
        from: &[
            S::Planned,
            S::Preflighted,
            S::Quiesced,
            S::Expanded,
            S::Backfilling,
            S::Backfilled,
            S::Verified,
            S::ApprovedForCutover,
            S::Failed,
        ],
        to: S::RolledBack,
        command: "migration.rollback",
    },
];

/// Is `from → to` a declared edge?
pub fn spec_allows(from: OperationState, to: OperationState) -> bool {
    TRANSITION_SPEC
        .iter()
        .any(|r| r.to == to && r.from.contains(&from))
}

/// The command name that drives `to` (for evidence; first match wins).
pub fn edge_command(to: OperationState) -> &'static str {
    TRANSITION_SPEC
        .iter()
        .find(|r| r.to == to)
        .map(|r| r.command)
        .unwrap_or("unknown")
}
