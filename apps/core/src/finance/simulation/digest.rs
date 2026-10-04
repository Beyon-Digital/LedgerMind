//! Deterministic identities for the simulation lane — same reviewed
//! scheme as the sibling lanes (namespaced SHA-256, first 16 bytes as
//! the UUID), reusing `commands::digest` primitives so replays name the
//! same rows.

use uuid::Uuid;

use crate::finance::commands::digest;

/// The scenario row identity — `scenario:0` effect derivation off the
/// `simulation.scenario.open` command identity.
pub fn scenario_identity(command_id: &Uuid) -> Uuid {
    digest::effect_identity(command_id, "scenario:0")
}

/// A hypothetical batch's identity — `scenario-journal:0` off the
/// `simulation.scenario.post` command identity.
pub fn batch_identity(command_id: &Uuid) -> Uuid {
    digest::effect_identity(command_id, "scenario-journal:0")
}

/// A hypothetical line's identity — derived from the batch identity +
/// ordinal, mirroring `journal-line:{ordinal}` derivation in posting.
pub fn batch_line_identity(batch_id: &Uuid, ordinal: i32) -> Uuid {
    digest::effect_identity(batch_id, &format!("line:{ordinal}"))
}

/// The run row identity — `scenario-run:0` off the run command.
pub fn run_identity(command_id: &Uuid) -> Uuid {
    digest::effect_identity(command_id, "scenario-run:0")
}

/// The diff report identity — derived from the run identity (one
/// report per completed run).
pub fn report_identity(run_id: &Uuid) -> Uuid {
    digest::effect_identity(run_id, "report:0")
}

/// A baseline line's identity — deterministic over (scenario, pinned
/// source line) so re-materialization dedupes by construction.
pub fn baseline_line_identity(scenario_id: &Uuid, source_line_id: &Uuid) -> Uuid {
    digest::effect_identity(scenario_id, &format!("baseline-line:{source_line_id}"))
}

/// A promotion record's identity — `proposal:{ordinal}` off the
/// `simulation.scenario.apply` command identity.
pub fn proposal_identity(command_id: &Uuid, batch_id: &Uuid) -> Uuid {
    digest::effect_identity(command_id, &format!("proposal:{batch_id}"))
}
