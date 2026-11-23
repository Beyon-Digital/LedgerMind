//! Properties of the sliced eval driver (Phase 2e-5, requirement 5.2), kept
//! out of the `enterprise` module because the container suites include that
//! module's source and have no proptest.
//!
//! The simulation below drives the same pure functions the worker's slice
//! loop calls (`slice_window_ms`, `case_timeout_ms`, `slice_step`,
//! `apply_case`, `end_slice`), and carries progress
//! between slices only through the persisted `summary` jsonb
//! (`EvalProgress::summary` then `EvalProgress::restore`), exactly as one job
//! hands a run to the next.

use proptest::prelude::*;

use super::enterprise::{
    apply_case, case_fits, case_timeout_ms, end_slice, slice_step, slice_window_ms, CaseOutcome,
    CaseVerdict, EvalCaps, EvalFinish, EvalProgress, ProviderFailure, SliceEnd, SliceStep,
    EVAL_CASE_TIMEOUT_MS, EVAL_LEASE_MARGIN_MS, EVAL_MAX_CONSECUTIVE_FAILURES,
    EVAL_MAX_IDLE_SLICES, EVAL_MIN_CASE_WINDOW_MS, EVAL_SLICE_SLACK_MS, MAX_EVAL_CASES,
    MAX_EVAL_COST_MICROS, MAX_EVAL_TOKENS,
};

/// What the scripted provider answers for one case, given the time.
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

/// One case as the provider sees it: what it answers, how long it takes,
/// and what a call that runs out of time is charged.
#[derive(Debug, Clone)]
struct Case {
    answer: Scripted,
    latency_ms: i64,
    timeout_charge: i64,
}

impl Case {
    /// The provider's outcome under `timeout_ms`: a call slower than its
    /// timeout ends `timeout` with its charge, as a real provider does.
    fn outcome(&self, case_key: &str, timeout_ms: i64) -> CaseOutcome {
        if self.latency_ms > timeout_ms {
            return CaseOutcome::ProviderFailed {
                case_key: case_key.to_string(),
                kind: ProviderFailure::Timeout,
                charged_tokens: self.timeout_charge,
            };
        }
        match &self.answer {
            Scripted::Ok {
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
            Scripted::Fail { kind, charge } => CaseOutcome::ProviderFailed {
                case_key: case_key.to_string(),
                kind: *kind,
                charged_tokens: *charge,
            },
        }
    }

    /// The time the call holds the slice: never past its timeout.
    fn spent_ms(&self, timeout_ms: i64) -> i64 {
        self.latency_ms.min(timeout_ms)
    }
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
    /// Whether any slice yielded having scored nothing.
    any_idle: bool,
}

fn key(i: usize) -> String {
    format!("case-{i:05}")
}

/// How the run is driven.
#[derive(Debug, Clone, Copy)]
enum Drive<'a> {
    /// One slice that never runs out of time, every case with `timeout_ms`.
    OnePass { timeout_ms: i64 },
    /// Slices of a job whose granted lease is `lease_ms`; slice `n` spends
    /// `startup_ms[n % len]` before its first case.
    Sliced {
        lease_ms: i64,
        startup_ms: &'a [i64],
    },
}

