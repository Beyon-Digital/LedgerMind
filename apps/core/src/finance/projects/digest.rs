//! Deterministic identities for the projects lane — the reviewed
//! `SHA-256(namespace\0key)[:16]` scheme: replays name the same rows
//! and no write consults fresh randomness.

use uuid::Uuid;

use crate::finance::commands::digest;

fn derive_uuid(namespace: &str, key: &str) -> Uuid {
    let d = digest::sha256(format!("{namespace}\0{key}").as_bytes());
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&d[..16]);
    Uuid::from_bytes(bytes)
}

/// `proj_projects.project_id` — deterministic per create command.
pub fn project_identity(command_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/projects/project/v1",
        &format!("{command_id}"),
    )
}

/// `proj_project_events.event_id` — per command and slot.
pub fn project_event_identity(command_id: &Uuid, key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/projects/project-event/v1",
        &format!("{command_id}:{key}"),
    )
}

/// `proj_cost_centers.cost_center_id` — deterministic per create command.
pub fn cost_center_identity(command_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/projects/cost-center/v1",
        &format!("{command_id}"),
    )
}

/// `proj_budgets.budget_id` — deterministic per create command.
pub fn budget_identity(command_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/projects/budget/v1",
        &format!("{command_id}"),
    )
}

/// `proj_budget_events.event_id` — deterministic per (budget, dedupe
/// key): the semantic transition's identity, so a replayed or doubly-
/// submitted transition names the same journal row.
pub fn budget_event_identity(budget_id: &Uuid, dedupe_key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/projects/budget-event/v1",
        &format!("{budget_id}:{dedupe_key}"),
    )
}

/// `proj_commitments.commitment_id` — deterministic per create command.
pub fn commitment_identity(command_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/projects/commitment/v1",
        &format!("{command_id}"),
    )
}

/// `proj_commitment_events.event_id` — per command and slot.
pub fn commitment_event_identity(command_id: &Uuid, key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/projects/commitment-event/v1",
        &format!("{command_id}:{key}"),
    )
}

/// `proj_time_entries.time_entry_id` — deterministic per create command.
pub fn time_entry_identity(command_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/projects/time-entry/v1",
        &format!("{command_id}"),
    )
}

/// `proj_cost_entries.cost_entry_id` — deterministic per record command.
pub fn cost_entry_identity(command_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/projects/cost-entry/v1",
        &format!("{command_id}"),
    )
}

/// `proj_rate_profiles.rate_profile_id` — deterministic per create
/// command.
pub fn rate_profile_identity(command_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/projects/rate-profile/v1",
        &format!("{command_id}"),
    )
}

/// `proj_rate_versions.rate_version_id` — per (profile, version no).
pub fn rate_version_identity(rate_profile_id: &Uuid, version_no: i32) -> Uuid {
    derive_uuid(
        "ledgermind/finance/projects/rate-version/v1",
        &format!("{rate_profile_id}:{version_no}"),
    )
}

/// `proj_rate_version_lines.rate_line_id` — per (version, rate key).
pub fn rate_line_identity(rate_version_id: &Uuid, rate_key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/projects/rate-line/v1",
        &format!("{rate_version_id}:{rate_key}"),
    )
}

/// `proj_milestones.milestone_id` — per (project, seq).
pub fn milestone_identity(project_id: &Uuid, seq: i32) -> Uuid {
    derive_uuid(
        "ledgermind/finance/projects/milestone/v1",
        &format!("{project_id}:{seq}"),
    )
}

/// `proj_recur_templates.template_id` — deterministic per create command.
pub fn template_identity(command_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/projects/recur-template/v1",
        &format!("{command_id}"),
    )
}

/// `proj_recur_template_versions.template_version_id` — per (template,
/// version no).
pub fn template_version_identity(template_id: &Uuid, version_no: i32) -> Uuid {
    derive_uuid(
        "ledgermind/finance/projects/template-version/v1",
        &format!("{template_id}:{version_no}"),
    )
}

