//! Properties of the sliced eval driver (Phase 2e-5, requirement 5.2), kept
//! out of the `enterprise` module because the container suites include that
//! module's source and have no proptest.
//!
//! The simulation below drives the same pure functions the worker's slice
//! loop calls (`slice_step`, `apply_case`, `end_slice`), and carries progress
//! between slices only through the persisted `summary` jsonb
//! (`EvalProgress::summary` then `EvalProgress::restore`), exactly as one job
//! hands a run to the next.

use proptest::prelude::*;

use super::enterprise::{
    apply_case, end_slice, slice_step, CaseOutcome, CaseVerdict, EvalCaps, EvalFinish,
    EvalProgress, ProviderFailure, SliceEnd, SliceStep, EVAL_CASE_TIMEOUT_MS, EVAL_LEASE_MARGIN_MS,
    EVAL_MAX_CONSECUTIVE_FAILURES, EVAL_MAX_IDLE_SLICES, EVAL_MIN_CASE_WINDOW_MS, MAX_EVAL_CASES,
    MAX_EVAL_COST_MICROS, MAX_EVAL_TOKENS,
};

/// What the scripted provider does for one case.
#[derive(Debug, Clone)]
enum Scripted {
    Ok {
        passed: bool,
        claims: i64,
        tokens: i64,
        cost: i64,
    },
    Fail {
        kind: ProviderFailure,
        charge: i64,
    },
}

impl Scripted {
    fn outcome(&self, case_key: &str) -> CaseOutcome {
        match self {
            Self::Ok {
                passed,
                claims,
                tokens,
                cost,
            } => CaseOutcome::Answered {
                verdict: CaseVerdict {
                    case_key: case_key.to_string(),
                    passed: *passed && *claims == 0,
                    unsupported_claims: *claims,
                },
                tokens: *tokens,
                cost_micros: *cost,
            },
            Self::Fail { kind, charge } => CaseOutcome::ProviderFailed {
                case_key: case_key.to_string(),
                kind: *kind,
                charged_tokens: *charge,
            },
        }
    }
}

/// One slice's clock: the first `fits` cases see a window long enough to
/// start, every later check sees a window that is too short.
#[derive(Debug, Clone)]
struct SliceClock {
    fits: usize,
    long_ms: i64,
    short_ms: i64,
}

#[derive(Debug, Clone, PartialEq)]
enum End {
    Finished(EvalFinish),
    Cancelled,
}

#[derive(Debug)]
struct Sim {
    end: End,
    progress: EvalProgress,
    /// Slices in a row that yielded having scored nothing, when the run
    /// ended.
    trailing_idle: u32,
}

fn key(i: usize) -> String {
    format!("case-{i:05}")
}

/// Run the slice loop. `clocks = None` is the single pass: one slice that
/// never runs out of time.
fn simulate(
    caps: &EvalCaps,
    script: &[Scripted],
    clocks: Option<&[SliceClock]>,
    cancel_before_slice: Option<usize>,
    model: &str,
) -> Result<Sim, TestCaseError> {
    let mut p = EvalProgress::default();
    let mut slice = 0usize;
    let mut trailing_idle = 0u32;
    loop {
        prop_assert!(slice < 10_000, "the slice loop is bounded");
        if cancel_before_slice == Some(slice) {
            return Ok(Sim {
                end: End::Cancelled,
                progress: p,
                trailing_idle,
            });
        }
        // The worker resumes from the persisted summary only.
        p = EvalProgress::restore(
            p.tokens,
            p.cost_micros,
            p.cases_scored,
            p.cases_passed,
            p.unsupported_claims,
            &p.summary(model, None),
        );
        let clock = clocks.map(|c| c[slice % c.len()].clone());
        // Keyset resume: the next case is the one after the cursor.
        let mut next = match &p.cursor {
            Some(k) => script
                .iter()
                .enumerate()
                .position(|(i, _)| &key(i) == k)
                .map(|i| i + 1)
                .unwrap_or(script.len()),
            None => 0,
        };
        let room = usize::try_from(caps.max_cases.saturating_sub(p.cases_scored)).unwrap_or(0);
        let last = next.saturating_add(room).min(script.len());
        let mut scored_here = 0u32;
        let stopped = loop {
            let window = match &clock {
                None => 3_600_000,
                Some(c) if (scored_here as usize) < c.fits => c.long_ms,
                Some(c) => c.short_ms,
            };
            match slice_step(&p, caps, next < last, window) {
                SliceStep::Finish(f) => break Some(f),
                SliceStep::Yield => break None,
                SliceStep::Score { timeout_ms } => {
                    // A case only starts with time for it, inside the window.
                    prop_assert!(timeout_ms >= EVAL_MIN_CASE_WINDOW_MS - EVAL_LEASE_MARGIN_MS);
                    prop_assert!(timeout_ms <= EVAL_CASE_TIMEOUT_MS);
                    prop_assert!(timeout_ms <= window - EVAL_LEASE_MARGIN_MS);
                    // Once a cap is reached, no further case is scored.
                    prop_assert!(p.tokens < caps.max_tokens);
                    prop_assert!(p.cost_micros < caps.max_cost_micros);
                    prop_assert!(p.cases_scored < caps.max_cases);
                    prop_assert!(p.consecutive_failures < EVAL_MAX_CONSECUTIVE_FAILURES);
                    let before = p.clone();
                    apply_case(&mut p, &script[next].outcome(&key(next)));
                    // Counters never decrease.
                    prop_assert!(p.tokens >= before.tokens);
                    prop_assert!(p.cost_micros >= before.cost_micros);
                    prop_assert_eq!(p.cases_scored, before.cases_scored + 1);
                    prop_assert!(p.cases_passed >= before.cases_passed);
                    prop_assert!(p.unsupported_claims >= before.unsupported_claims);
                    next += 1;
                    scored_here += 1;
                }
            }
        };
        if stopped.is_none() && scored_here == 0 {
            trailing_idle += 1;
        } else {
            trailing_idle = 0;
        }
        let finish = match stopped {
            Some(f) => Some(f),
            None => match end_slice(&mut p, scored_here) {
                SliceEnd::Finish(f) => Some(f),
                SliceEnd::Continue => None,
            },
        };
        if let Some(f) = finish {
            return Ok(Sim {
                end: End::Finished(f),
                progress: p,
                trailing_idle,
            });
        }
        slice += 1;
    }
}

