use super::*;

fn outcome(success: bool) -> GateOutcome {
    GateOutcome {
        success,
        aggregate_version: 1,
        error_details: (!success).then(|| "refused".to_string()),
        deduplicated: false,
    }
}

fn held() -> GateHeld {
    GateHeld {
        approval_id: Some(Uuid::from_u128(1)),
        work_item_id: None,
        reason: "held_for_review:not_an_approver".to_string(),
    }
}

fn result(
    submitted: bool,
    denied: bool,
    status: Option<GateOutcome>,
    held: Option<GateHeld>,
) -> GateResult {
    GateResult {
        submitted,
        authorization_denied: denied,
        status,
        audit_id: None,
        held,
    }
}

/// Every shape a gate result can take, with what each means for the suggestion
/// it was run for. A suggestion is accepted only when the journal posted; the
/// attempt is spent only on a verdict the gate records as final.
#[test]
fn only_a_posted_journal_settles_a_suggestion() {
    // (the result, settles the suggestion, the attempt is spent)
    let cases = [
        // Posted, and a replay of a post.
        (result(true, false, Some(outcome(true)), None), true, false),
        // A scope refusal: nothing was audited or recorded.
        (result(false, true, None, None), false, false),
        // A policy or authority denial: refused, and the gate recorded it.
        (result(true, true, Some(outcome(false)), None), false, true),
        // A failure inside the gate, such as a closed period or a bad account.
        (result(true, false, Some(outcome(false)), None), false, true),
        // Held for an approver the caller was not: nothing posted.
        (result(true, false, None, Some(held())), false, true),
        // Committed but not confirmed: it may have landed, so a replay decides.
        (result(true, false, None, None), false, false),
        // Held beside a status is still held, never posted.
        (
            result(true, false, Some(outcome(true)), Some(held())),
            false,
            true,
        ),
        // A denial wins over a status that reads as success.
        (result(true, true, Some(outcome(true)), None), false, true),
    ];
    for (i, (r, settles, spent)) in cases.iter().enumerate() {
        assert_eq!(r.settles_suggestion(), *settles, "case {i}: {r:?}");
        assert_eq!(r.is_final_refusal(), *spent, "case {i}: {r:?}");
    }
}

/// The two answers never overlap: a result that settled the suggestion is not a
/// refusal, whatever the flags.
#[test]
fn a_settled_result_is_never_a_final_refusal() {
    for submitted in [false, true] {
        for denied in [false, true] {
            for held_flag in [false, true] {
                for status in [None, Some(outcome(true)), Some(outcome(false))] {
                    let r = result(submitted, denied, status, held_flag.then(held));
                    assert!(!(r.settles_suggestion() && r.is_final_refusal()), "{r:?}");
                }
            }
        }
    }
}