/// `proj_recur_occurrences.occurrence_id` — deterministic per
/// (template, occurrence key): the same stable identity the UNIQUE
/// constraint enforces, so a generated occurrence is named once.
pub fn occurrence_identity(template_id: &Uuid, occurrence_key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/projects/occurrence/v1",
        &format!("{template_id}:{occurrence_key}"),
    )
}

/// `proj_recur_events.event_id` — per command and slot.
pub fn recur_event_identity(command_id: &Uuid, key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/projects/recur-event/v1",
        &format!("{command_id}:{key}"),
    )
}

/// `proj_recur_usage.usage_id` — deterministic per
/// (template, period, usage key).
pub fn usage_identity(template_id: &Uuid, period_key: &str, usage_key: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/projects/usage/v1",
        &format!("{template_id}:{period_key}:{usage_key}"),
    )
}

/// `proj_wip_policies.policy_id` — per (entity, code, version).
pub fn wip_policy_identity(entity_id: &Uuid, code: &str, version_no: i32) -> Uuid {
    derive_uuid(
        "ledgermind/finance/projects/wip-policy/v1",
        &format!("{entity_id}:{code}:{version_no}"),
    )
}

/// `proj_wip_evaluations.evaluation_id` — per (project, policy, kind,
/// as_of): the same identity the UNIQUE constraint enforces.
pub fn wip_evaluation_identity(
    project_id: &Uuid,
    policy_id: &Uuid,
    kind: &str,
    as_of: &str,
) -> Uuid {
    derive_uuid(
        "ledgermind/finance/projects/wip-evaluation/v1",
        &format!("{project_id}:{policy_id}:{kind}:{as_of}"),
    )
}

/// `proj_allocation_drivers.driver_id` — deterministic per create
/// command.
pub fn driver_identity(command_id: &Uuid) -> Uuid {
    derive_uuid(
        "ledgermind/finance/projects/allocation-driver/v1",
        &format!("{command_id}"),
    )
}

/// `proj_allocations.allocation_id` — per (driver, source ref): the
/// same identity the UNIQUE constraint enforces, so a re-run names the
/// same distribution.
pub fn allocation_identity(driver_id: &Uuid, source_ref: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/projects/allocation/v1",
        &format!("{driver_id}:{source_ref}"),
    )
}

/// `proj_allocation_lines.allocation_line_id` — per (run, seq).
pub fn allocation_line_identity(allocation_id: &Uuid, seq: i32) -> Uuid {
    derive_uuid(
        "ledgermind/finance/projects/allocation-line/v1",
        &format!("{allocation_id}:{seq}"),
    )
}

/// The stable dedupe key for the recurring-generation job of one
/// occurrence — re-enqueue answers with the existing job row.
pub fn generation_job_key(template_id: &Uuid, occurrence_key: &str) -> String {
    format!("projects-recur-gen:{template_id}:{occurrence_key}")
}

/// The stable dedupe key for the generated draft of one occurrence —
/// the `commercial.document.draft` idempotency key under which
/// `documents::digest::document_identity` derives the header id.
pub fn occurrence_draft_key(occurrence_id: &Uuid) -> String {
    format!("projects.recurring.draft:{occurrence_id}")
}

/// The stable dedupe key for one commitment's open budget-shortfall
/// WorkItem — repeated denials converge on one open task.
pub fn budget_shortfall_key(commitment_id: &Uuid) -> String {
    format!("projects-budget-shortfall:{commitment_id}")
}

/// One open renewal-review task per template at a term boundary.
pub fn renewal_key(template_id: &Uuid, term_index: i32) -> String {
    format!("projects-recur-renewal:{template_id}:{term_index}")
}

/// A derived command id for a child write inside one command — the
/// recurring-generation draft uses `command_slot(parent, "recur-draft")`
/// so the child write's `created_command_id` is deterministic and
/// replay-consistent inside the same UoW.
pub fn command_slot(command_id: &Uuid, slot: &str) -> Uuid {
    derive_uuid(
        "ledgermind/finance/projects/command-slot/v1",
        &format!("{command_id}:{slot}"),
    )
}
