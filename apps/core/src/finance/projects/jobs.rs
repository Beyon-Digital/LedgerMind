//! The durable job handler for recurring generation.
//! `JobHandler::handle(tx, job)` runs inside the tenant transaction
//! with no execution context, so the handler captures a resolved
//! `ResolvedExecutionContext` at registration and fabricates a
//! deterministic `Invocation` per job — the same tx-level
//! `generate_occurrence` the `projects.recurring.generate` command
//! uses, with the job's dedupe_key + the occurrence's deterministic
//! draft identity making retries safe.

use std::pin::Pin;

use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget};
use crate::finance::commands::uow::Invocation;
use crate::finance::jobs::types::{Failure, FailureClass, JobRow};
use crate::finance::jobs::worker::JobHandler;

use super::digest;
use super::recurring;

/// The `projects.recurring.generate` handler — bound to the resolved
/// execution context the registering service was invoked under.
pub struct RecurringGenerateHandler {
    ctx: ResolvedExecutionContext,
}

impl RecurringGenerateHandler {
    /// Register under `recurring::GENERATE_HANDLER` /
    /// `GENERATE_HANDLER_VERSION` in the controller's job registry.
    pub fn new(ctx: ResolvedExecutionContext) -> Self {
        Self { ctx }
    }
}

impl JobHandler for RecurringGenerateHandler {
    fn handle<'c>(
        &'c self,
        tx: &'c DatabaseTransaction,
        job: &'c JobRow,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<serde_json::Value, Failure>> + Send + 'c>>
    {
        Box::pin(async move {
            let occurrence_id = job
                .input
                .get("occurrence_id")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse::<Uuid>().ok())
                .ok_or_else(|| Failure {
                    class: FailureClass::Permanent,
                    code: "OCCURRENCE_ID_MISSING".to_string(),
                    reason: "job input lacks a parseable occurrence_id".to_string(),
                })?;
            let command_id = job
                .command_id
                .unwrap_or_else(|| digest::command_slot(&job.job_id, "generate"));
            let template_id = job
                .input
                .get("template_id")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse::<Uuid>().ok());
            let occurrence_key = job
                .input
                .get("occurrence_key")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            let idempotency_key = match template_id {
                Some(t) => digest::generation_job_key(&t, &occurrence_key),
                None => format!("projects-recur-gen:{occurrence_id}"),
            };
            let envelope = CommandEnvelope {
                command_type: "projects.recurring.generate".to_string(),
                contract_version: 1,
                idempotency_key,
                entity_id: job.entity_id,
                book_id: job.book_id,
                target: Some(CommandTarget {
                    resource_kind: "PROJ_RECUR_OCCURRENCE".to_string(),
                    resource_id: occurrence_id.to_string(),
                    expected_version: None,
                }),
                payload: serde_json::json!({
                    "occurrence_id": occurrence_id.to_string(),
                    "job_id": job.job_id.to_string(),
                }),
                source_refs: vec![],
                correlation_id: job.correlation_id.clone(),
                causation_id: job.causation_id.clone(),
                approval_id: None,
                policy_revision: None,
                claim_id: None,
                posting: None,
            };
            let inv = Invocation {
                context: self.ctx.clone(),
                envelope,
                command_id,
                payload_digest: String::new(),
                claim: None,
            };
            let outcome = recurring::generate_occurrence(tx, &self.ctx, &inv, &occurrence_id)
                .await
                .map_err(|e| Failure {
                    class: match e.code() {
                        crate::finance::context::error::RETRYABLE_CONFLICT
                        | crate::finance::context::error::DEPENDENCY_UNAVAILABLE => {
                            FailureClass::Retryable
                        }
                        _ => FailureClass::Permanent,
                    },
                    code: e.code().to_string(),
                    reason: e.reason().to_string(),
                })?;
            Ok(serde_json::json!({
                "occurrence_id": occurrence_id.to_string(),
                "state": outcome.occurrence.state.as_str(),
                "converged": outcome.converged,
            }))
        })
    }
}
