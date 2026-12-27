//! The person-only guard (AI-first surface, requirement 1.5).
//!
//! Some commands are a person's own act: undoing or reviewing what the AI did
//! on its own, and reversing a journal. `act_gate::excluded_reason` keeps an
//! AI-originated call away from them, but it runs only inside the gate, so a
//! service principal (a worker or an integration) whose membership grants the
//! capability could still call the route. Every such command therefore calls
//! [`require_user_principal`] first, before any read or write, and the list of
//! them is one constant, [`PERSON_ONLY_OPS`], that the tests iterate. Later
//! slices extend the list as they add person-only commands.

use crate::finance::authorization::{Principal, ResolvedExecutionContext};

use super::error::CommandError;

/// The commands that only a person (`Principal::User`) may run.
pub const PERSON_ONLY_OPS: &[&str] = &[
    "agent.activity.acknowledge",
    "agent.activity.undo",
    "agent.suggestion.reject",
    "banking.account.store_details",
    "journal.reverse",
    "payments.run.download",
    "payments.run.mark_returned",
    "payroll.assignment.revise",
    "payroll.component.upsert",
    "payroll.declaration.revise",
    "payroll.employee.enroll",
    "payroll.employee.revise",
    "payroll.liability.record_payment",
    "payroll.liability.reverse_payment",
    "payroll.pay_run.create",
    "payroll.register.accept",
    "payroll.register.discard",
    "payroll.register.map",
    "payroll.register.read",
    "payroll.rules.review",
    "payroll.run.adjust",
    "payroll.run.decide",
    "payroll.run.discard",
    "payroll.run.post",
    "payroll.run.prepare",
    "payroll.run.recompute",
    "payroll.run.reverse",
    "payroll.run.submit",
    "payroll.run.withdraw",
    "payroll.salary.record_payment",
    "payroll.salary.reverse_payment",
    "payroll.settings.save",
    "payroll.structure.revise",
    "workflow.inbox.mark_seen",
    "workflow.policy.apply_preset",
];

/// Refuse a service principal with `FORBIDDEN person_required`. A person passes.
///
/// Called as the first statement of every operation in [`PERSON_ONLY_OPS`].
pub fn require_user_principal(ctx: &ResolvedExecutionContext) -> Result<(), CommandError> {
    match ctx.principal() {
        Principal::User(_) => Ok(()),
        Principal::ServicePrincipal(_) => Err(CommandError::forbidden("person_required")),
    }
}
