use uuid::Uuid;

use super::*;

/// Every accept of one suggestion anchors on the same execution identity, and
/// two suggestions, or the same suggestion in two workspaces, never share one.
#[test]
fn the_accept_execution_id_names_one_suggestion_in_one_workspace() {
    let one = Uuid::from_u128(1);
    let two = Uuid::from_u128(2);
    assert_eq!(execution_id("t-a", one), execution_id("t-a", one));
    assert_ne!(execution_id("t-a", one), execution_id("t-a", two));
    assert_ne!(execution_id("t-a", one), execution_id("t-b", one));
    assert_ne!(
        execution_id("t-a", one),
        one,
        "the id is derived, not copied"
    );
}

/// The command is the same operation the authority table, the AI decision table
/// and the person-only list all name.
#[test]
fn the_reject_command_is_named_everywhere_it_must_be() {
    assert_eq!(OP_REJECT, "agent.suggestion.reject");
    assert!(crate::finance::commands::authority::policy_for(OP_REJECT).is_some());
    assert!(crate::finance::commands::PERSON_ONLY_OPS.contains(&OP_REJECT));
    assert!(crate::finance::copilot::act_gate::excluded_reason(OP_REJECT).is_some());
}