/// Run the slice loop the worker runs, carrying progress between slices
/// only through the persisted summary.
fn simulate(
    caps: &EvalCaps,
    cases: &[Case],
    drive: Drive<'_>,
    cancel_before_slice: Option<usize>,
    model: &str,
) -> Result<Sim, TestCaseError> {
    let mut p = EvalProgress::default();
    let mut slice = 0usize;
    let mut trailing_idle = 0u32;
    let mut any_idle = false;
    loop {
        prop_assert!(slice < 10_000, "the slice loop is bounded");
        if cancel_before_slice == Some(slice) {
            return Ok(Sim {
                end: End::Cancelled,
                progress: p,
                trailing_idle,
                any_idle,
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
        // Every slice renews its lease, so its window and its case timeout
        // come from the granted length alone.
        let (mut left, timeout) = match drive {
            Drive::OnePass { timeout_ms } => (i64::MAX / 2, Some(timeout_ms)),
            Drive::Sliced {
                lease_ms,
                startup_ms,
            } => {
                let window = slice_window_ms(lease_ms);
                (
                    window - startup_ms[slice % startup_ms.len()],
                    case_timeout_ms(window),
                )
            }
        };
        // Keyset resume: the next case is the one after the cursor.
        let mut next = match &p.cursor {
            Some(k) => cases
                .iter()
                .enumerate()
                .position(|(i, _)| &key(i) == k)
                .map(|i| i + 1)
                .unwrap_or(cases.len()),
            None => 0,
        };
        let room = usize::try_from(caps.max_cases.saturating_sub(p.cases_scored)).unwrap_or(0);
        let last = next.saturating_add(room).min(cases.len());
        let mut scored_here = 0u32;
        let stopped = loop {
            match slice_step(&p, caps, next < last, left, timeout) {
                SliceStep::Finish(f) => break Some(f),
                SliceStep::Yield => break None,
                SliceStep::Score { timeout_ms } => {
                    // Every case of the run gets the same timeout, whole,
                    // and its guard ends inside the window.
                    prop_assert_eq!(Some(timeout_ms), timeout);
                    prop_assert!(
                        timeout_ms
                            >= EVAL_MIN_CASE_WINDOW_MS - EVAL_LEASE_MARGIN_MS - EVAL_SLICE_SLACK_MS
                    );
                    prop_assert!(timeout_ms <= EVAL_CASE_TIMEOUT_MS);
                    prop_assert!(case_fits(left, timeout_ms));
                    // Once a cap is reached, no further case is scored.
                    prop_assert!(p.tokens < caps.max_tokens);
                    prop_assert!(p.cost_micros < caps.max_cost_micros);
                    prop_assert!(p.cases_scored < caps.max_cases);
                    prop_assert!(p.consecutive_failures < EVAL_MAX_CONSECUTIVE_FAILURES);
                    let before = p.clone();
                    let case = &cases[next];
                    apply_case(&mut p, &case.outcome(&key(next), timeout_ms));
                    left -= case.spent_ms(timeout_ms);
                    // The slice never overruns its window.
                    prop_assert!(left >= 0);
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
            any_idle = true;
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
                any_idle,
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

fn case() -> impl Strategy<Value = Case> {
    (
        scripted(),
        prop_oneof![4 => 0i64..20_000, 1 => 0i64..90_000],
        -5i64..3_000,
    )
        .prop_map(|(answer, latency_ms, timeout_charge)| Case {
            answer,
            latency_ms,
            timeout_charge,
        })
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

/// A granted lease: sometimes too short for any case, mostly long enough,
/// up to well past the case timeout.
fn lease() -> impl Strategy<Value = i64> {
    prop_oneof![1 => 0i64..15_000, 4 => 15_000i64..200_000]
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
    /// behaviour (answers with spend, errors with a charge, and latencies
    /// that may exceed the case timeout, which then times out with a
    /// charge), any granted lease (including one with no time for a case),
    /// any work a slice does before its first case up to the slack, and an
    /// optional cancel between slices: every case gets the same timeout
    /// from the lease and never starts unless that whole timeout fits, so
    /// processing in slices gives the same state, counters and verdicts as
    /// one pass with that timeout (unless the run was cancelled); a lease
    /// with time for a case never has an idle slice, and one without ends
    /// FAILED `eval_no_progress` after exactly three idle slices having
    /// scored nothing; `cases_scored <= max_cases`; no case is scored once a
    /// cap is reached; counters never decrease; three consecutive provider
    /// failures always end the run FAILED; no case is scored after a cancel.
    /// Validates: Requirements 5.2
    #[test]
    fn sliced_eval_matches_one_pass_and_stays_bounded(
        caps in caps(),
        cases in proptest::collection::vec(case(), 1..30),
        lease_ms in lease(),
        startup_ms in proptest::collection::vec(0i64..=EVAL_SLICE_SLACK_MS, 1..6),
        cancel in proptest::option::weighted(0.2, 0usize..6),
    ) {
        let sliced = simulate(
            &caps,
            &cases,
            Drive::Sliced { lease_ms, startup_ms: &startup_ms },
            cancel,
            "m",
        )?;
        prop_assert!(sliced.progress.cases_scored <= caps.max_cases);
        prop_assert!(sliced.progress.tokens >= 0 && sliced.progress.cost_micros >= 0);
        let no_progress = matches!(
            &sliced.end,
            End::Finished(EvalFinish::Failed(r)) if r == "eval_no_progress"
        );

        let Some(timeout_ms) = case_timeout_ms(slice_window_ms(lease_ms)) else {
            // No time for any case: nothing is ever scored or charged, and
            // the third idle slice ends the run.
            prop_assert_eq!(sliced.progress.cases_scored, 0);
            prop_assert_eq!(sliced.progress.tokens, 0);
            if sliced.end != End::Cancelled {
                prop_assert!(no_progress);
                prop_assert_eq!(sliced.trailing_idle, EVAL_MAX_IDLE_SLICES);
            }
            return Ok(());
        };

        // A lease with time for a case never idles, wherever the slice
        // boundaries fall.
        prop_assert!(!sliced.any_idle);
        prop_assert!(!no_progress);

        let whole = simulate(&caps, &cases, Drive::OnePass { timeout_ms }, None, "m")?;
        for sim in [&whole, &sliced] {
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

        match &sliced.end {
            End::Cancelled => {
                // No case is scored after a cancel: the run stops where the
                // last slice left it, a prefix of the single pass.
                prop_assert!(sliced.progress.cases_scored <= whole.progress.cases_scored);
                prop_assert!(sliced.progress.tokens <= whole.progress.tokens);
                let n = sliced.progress.verdicts.len();
                prop_assert_eq!(&sliced.progress.verdicts[..], &whole.progress.verdicts[..n]);
            }
            _ => prop_assert_eq!(result(&sliced), result(&whole)),
        }
    }
}
