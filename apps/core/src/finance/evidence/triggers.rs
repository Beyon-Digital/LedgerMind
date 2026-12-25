//! The document trigger's hook (Phase 2c-5, requirement 4.1).
//!
//! When the document parser records a usable extraction, the workspace's
//! active document trigger (if any) queues one `agent.run` job in the same
//! transaction, so an event is never queued without its extraction and never
//! lost after it. This module holds the whole contract of that hook:
//!
//!   * where it fires: only from the parser job ([`super::document`]), right
//!     after `extraction::record`. The member-callable `extraction.record`
//!     command never calls it, so a member cannot start a run by recording an
//!     extraction of their own;
//!   * what it pins: the parser's own run (status, parser name and a worker
//!     principal as its author), in the job's input, which the run's subject
//!     is built from. The renderer ([`crate::copilot::conversations::trigger_context`])
//!     re-checks all of it before the model sees a word;
//!   * the one dedupe key per evidence version, so a retry of the extraction
//!     (with different content or not) can never queue a second run.
//!
//! There is deliberately no hook on `evidence.register` and no assist flag: the
//! uploader's own extraction request is the only one.

use sea_orm::DatabaseTransaction;
use serde_json::{json, Value};
use uuid::Uuid;

use super::document::PARSER_NAME;
use super::types::{ExtractionOutcome, ExtractionRun, ExtractionStatus};
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::copilot::enterprise::{admit_event, Admit, EnterpriseError, Trigger};

/// The principal kind of the worker that runs the parser. A run authored by a
/// person is never the parser's.
pub const WORKER_KIND: &str = "SERVICE_PRINCIPAL";

/// Whether `status` is one a document trigger starts from. A failed extraction
/// has no text worth a run.
pub fn is_usable(status: ExtractionStatus) -> bool {
    matches!(
        status,
        ExtractionStatus::Completed | ExtractionStatus::Partial
    )
}

/// Whether `run` came from the document parser job: the parser's own name and a
/// worker principal as its author. Run ids are content-addressed, so a spoofed
/// run with other content has another id; this also refuses one whose content
/// matched but whose author was a member.
pub fn is_parser_run(run: &ExtractionRun) -> bool {
    run.parser_name == PARSER_NAME && run.created_by_kind == WORKER_KIND
}

/// What a document trigger run pins: the evidence, the exact version and the
/// parser run it will read. Built in exactly one place and read back by the
/// renderer from the run's stored subject.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocumentSubject {
    pub evidence_id: Uuid,
    pub evidence_version_id: Uuid,
    pub extraction_run_id: Uuid,
}

impl DocumentSubject {
    pub fn of(run: &ExtractionRun) -> Self {
        Self {
            evidence_id: run.evidence_id,
            evidence_version_id: run.evidence_version_id,
            extraction_run_id: run.run_id,
        }
    }

    /// One queued run per evidence version, whatever happens to its extraction
    /// afterwards.
    pub fn dedupe_key(&self) -> String {
        format!("agent.run:document:{}", self.evidence_version_id)
    }

    /// The job input (`admit_event` adds the automation id and the kind).
    pub fn to_input(self) -> Value {
        json!({
            "evidence_id": self.evidence_id.to_string(),
            "evidence_version_id": self.evidence_version_id.to_string(),
            "extraction_run_id": self.extraction_run_id.to_string(),
        })
    }

    /// Read a stored subject back. The keys must be exactly these three ids.
    pub fn parse(subject: &Value) -> Option<Self> {
        let obj = subject.as_object()?;
        if obj.len() != 3 {
            return None;
        }
        let id = |key: &str| {
            obj.get(key)
                .and_then(Value::as_str)
                .and_then(|s| Uuid::parse_str(s).ok())
        };
        Some(Self {
            evidence_id: id("evidence_id")?,
            evidence_version_id: id("evidence_version_id")?,
            extraction_run_id: id("extraction_run_id")?,
        })
    }
}

