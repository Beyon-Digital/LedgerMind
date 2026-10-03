//! The durable job handlers — `JobHandler::handle(tx, job)` runs inside
//! the worker's tenant transaction with no execution context, so each
//! handler captures the resolved `ResolvedExecutionContext` at
//! registration and fabricates a deterministic `Invocation` per job.
//! The domain execute functions are the same ones the commands use —
//! the occurrence/billing row's status makes a re-claimed job converge
//! instead of double-posting.

use std::pin::Pin;

use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::envelope::{CommandEnvelope, CommandTarget, PostingScope};
use crate::finance::commands::uow::Invocation;
use crate::finance::context::{error as vocab, AccountingDate};
use crate::finance::jobs::types::{Failure, FailureClass, JobRow};
use crate::finance::jobs::worker::JobHandler;

use super::billing;
use super::digest;
use super::recognition;
use super::types::*;

fn failure(e: &super::error::RevenueError) -> Failure {
    Failure {
        class: match e.code() {
            vocab::RETRYABLE_CONFLICT | vocab::DEPENDENCY_UNAVAILABLE => FailureClass::Retryable,
            _ => FailureClass::Permanent,
        },
        code: e.code().to_string(),
        reason: e.reason().to_string(),
    }
}

fn job_uuid(job: &JobRow, key: &str) -> Result<Uuid, Failure> {
    job.input
        .get(key)
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<Uuid>().ok())
        .ok_or_else(|| Failure {
            class: FailureClass::Permanent,
            code: format!("{key}_missing"),
            reason: format!("job input lacks a parseable {key}"),
        })
}

fn job_date(job: &JobRow, key: &str) -> Result<AccountingDate, Failure> {
    job.input
        .get(key)
        .and_then(|v| v.as_str())
        .and_then(|s| AccountingDate::parse(s).ok())
        .ok_or_else(|| Failure {
            class: FailureClass::Permanent,
            code: format!("{key}_missing"),
            reason: format!("job input lacks a parseable {key}"),
        })
}

/// `revenue.billing.execute` — post a scheduled billing event under its
/// scheduled date, bound to the resolving service's context.
pub struct BillingExecuteHandler {
    ctx: ResolvedExecutionContext,
}

impl BillingExecuteHandler {
    /// Register under [`BILLING_EXECUTE_HANDLER`] / [`HANDLER_V1`] in the
    /// controller's job registry.
    pub fn new(ctx: ResolvedExecutionContext) -> Self {
        Self { ctx }
    }
}

impl JobHandler for BillingExecuteHandler {
    fn handle<'c>(
        &'c self,
        tx: &'c DatabaseTransaction,
        job: &'c JobRow,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<serde_json::Value, Failure>> + Send + 'c>>
    {
        Box::pin(async move {
            let contract_id = job_uuid(job, "contract_id")?;
            let billing_event_id = job_uuid(job, "billing_event_id")?;
            let accounting_date = job_date(job, "accounting_date")?;
            let book_id = job.book_id.ok_or_else(|| Failure {
                class: FailureClass::Permanent,
                code: "book_id_missing".to_string(),
                reason: "job row lacks book_id".to_string(),
            })?;
            let command_id = job
                .command_id
                .unwrap_or_else(|| digest::command_slot(&job.job_id, "billing-execute"));
            let envelope = CommandEnvelope {
                command_type: BILLING_EXECUTE_HANDLER.to_string(),
                contract_version: CONTRACT_V1,
                idempotency_key: format!("rev-billing-exec:{billing_event_id}"),
                entity_id: job.entity_id,
                book_id: Some(book_id),
                target: Some(CommandTarget {
                    resource_kind: "REV_BILLING_EVENT".to_string(),
                    resource_id: billing_event_id.to_string(),
                    expected_version: None,
                }),
                payload: serde_json::json!({
                    "billing_event_id": billing_event_id.to_string(),
                    "job_id": job.job_id.to_string(),
                }),
                source_refs: vec![],
                correlation_id: job.correlation_id.clone(),
                causation_id: job.causation_id.clone(),
                approval_id: None,
                policy_revision: None,
                claim_id: None,
                posting: Some(PostingScope {
                    accounting_date,
                    book_ids: vec![book_id],
                }),
            };
            let inv = Invocation {
                context: self.ctx.clone(),
                envelope,
                command_id,
                payload_digest: String::new(),
                claim: None,
            };
            let spec = ExecuteBillingSpec {
                contract_id,
                billing_event_id,
                book_id,
                accounting_date,
                document_ref: None,
            };
            let outcome = billing::execute_event(tx, &self.ctx, &inv, &spec)
                .await
                .map_err(|e| failure(&e))?;
            Ok(serde_json::json!({
                "billing_event_id": outcome.billing_event_id.to_string(),
                "journal_id": outcome.journal_id.to_string(),
                "deduplicated": outcome.deduplicated,
            }))
        })
    }
}

/// `revenue.recognition.execute` — post a scheduled occurrence under its
/// scheduled recognition date, bound to the resolving service's context.
pub struct RecognitionExecuteHandler {
    ctx: ResolvedExecutionContext,
}

impl RecognitionExecuteHandler {
    /// Register under [`RECOGNITION_EXECUTE_HANDLER`] / [`HANDLER_V1`] in
    /// the controller's job registry.
    pub fn new(ctx: ResolvedExecutionContext) -> Self {
        Self { ctx }
    }
}

impl JobHandler for RecognitionExecuteHandler {
    fn handle<'c>(
        &'c self,
        tx: &'c DatabaseTransaction,
        job: &'c JobRow,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<serde_json::Value, Failure>> + Send + 'c>>
    {
        Box::pin(async move {
            let contract_id = job_uuid(job, "contract_id")?;
            let occurrence_id = job_uuid(job, "occurrence_id")?;
            let accounting_date = job_date(job, "accounting_date")?;
            let book_id = job.book_id.ok_or_else(|| Failure {
                class: FailureClass::Permanent,
                code: "book_id_missing".to_string(),
                reason: "job row lacks book_id".to_string(),
            })?;
            let command_id = job
                .command_id
                .unwrap_or_else(|| digest::command_slot(&job.job_id, "recognition-execute"));
            let envelope = CommandEnvelope {
                command_type: RECOGNITION_EXECUTE_HANDLER.to_string(),
                contract_version: CONTRACT_V1,
                idempotency_key: format!("rev-recognition-exec:{occurrence_id}"),
                entity_id: job.entity_id,
                book_id: Some(book_id),
                target: Some(CommandTarget {
                    resource_kind: "REV_RECOGNITION_OCCURRENCE".to_string(),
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
                posting: Some(PostingScope {
                    accounting_date,
                    book_ids: vec![book_id],
                }),
            };
            let inv = Invocation {
                context: self.ctx.clone(),
                envelope,
                command_id,
                payload_digest: String::new(),
                claim: None,
            };
            let spec = ExecuteRecognitionSpec {
                contract_id,
                occurrence_id,
                book_id,
                accounting_date,
            };
            let outcome = recognition::execute_occurrence(tx, &self.ctx, &inv, &spec)
                .await
                .map_err(|e| failure(&e))?;
            Ok(serde_json::json!({
                "occurrence_id": outcome.occurrence_id.to_string(),
                "journal_id": outcome.journal_id.to_string(),
                "deduplicated": outcome.deduplicated,
            }))
        })
    }
}
