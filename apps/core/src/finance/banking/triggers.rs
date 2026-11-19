//! The bank-import trigger's hook (Phase 2c-6, requirement 4.2).
//!
//! When `banking.import.commit` lands at least one new bank line, the
//! workspace's active bank-import trigger (if any) queues one `agent.run` job
//! in the same transaction as the commit, so an event is never queued without
//! its lines and never lost after them. The run it starts reads the lines still
//! waiting for a match and the open receivable and payable items and says which
//! item each line most likely settles. It proposes and writes nothing: it has
//! no profile, so it is offered no write tool of any kind.
//!
//! This module holds the whole contract of the hook:
//!
//!   * where it fires: inside the commit's unit of work, once per
//!     fresh execution. A replay of the recorded receipt never re-runs the
//!     closure, and a re-commit under another key finds every row already
//!     committed (zero new lines), so neither queues a run;
//!   * what it pins: the import id only, built in exactly one place
//!     ([`BankImportSubject`]) and read back from the run's stored subject;
//!   * the one dedupe key per import, so an import can never start two runs
//!     whatever happens to it afterwards.

use sea_orm::DatabaseTransaction;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::copilot::enterprise::{admit_event, Admit, EnterpriseError, Trigger};

/// What a bank-import trigger run is about: the committed import.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BankImportSubject {
    pub import_id: Uuid,
}

impl BankImportSubject {
    /// One queued run per import, however often it is committed again.
    pub fn dedupe_key(&self) -> String {
        format!("agent.run:bank_import:{}", self.import_id)
    }

    /// The job input (`admit_event` adds the automation id and the kind). It is
    /// a pure function of the import id, so every offer of the same import
    /// carries the identical input.
    pub fn to_input(self) -> Value {
        json!({ "import_id": self.import_id.to_string() })
    }

    /// Read a stored subject back. The only key must be a well-formed import id.
    pub fn parse(subject: &Value) -> Option<Self> {
        let obj = subject.as_object()?;
        if obj.len() != 1 {
            return None;
        }
        let import_id = obj
            .get("import_id")
            .and_then(Value::as_str)
            .and_then(|s| Uuid::parse_str(s).ok())?;
        Some(Self { import_id })
    }
}

/// The event a commit offers its trigger, or `None` when it is not one: a
/// commit that landed no new bank line (a re-commit, or an import whose lines
/// were all already known) has nothing to review.
pub fn plan(import_id: Uuid, committed: i64) -> Option<BankImportSubject> {
    (committed > 0).then_some(BankImportSubject { import_id })
}