/// The event a recorded extraction offers its trigger, or `None` when it is not
/// one: a failed extraction, or a run the parser job did not author.
pub fn plan(run: &ExtractionRun) -> Option<DocumentSubject> {
    (is_usable(run.status) && is_parser_run(run)).then(|| DocumentSubject::of(run))
}

/// Offer a freshly recorded parser extraction to the document trigger, inside
/// the extraction job's transaction. `None`: the run is not an event (failed, or
/// not the parser's). Otherwise the outcome of the offer, which is
/// [`Admit::Duplicate`] for a second run on the same evidence version.
pub async fn on_parser_extraction_recorded(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    document_type: &str,
    outcome: &ExtractionOutcome,
) -> Result<Option<Admit>, EnterpriseError> {
    let Some(subject) = plan(&outcome.run) else {
        return Ok(None);
    };
    admit_event(
        tx,
        &ctx.tenant_id(),
        &ctx.entity_id(),
        Trigger::DocumentRegistered,
        Some(document_type),
        &subject.dedupe_key(),
        subject.to_input(),
    )
    .await
    .map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finance::authorization::Principal;
    use crate::finance::copilot::enterprise::TriggerAction;
    use chrono::Utc;
    use proptest::prelude::*;
    use std::collections::HashMap;

    pub(crate) fn run(
        status: ExtractionStatus,
        parser: &str,
        author_kind: &str,
        version: Uuid,
    ) -> ExtractionRun {
        ExtractionRun {
            run_id: Uuid::new_v4(),
            evidence_id: Uuid::new_v4(),
            evidence_version_id: version,
            entity_id: Uuid::new_v4(),
            parser_name: parser.to_string(),
            parser_version: "v1".to_string(),
            model_name: None,
            model_version: None,
            status,
            extracted_fields: json!({"text": "Acme Supplies invoice 1"}),
            field_confidences: json!({}),
            source_refs: json!([]),
            warnings: json!([]),
            corrected_fields: None,
            review_decision: None,
            reviewed_by_kind: None,
            reviewed_by_id: None,
            reviewed_at: None,
            created_by_kind: author_kind.to_string(),
            created_by_id: Uuid::new_v4(),
            created_at: Utc::now(),
        }
    }

    #[test]
    fn the_worker_kind_is_the_service_principal_storage_form() {
        assert_eq!(
            WORKER_KIND,
            Principal::ServicePrincipal(Uuid::nil()).kind_str()
        );
    }

    #[test]
    fn only_the_parsers_own_usable_run_is_an_event() {
        let v = Uuid::new_v4();
        assert!(plan(&run(
            ExtractionStatus::Completed,
            PARSER_NAME,
            WORKER_KIND,
            v
        ))
        .is_some());
        assert!(plan(&run(ExtractionStatus::Partial, PARSER_NAME, WORKER_KIND, v)).is_some());
        assert!(plan(&run(ExtractionStatus::Failed, PARSER_NAME, WORKER_KIND, v)).is_none());
        assert!(plan(&run(ExtractionStatus::Completed, "someone", WORKER_KIND, v)).is_none());
        assert!(plan(&run(ExtractionStatus::Completed, PARSER_NAME, "USER", v)).is_none());
    }

    #[test]
    fn a_subject_round_trips_and_nothing_else_parses() {
        let subject = DocumentSubject {
            evidence_id: Uuid::new_v4(),
            evidence_version_id: Uuid::new_v4(),
            extraction_run_id: Uuid::new_v4(),
        };
        assert_eq!(DocumentSubject::parse(&subject.to_input()), Some(subject));
        assert_eq!(DocumentSubject::parse(&json!({"subject": "x"})), None);
        assert_eq!(DocumentSubject::parse(&Value::Null), None);
        let mut extra = subject.to_input();
        extra["note"] = json!("injected");
        assert_eq!(DocumentSubject::parse(&extra), None);
        let mut bad = subject.to_input();
        bad["evidence_id"] = json!("not-a-uuid");
        assert_eq!(DocumentSubject::parse(&bad), None);
    }

    #[test]
    fn the_dedupe_key_names_the_version_only() {
        let subject = DocumentSubject {
            evidence_id: Uuid::new_v4(),
            evidence_version_id: Uuid::new_v4(),
            extraction_run_id: Uuid::new_v4(),
        };
        let other_run = DocumentSubject {
            extraction_run_id: Uuid::new_v4(),
            ..subject
        };
        assert_eq!(subject.dedupe_key(), other_run.dedupe_key());
        assert!(subject
            .dedupe_key()
            .ends_with(&subject.evidence_version_id.to_string()));
    }

    #[derive(Debug, Clone)]
    struct Recorded {
        status: ExtractionStatus,
        parser_ok: bool,
        author_is_worker: bool,
        document_type: &'static str,
        /// Whether the trigger is ACTIVE when this extraction is recorded.
        active: bool,
    }

    fn arb_recorded() -> impl Strategy<Value = Recorded> {
        (
            prop_oneof![
                Just(ExtractionStatus::Completed),
                Just(ExtractionStatus::Partial),
                Just(ExtractionStatus::Failed),
            ],
            any::<bool>(),
            any::<bool>(),
            prop_oneof![
                Just("SUPPLIER_BILL"),
                Just("RECEIPT"),
                Just("BANK_STATEMENT")
            ],
            any::<bool>(),
        )
            .prop_map(
                |(status, parser_ok, author_is_worker, document_type, active)| Recorded {
                    status,
                    parser_ok,
                    author_is_worker,
                    document_type,
                    active,
                },
            )
    }

    // Property 4.1d: over any sequence of extractions recorded for ONE evidence
    // version (any status, author, content, document type and trigger state),
    // at most one `agent.run` job is queued for that version, and its input
    // pins the FIRST usable parser run recorded while the trigger was active
    // for a subscribed document type. A failed extraction, a run the parser
    // job did not author, a document type the trigger is not limited to and an
    // inactive trigger each queue nothing. The queue is modelled by its dedupe
    // key, which is what makes `admit_event` answer Duplicate.
    // Validates: Requirements 4.1
    proptest! {
        #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

        #[test]
        fn one_run_per_evidence_version_pinning_the_first_usable_parser_run(
            events in prop::collection::vec(arb_recorded(), 0..12),
            filter in prop_oneof![
                Just(None),
                Just(Some(vec!["SUPPLIER_BILL".to_string()])),
                Just(Some(vec!["RECEIPT".to_string()])),
                Just(Some(vec!["SUPPLIER_BILL".to_string(), "RECEIPT".to_string()])),
            ],
        ) {
            let action = TriggerAction {
                trigger: Trigger::DocumentRegistered,
                daily_cap: 200,
                document_types: filter,
                reminder_days: Vec::new(),
            };
            let version = Uuid::new_v4();
            let mut queue: HashMap<String, Value> = HashMap::new();
            let mut expected_first: Option<Uuid> = None;
            for ev in &events {
                let parser = if ev.parser_ok { PARSER_NAME } else { "other-parser" };
                let author = if ev.author_is_worker { WORKER_KIND } else { "USER" };
                let r = run(ev.status, parser, author, version);
                let Some(subject) = plan(&r) else { continue };
                if !ev.active || !action.accepts_document_type(Some(ev.document_type)) {
                    continue;
                }
                let key = subject.dedupe_key();
                if let std::collections::hash_map::Entry::Vacant(slot) = queue.entry(key) {
                    slot.insert(subject.to_input());
                    expected_first = Some(r.run_id);
                }
            }
            prop_assert!(queue.len() <= 1);
            match (queue.values().next(), expected_first) {
                (None, None) => {}
                (Some(input), Some(first)) => {
                    let pinned = DocumentSubject::parse(input).expect("a stored input parses");
                    prop_assert_eq!(pinned.extraction_run_id, first);
                    prop_assert_eq!(pinned.evidence_version_id, version);
                }
                other => prop_assert!(false, "queue and expectation disagree: {:?}", other),
            }
        }
    }
}
