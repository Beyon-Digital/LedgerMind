//! What the AI layer may do with each registered command.

/// The decision for one operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Offered to a model today, non-posting, judged by the policy and by a
    /// person's click (or always a person's, for a `Review::Always` tool).
    Offer,
    /// Eligible for a later slice; not offered yet.
    Planned,
    /// Never allowed without a person, whatever any policy set says; needs an
    /// ADR-0011 amendment before it is offered.
    Always,
    /// Releasing a payment or filing a return: a person only (ADR-0011).
    Floor,
    /// Never offered to a model.
    Exclude,
    /// Worker, event or internal operation; not a model surface.
    NotForModel,
    /// Already governed by its own gate path (`journal.post`).
    GateNative,
}

impl Decision {
    pub fn as_str(self) -> &'static str {
        match self {
            Decision::Offer => "OFFER",
            Decision::Planned => "PLANNED",
            Decision::Always => "ALWAYS",
            Decision::Floor => "FLOOR",
            Decision::Exclude => "EXCLUDE",
            Decision::NotForModel => "NOT_FOR_MODEL",
            Decision::GateNative => "GATE_NATIVE",
        }
    }

    /// May a model be given a tool for this decision today?
    pub fn offered_today(self) -> bool {
        matches!(self, Decision::Offer)
    }
}

/// One row of the decision table.
#[derive(Debug, Clone, Copy)]
pub struct Row {
    pub op: &'static str,
    pub decision: Decision,
    pub reason: &'static str,
}
