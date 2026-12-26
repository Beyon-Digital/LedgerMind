//! Which agent profiles may use which reach tool groups (spec section 2).
//!
//! The grant only subtracts: the profile's capability ceiling and the caller's
//! own capabilities still gate every call. A profile with no grant has no reach
//! tools.

/// One profile's reach grant.
#[derive(Debug, Clone, Copy)]
pub struct ReachGrant {
    pub profile_id: &'static str,
    /// Tool groups the profile may use.
    pub groups: &'static [&'static str],
    /// May use write tools (still only in Act mode, and every write needs a
    /// recorded policy decision and a bound approval).
    pub writes: bool,
}

pub static GRANTS: &[ReachGrant] = &[
    ReachGrant {
        profile_id: "agent.ar_specialist",
        groups: &["receivables", "memory"],
        writes: true,
    },
    ReachGrant {
        profile_id: "agent.ap_specialist",
        groups: &["payables", "memory"],
        writes: true,
    },
    // The general chat profile: every group, so an Agent-mode chat can stage any
    // offered tool (each still passes the same gate and needs a person's click).
    ReachGrant {
        profile_id: "agent.copilot",
        groups: &[
            "receivables",
            "payables",
            "bills",
            "directory",
            "banking",
            "close",
            "sales",
            "procurement",
            "expenses",
            "memory",
            // An item's HSN or SAC code. Not the desks': their ceilings hold no
            // `party:write`, and a triggered run has nobody to ask.
            "items",
            // Everyday actions that post or overwrite (ADR-0011, 8 December
            // 2026). A chat group only: no desk profile and no triggered run.
            "everyday",
        ],
        writes: true,
    },
    // The GST return operator's own code stages the one tool of this group. No
    // other profile holds it, and its model is offered no write at all.
    ReachGrant {
        profile_id: "agent.tax_preparer",
        groups: &["tax_returns"],
        writes: true,
    },
];

/// The grant for `profile_id`, if any.
pub fn grant_for(profile_id: &str) -> Option<&'static ReachGrant> {
    GRANTS.iter().find(|g| g.profile_id == profile_id)
}