/// Offer a freshly committed import to the bank-import trigger, inside the
/// commit's transaction. `None`: the commit is not an event. Otherwise the
/// outcome of the offer, which is [`Admit::Duplicate`] for an import that
/// already started a run.
pub async fn on_import_committed(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    import_id: Uuid,
    committed: i64,
) -> Result<Option<Admit>, EnterpriseError> {
    let Some(subject) = plan(import_id, committed) else {
        return Ok(None);
    };
    admit_event(
        tx,
        &ctx.tenant_id(),
        &ctx.entity_id(),
        Trigger::BankImportCommitted,
        None,
        &subject.dedupe_key(),
        subject.to_input(),
    )
    .await
    .map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finance::copilot::enterprise::{Budget, Verdict};
    use chrono::NaiveDate;
    use proptest::prelude::*;
    use std::collections::HashMap;

    #[test]
    fn a_commit_is_an_event_only_when_it_landed_a_new_line() {
        let import = Uuid::new_v4();
        assert_eq!(plan(import, 0), None);
        assert_eq!(plan(import, -1), None);
        assert_eq!(
            plan(import, 1),
            Some(BankImportSubject { import_id: import })
        );
        assert_eq!(
            plan(import, i64::MAX),
            Some(BankImportSubject { import_id: import })
        );
    }

    #[test]
    fn a_subject_round_trips_and_nothing_else_parses() {
        let subject = BankImportSubject {
            import_id: Uuid::new_v4(),
        };
        assert_eq!(BankImportSubject::parse(&subject.to_input()), Some(subject));
        assert_eq!(BankImportSubject::parse(&json!({})), None);
        assert_eq!(BankImportSubject::parse(&Value::Null), None);
        assert_eq!(BankImportSubject::parse(&json!({"import_id": 7})), None);
        assert_eq!(
            BankImportSubject::parse(&json!({"import_id": "not-a-uuid"})),
            None
        );
        let mut extra = subject.to_input();
        extra["note"] = json!("injected");
        assert_eq!(BankImportSubject::parse(&extra), None);
    }

    #[test]
    fn the_dedupe_key_names_the_import_only() {
        let a = BankImportSubject {
            import_id: Uuid::new_v4(),
        };
        let b = BankImportSubject {
            import_id: Uuid::new_v4(),
        };
        assert_eq!(a.dedupe_key(), a.dedupe_key());
        assert_ne!(a.dedupe_key(), b.dedupe_key());
        assert_eq!(
            a.dedupe_key(),
            format!("agent.run:bank_import:{}", a.import_id)
        );
    }

    /// One commit of one import, as the hook sees it.
    #[derive(Debug, Clone)]
    struct Commit {
        /// Which of the generated imports this commit belongs to.
        import: usize,
        committed: i64,
        /// Whether the trigger is ACTIVE when this commit runs.
        active: bool,
        /// A replay of a recorded receipt never reaches the hook at all.
        replay: bool,
        /// The UTC day (0 or 1) the commit runs on.
        day: u32,
    }

    fn arb_commit() -> impl Strategy<Value = Commit> {
        (0usize..3, 0i64..4, any::<bool>(), any::<bool>(), 0u32..2).prop_map(
            |(import, committed, active, replay, day)| Commit {
                import,
                committed,
                active,
                replay,
                day,
            },
        )
    }

    // Property 4.2a: over any sequence of commits of a few imports (any count of
    // new lines, any trigger state, first execution or receipt replay, any
    // daily cap and lifetime budget), a job is queued only when the commit
    // landed at least one new line, the trigger is ACTIVE, this is a fresh
    // execution of an import that has no job yet, the lifetime budget is not
    // spent and the day's cap is not reached. An import never has two jobs, a
    // refused or replayed commit spends no budget, the spent budget always
    // equals the number of jobs queued, and every job of one import carries the
    // identical input. The queue is modelled by its dedupe key, which is what
    // makes `admit_event` answer Duplicate.
    // Validates: Requirements 4.2
    proptest! {
        #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

        #[test]
        fn a_job_is_queued_only_for_the_first_fresh_commit_of_an_import_within_budget(
            commits in prop::collection::vec(arb_commit(), 0..16),
            daily_cap in 1i32..4,
            max_runs in 1i32..6,
        ) {
            let imports = [Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4()];
            let day = |d: u32| {
                NaiveDate::from_ymd_opt(2026, 11, 19 + d).expect("a valid day")
            };
            let mut queue: HashMap<String, Value> = HashMap::new();
            let mut budget = Budget {
                max_runs,
                runs_count: 0,
                runs_day: None,
                runs_today: 0,
                daily_cap,
            };
            for c in &commits {
                if c.replay {
                    // The recorded receipt answers; the closure never runs.
                    continue;
                }
                let before = budget;
                let queued_before = queue.len();
                let today = day(c.day);
                let admitted = match plan(imports[c.import], c.committed) {
                    // A commit with no new line is not an event.
                    None => None,
                    // A paused trigger, or an exhausted one (the row stops
                    // being ACTIVE with its last run), is not offered it.
                    Some(_) if !c.active || budget.spent() => None,
                    Some(subject) => {
                        let duplicate = queue.contains_key(&subject.dedupe_key());
                        match budget.judge(today, duplicate) {
                            Verdict::Admit => Some(subject),
                            Verdict::Duplicate | Verdict::OverDailyCap | Verdict::Exhausted => None,
                        }
                    }
                };
                match admitted {
                    Some(subject) => {
                        prop_assert!(c.committed > 0 && c.active);
                        prop_assert!(before.runs_count < max_runs);
                        prop_assert!(before.runs_on(today) < daily_cap);
                        prop_assert!(!queue.contains_key(&subject.dedupe_key()));
                        queue.insert(subject.dedupe_key(), subject.to_input());
                        budget = budget.admitted(today);
                    }
                    None => {
                        prop_assert_eq!(budget, before);
                        prop_assert_eq!(queue.len(), queued_before);
                    }
                }
            }
            prop_assert!(queue.len() <= imports.len());
            prop_assert_eq!(i32::try_from(queue.len()).expect("small"), budget.runs_count);
            prop_assert!(budget.runs_count <= max_runs);
            for (key, input) in &queue {
                let pinned = BankImportSubject::parse(input).expect("a stored input parses");
                prop_assert_eq!(&pinned.dedupe_key(), key);
                prop_assert_eq!(pinned.to_input(), input.clone());
            }
        }
    }
}