fn scripted() -> impl Strategy<Value = Scripted> {
    prop_oneof![
        3 => (any::<bool>(), 0i64..3, -5i64..3_000, -5i64..3_000).prop_map(
            |(passed, claims, tokens, cost)| Scripted::Ok { passed, claims, tokens, cost }
        ),
        1 => (prop_oneof![Just(ProviderFailure::Timeout), Just(ProviderFailure::Error)],
              -5i64..3_000)
            .prop_map(|(kind, charge)| Scripted::Fail { kind, charge }),
    ]
}

fn caps() -> impl Strategy<Value = EvalCaps> {
    (
        prop_oneof![1i64..20_000, 1i64..=MAX_EVAL_TOKENS],
        prop_oneof![1i64..20_000, 1i64..=MAX_EVAL_COST_MICROS],
        prop_oneof![1i32..40, 1i32..=MAX_EVAL_CASES],
    )
        .prop_map(|(max_tokens, max_cost_micros, max_cases)| EvalCaps {
            max_tokens,
            max_cost_micros,
            max_cases,
        })
}

fn clock() -> impl Strategy<Value = SliceClock> {
    (
        prop_oneof![1 => Just(0usize), 3 => 1usize..5],
        EVAL_MIN_CASE_WINDOW_MS..600_000,
        0i64..EVAL_MIN_CASE_WINDOW_MS,
    )
        .prop_map(|(fits, long_ms, short_ms)| SliceClock {
            fits,
            long_ms,
            short_ms,
        })
}

/// The run-level result two drivings must agree on.
fn result(sim: &Sim) -> (End, i64, i64, i32, i32, i32, Vec<serde_json::Value>) {
    let p = &sim.progress;
    (
        sim.end.clone(),
        p.tokens,
        p.cost_micros,
        p.cases_scored,
        p.cases_passed,
        p.unsupported_claims,
        p.verdicts.clone(),
    )
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

    /// Property 15: sliced eval equivalence under caps, charges, breaker and
    /// cancel. For any caps within `MAX_EVAL_*`, any per-case provider
    /// outcomes (answers with spend, timeouts and errors with a charge), any
    /// slice windows (including slices with no time for a case) and an
    /// optional cancel between slices: processing in slices gives the same
    /// state, counters and verdicts as one pass (unless the run was
    /// cancelled or ran out of progress); `cases_scored <= max_cases`; no
    /// case is scored once a cap is reached; counters never decrease; three
    /// consecutive provider failures always end the run FAILED; three idle
    /// slices always end it FAILED; no case is scored after a cancel.
    /// Validates: Requirements 5.2
    #[test]
    fn sliced_eval_matches_one_pass_and_stays_bounded(
        caps in caps(),
        script in proptest::collection::vec(scripted(), 1..30),
        clocks in proptest::collection::vec(clock(), 1..6),
        cancel in proptest::option::weighted(0.2, 0usize..6),
    ) {
        let whole = simulate(&caps, &script, None, None, "m")?;
        let sliced = simulate(&caps, &script, Some(&clocks), cancel, "m")?;

        for sim in [&whole, &sliced] {
            prop_assert!(sim.progress.cases_scored <= caps.max_cases);
            prop_assert!(sim.progress.tokens >= 0 && sim.progress.cost_micros >= 0);
            // Three failures in a row always end the run FAILED, naming the
            // kind of the last one.
            if sim.progress.consecutive_failures >= EVAL_MAX_CONSECUTIVE_FAILURES {
                let kind = sim.progress.last_failure.expect("a failure was recorded");
                prop_assert_eq!(
                    &sim.end,
                    &End::Finished(EvalFinish::Failed(format!(
                        "eval_provider_failing:{}",
                        kind.as_str()
                    )))
                );
            }
        }

        // The single pass never yields, so it never idles.
        prop_assert!(!matches!(
            &whole.end,
            End::Finished(EvalFinish::Failed(r)) if r == "eval_no_progress"
        ));

        // Three idle slices in a row end the run FAILED, and only they do.
        let no_progress = matches!(
            &sliced.end,
            End::Finished(EvalFinish::Failed(r)) if r == "eval_no_progress"
        );
        prop_assert_eq!(no_progress, sliced.trailing_idle >= EVAL_MAX_IDLE_SLICES);
        if no_progress {
            prop_assert_eq!(sliced.trailing_idle, EVAL_MAX_IDLE_SLICES);
        }

        match &sliced.end {
            End::Cancelled => {
                // No case is scored after a cancel: the run stops where the
                // last slice left it, a prefix of the single pass.
                prop_assert!(sliced.progress.cases_scored <= whole.progress.cases_scored);
                prop_assert!(sliced.progress.tokens <= whole.progress.tokens);
                let n = sliced.progress.verdicts.len();
                prop_assert_eq!(&sliced.progress.verdicts[..], &whole.progress.verdicts[..n]);
            }
            _ if no_progress => {
                prop_assert!(sliced.progress.cases_scored <= whole.progress.cases_scored);
            }
            _ => prop_assert_eq!(result(&sliced), result(&whole)),
        }
    }
}
