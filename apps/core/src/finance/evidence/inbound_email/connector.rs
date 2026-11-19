//! The email-in pass source: pull the mailbox, route each message, refuse or
//! register, then mark what was handled as read.
//!
//! Per message, per workspace it was addressed to:
//!
//! 1. Under that entity's own freshly resolved worker authority, a short
//!    transaction answers a replay (the transactional inbox already holds
//!    (`email.imap`, Message-ID digest for this entity)) and reads the route
//!    and sender state.
//! 2. [`decide`] accepts or refuses.
//! 3. A refusal writes one audit row and settles the inbox row REJECTED in one
//!    transaction. An acceptance stores each attachment through the media
//!    backend, runs `evidence.register` (origin EMAIL) and `evidence.extract`
//!    (`assist_with_ai=false`) as the worker principal with idempotency keys
//!    derived from the message, then settles the inbox row PROCESSED (with an
//!    audit row for any refused attachment).
//!
//! A message is marked read in the mailbox only when every workspace it
//! reached was settled. Anything transient (database, storage, authority)
//! leaves it unread, and the next pull redoes it: the inbox answers what was
//! settled and the command keys replay what already ran, so nothing registers
//! twice. Mail that names no workspace this worker serves, or cannot be read
//! as a message, is dropped and logged (there is no workspace to audit it in).

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};
use serde_json::{json, Value};
use uuid::Uuid;

use super::decide::{self, Inputs, RejectReason, RouteRow, Verdict};
use super::message::{self, AttachmentLimits, MailFacts};
use super::{InboundAddress, AUDIT_CHANNEL, CONNECTOR_ID, DOCUMENT_TYPE, OP_RECEIVE};
use crate::db::routing::{self, Target};
use crate::db::DbRegistry;
use crate::finance::authorization::{
    open_routing_target, resolve_worker, verify_execution_binding, RequestSelection,
    ResolvedExecutionContext,
};
use crate::finance::commands::audit::{append_audit, NewAudit};
use crate::finance::commands::error::CommandError;
use crate::finance::commands::types::{AuditPhase, OutcomeKind, ReceiptState};
use crate::finance::commands::uow::Execution;
use crate::finance::evidence::service;
use crate::finance::evidence::types::{
    EncryptionStatus, OriginChannel, RecordDocumentInput, RetentionClass,
};
use crate::finance::jobs::host::{LaneReport, PassSource, TenantScope};
use crate::finance::jobs::types::{InboxState, RecordOutcome};
use crate::finance::jobs::{inbox, JobsError, NewInboxMessage};
use crate::media::backend::{sha256_hex, MediaBackend};

// ---------------------------------------------------------------------------
// The mail source seam
// ---------------------------------------------------------------------------

/// The mailbox's own identity for one message (IMAP: `uidvalidity:uid`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailHandle(pub String);

/// One unread message. `truncated` means it is over the size cap and `raw`
/// holds only its header block.
#[derive(Debug, Clone)]
pub struct FetchedMail {
    pub handle: MailHandle,
    pub raw: Vec<u8>,
    pub truncated: bool,
}

/// A mailbox failure, as safe text (never a credential).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailSourceError(pub String);

impl std::fmt::Display for MailSourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

pub type MailFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, MailSourceError>> + Send + 'a>>;

/// Where mail comes from: IMAP in production, a scripted mailbox in tests.
pub trait MailSource: Send + Sync {
    /// Up to `limit` unread messages, oldest first, each whole when it is at
    /// most `max_bytes` and headers-only otherwise. Reading marks nothing.
    fn fetch(&self, limit: usize, max_bytes: usize) -> MailFuture<'_, Vec<FetchedMail>>;
    /// Mark these messages read so they are not fetched again.
    fn settle<'a>(&'a self, handles: &'a [MailHandle]) -> MailFuture<'a, ()>;
}

// ---------------------------------------------------------------------------
// The pass source
// ---------------------------------------------------------------------------

/// How the connector pulls and what it accepts.
#[derive(Debug, Clone)]
pub struct IntakePolicy {
    pub mailbox: InboundAddress,
    /// The receiving provider's authserv-id (`INBOUND_EMAIL_AUTHSERV_ID`).
    pub authserv_id: String,
    /// Least time between two pulls.
    pub interval: Duration,
    /// Most messages one pull reads.
    pub batch: usize,
    /// Messages larger than this are read headers-only and refused.
    pub max_message_bytes: usize,
    pub limits: AttachmentLimits,
}

impl IntakePolicy {
    /// The production bounds: 20 messages a pull, 40 MiB a message, and an
    /// attachment no larger than both the media cap and the parser's cap.
    pub fn new(
        mailbox: InboundAddress,
        authserv_id: String,
        interval: Duration,
        media_max_bytes: u64,
    ) -> Self {
        let parser_cap = crate::ocr::MAX_DOCUMENT_BYTES;
        let max_bytes = usize::try_from(media_max_bytes)
            .unwrap_or(parser_cap)
            .min(parser_cap);
        Self {
            mailbox,
            authserv_id,
            interval,
            batch: 20,
            max_message_bytes: 40 * 1024 * 1024,
            limits: AttachmentLimits { max_bytes },
        }
    }
}

/// What one pull did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PullReport {
    pub fetched: usize,
    /// Messages accepted somewhere (per workspace).
    pub accepted: usize,
    /// Documents registered (attachments of accepted messages).
    pub documents: usize,
    /// Messages refused somewhere (per workspace), each with an audit row.
    pub rejected: usize,
    /// Replays answered by the inbox (per workspace).
    pub duplicates: usize,
    /// Messages with no workspace to deliver to (unreadable or unrouted).
    pub dropped: usize,
    /// Messages left unread for the next pull after a transient failure.
    pub deferred: usize,
    /// Messages marked read.
    pub settled: usize,
}

/// The email-in connector.
pub struct InboundMail {
    source: Arc<dyn MailSource>,
    backend: Arc<MediaBackend>,
    policy: IntakePolicy,
    last_pull: Mutex<Option<Instant>>,
}

enum Outcome {
    Accepted { documents: usize },
    Rejected,
    Duplicate,
}

enum Pre {
    Duplicate,
    Fresh {
        route_active: bool,
        sender_active: bool,
    },
}

fn dep(what: &str, e: impl std::fmt::Display) -> JobsError {
    JobsError::dependency(format!("{what}:{e}"))
}

fn command_failure(what: &str, e: CommandError) -> JobsError {
    JobsError::dependency(format!("{what}:{}:{}", e.code(), e.reason()))
}

impl InboundMail {
    pub fn new(
        source: Arc<dyn MailSource>,
        backend: Arc<MediaBackend>,
        policy: IntakePolicy,
    ) -> Self {
        Self {
            source,
            backend,
            policy,
            last_pull: Mutex::new(None),
        }
    }

    /// One pull now, whatever the interval. `tenants` are the served tenants.
    pub async fn pull_once(
        &self,
        registry: &DbRegistry,
        principal: Uuid,
        tenants: &[TenantScope],
        stop: &AtomicBool,
    ) -> Result<PullReport, JobsError> {
        let mut report = PullReport::default();
        let fetched = self
            .source
            .fetch(self.policy.batch, self.policy.max_message_bytes)
            .await
            .map_err(|e| dep("mail_source_fetch", e))?;
        report.fetched = fetched.len();
        if fetched.is_empty() {
            return Ok(report);
        }

        let mut read: Vec<(MailHandle, Option<MailFacts>)> = Vec::with_capacity(fetched.len());
        let mut tokens: Vec<String> = Vec::new();
        for mail in fetched {
            match message::read(
                &mail.raw,
                mail.truncated,
                &self.policy.mailbox,
                &self.policy.authserv_id,
                self.policy.limits,
            ) {
                Ok(facts) => {
                    tokens.extend(facts.tokens.iter().cloned());
                    read.push((mail.handle, Some(facts)));
                }
                Err(why) => {
                    tracing::warn!(reason = why.code(), "email-in: unreadable message dropped");
                    read.push((mail.handle, None));
                }
            }
        }
        tokens.sort();
        tokens.dedup();
        let routes = load_routes(registry, principal, tenants, &tokens).await?;

        let mut settle: Vec<MailHandle> = Vec::new();
        for (handle, facts) in read {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let Some(facts) = facts else {
                report.dropped += 1;
                settle.push(handle);
                continue;
            };
            let routed: Vec<&RouteRow> = decide::candidates(&facts.tokens, &routes)
                .into_iter()
                .filter(|r| {
                    tenants
                        .iter()
                        .any(|t| t.tenant_id == r.tenant_id && t.entities.contains(&r.entity_id))
                })
                .collect();
            if routed.is_empty() {
                tracing::info!(
                    message = %&facts.message_key[..16],
                    "email-in: no workspace this worker serves was addressed; dropped"
                );
                report.dropped += 1;
                settle.push(handle);
                continue;
            }
            let mut handled = true;
            for route in routed {
                match self.deliver(registry, principal, route, &facts).await {
                    Ok(Outcome::Accepted { documents }) => {
                        report.accepted += 1;
                        report.documents += documents;
                    }
                    Ok(Outcome::Rejected) => report.rejected += 1,
                    Ok(Outcome::Duplicate) => report.duplicates += 1,
                    Err(e) => {
                        tracing::warn!(
                            message = %&facts.message_key[..16],
                            entity = %route.entity_id,
                            error = %format!("{}:{}", e.code(), e.reason()),
                            "email-in: delivery deferred to the next pull"
                        );
                        handled = false;
                    }
                }
            }
            if handled {
                settle.push(handle);
            } else {
                report.deferred += 1;
            }
        }
        if !settle.is_empty() {
            self.source
                .settle(&settle)
                .await
                .map_err(|e| dep("mail_source_settle", e))?;
            report.settled = settle.len();
        }
        Ok(report)
    }

    /// Deliver one message to one routed entity.
    async fn deliver(
        &self,
        registry: &DbRegistry,
        principal: Uuid,
        route: &RouteRow,
        facts: &MailFacts,
    ) -> Result<Outcome, JobsError> {
        let ctx = resolve_worker(
            registry,
            principal,
            route.tenant_id,
            &RequestSelection {
                entity_id: Some(route.entity_id),
                book_id: None,
                correlation_id: Some(format!("email-in:{}", &facts.message_key[..16])),
                causation_id: None,
            },
        )
        .await
        .map_err(|e| JobsError::forbidden(format!("email_in_ctx:{}", e.reason())))?;
        let target = open_routing_target(registry, ctx.route()).await?;

        let pre = {
            let ctx = ctx.clone();
            let key = inbox_event_id(&ctx, facts);
            let token = route.token.clone();
            let from = facts.from.clone();
            routing::with_tenant_connection(registry, target.clone(), move |tx| {
                Box::pin(async move {
                    verify_execution_binding(tx, &ctx).await?;
                    if inbox::get(tx, CONNECTOR_ID, &key).await?.is_some() {
                        return Ok::<_, JobsError>(Pre::Duplicate);
                    }
                    let route_active = tx
                        .query_one(stmt(
                            "SELECT 1 AS present FROM inbound_email_routes \
                             WHERE token = $1 AND entity_id = $2 AND status = 'ACTIVE'",
                            vec![token.into(), ctx.entity_id().into()],
                        ))
                        .await
                        .map_err(JobsError::storage)?
                        .is_some();
                    let sender_active = match from {
                        Some(from) => tx
                            .query_one(stmt(
                                "SELECT 1 AS present FROM inbound_email_senders \
                                 WHERE entity_id = $1 AND address_normalized = $2 \
                                   AND status = 'ACTIVE'",
                                vec![ctx.entity_id().into(), from.into()],
                            ))
                            .await
                            .map_err(JobsError::storage)?
                            .is_some(),
                        None => false,
                    };
                    Ok(Pre::Fresh {
                        route_active,
                        sender_active,
                    })
                })
            })
            .await?
        };
        let (route_active, sender_active) = match pre {
            Pre::Duplicate => return Ok(Outcome::Duplicate),
            Pre::Fresh {
                route_active,
                sender_active,
            } => (route_active, sender_active),
        };
        let verdict = decide::decide(Inputs {
            route_active,
            truncated: facts.truncated,
            from_present: facts.from.is_some(),
            sender_active,
            auth: &facts.auth,
            usable_attachments: facts.attachments.len(),
        });
        match verdict {
            Verdict::Reject(reason) => {
                self.settle_rejected(registry, &ctx, target, facts, principal, reason)
                    .await
            }
            Verdict::Accept => {
                self.register_all(registry, &ctx, target, facts, principal)
                    .await
            }
        }
    }

    async fn settle_rejected(
        &self,
        registry: &DbRegistry,
        ctx: &ResolvedExecutionContext,
        target: Target,
        facts: &MailFacts,
        principal: Uuid,
        reason: RejectReason,
    ) -> Result<Outcome, JobsError> {
        let audit = refusal_audit(
            ctx,
            principal,
            facts,
            reason.code(),
            rejection_text(reason),
            json!({
                "message_key": facts.message_key,
                "from": facts.from,
                "attachments": facts.attachments.len(),
                "refused_attachments": refused_json(facts),
            }),
        );
        let new = inbox_row(ctx, facts);
        let receipt = json!({"accepted": false, "reason": reason.code()});
        let recorded = routing::with_tenant_connection(registry, target, move |tx| {
            Box::pin(async move {
                let outcome =
                    match inbox::record_settled(tx, &new, InboxState::Rejected, receipt).await {
                        Ok(o) => o,
                        Err(e) if e.code() == "IDEMPOTENCY_CONFLICT" => {
                            return Ok::<_, JobsError>(false)
                        }
                        Err(e) => return Err(e),
                    };
                if matches!(outcome, RecordOutcome::Duplicate(_)) {
                    return Ok(false);
                }
                append_audit(tx, &audit)
                    .await
                    .map_err(|e| command_failure("email_in_audit", e))?;
                Ok(true)
            })
        })
        .await?;
        Ok(if recorded {
            Outcome::Rejected
        } else {
            Outcome::Duplicate
        })
    }

    async fn register_all(
        &self,
        registry: &DbRegistry,
        ctx: &ResolvedExecutionContext,
        target: Target,
        facts: &MailFacts,
        principal: Uuid,
    ) -> Result<Outcome, JobsError> {
        let mut documents: Vec<Value> = Vec::with_capacity(facts.attachments.len());
        for attachment in &facts.attachments {
            let (media_id, bucket, object_key) = self
                .store(registry, ctx, &target, facts, attachment)
                .await?;
            let input = RecordDocumentInput {
                document_type: DOCUMENT_TYPE.to_string(),
                origin_channel: OriginChannel::Email,
                received_at: None,
                retention_class: RetentionClass::Accounting,
                book_id: None,
                source_media_object_id: Some(media_id),
                source_bucket: bucket,
                source_object_key: object_key,
                checksum_sha256: attachment.sha256.clone(),
                encryption_status: EncryptionStatus::Unknown,
                detail: json!({
                    "email": {
                        "from": facts.from,
                        "filename": attachment.filename,
                        "message_key": facts.message_key,
                    }
                }),
                size_bytes: Some(attachment.bytes.len() as i64),
                version_media_object_id: Some(media_id),
            };
            let registered = service::record_document(
                registry,
                ctx,
                &command_key("register", ctx, facts, &attachment.sha256),
                input,
            )
            .await
            .map_err(|e| command_failure("email_in_register", e))?;
            let evidence_id = succeeded_uuid(&registered, "evidence_id")?;
            // Never AI-assisted: inbound mail is not sent to a model for
            // suggestions. The parser's run is what the document trigger
            // (when the workspace turned it on) acts on.
            let extraction = service::start_extraction(
                registry,
                ctx,
                &command_key("extract", ctx, facts, &attachment.sha256),
                evidence_id,
                false,
                false,
            )
            .await
            .map_err(|e| command_failure("email_in_extract", e))?;
            let job_id = succeeded_uuid(&extraction, "job_id")?;
            documents.push(json!({
                "evidence_id": evidence_id.to_string(),
                "extraction_job_id": job_id.to_string(),
                "filename": attachment.filename,
                "sha256": attachment.sha256,
            }));
        }

        let refused_audit = (!facts.refused.is_empty()).then(|| {
            refusal_audit(
                ctx,
                principal,
                facts,
                "ATTACHMENT_REFUSED",
                "Some attachments were not registered: too large, empty, of a kind that \
                 cannot be read, or over the per-message limit.",
                json!({
                    "message_key": facts.message_key,
                    "from": facts.from,
                    "refused_attachments": refused_json(facts),
                }),
            )
        });
        let count = documents.len();
        let new = inbox_row(ctx, facts);
        let receipt = json!({
            "accepted": true,
            "documents": documents,
            "refused_attachments": refused_json(facts),
        });
        routing::with_tenant_connection(registry, target, move |tx| {
            Box::pin(async move {
                let outcome =
                    match inbox::record_settled(tx, &new, InboxState::Processed, receipt).await {
                        Ok(o) => o,
                        Err(e) if e.code() == "IDEMPOTENCY_CONFLICT" => return Ok(()),
                        Err(e) => return Err(e),
                    };
                if let (RecordOutcome::Recorded(_), Some(audit)) = (outcome, refused_audit) {
                    append_audit(tx, &audit)
                        .await
                        .map_err(|e| command_failure("email_in_audit", e))?;
                }
                Ok::<_, JobsError>(())
            })
        })
        .await?;
        Ok(Outcome::Accepted { documents: count })
    }

    /// Store one attachment's bytes under a key derived from the message and
    /// its content (so a redo writes the same object), then its media row.
    async fn store(
        &self,
        registry: &DbRegistry,
        ctx: &ResolvedExecutionContext,
        target: &Target,
        facts: &MailFacts,
        attachment: &message::Attachment,
    ) -> Result<(Uuid, String, String), JobsError> {
        let key = format!(
            "{}/email/{}/{}-{}",
            ctx.tenant_id(),
            &facts.message_key[..32],
            &attachment.sha256[..16],
            attachment.filename
        );
        self.backend
            .put(&key, &attachment.content_type, &attachment.bytes)
            .await
            .map_err(|e| dep("email_in_media_put", e))?;
        let bucket = self.backend.bucket_name();
        let ctx = ctx.clone();
        let (b, k) = (bucket.clone(), key.clone());
        let content_type = attachment.content_type.clone();
        let size = attachment.bytes.len() as i64;
        let checksum = attachment.sha256.clone();
        let filename = attachment.filename.clone();
        let media_id = routing::with_tenant_connection(registry, target.clone(), move |tx| {
            Box::pin(async move {
                verify_execution_binding(tx, &ctx).await?;
                tx.execute(stmt(
                    "INSERT INTO media_objects (id, bucket, object_key, content_type, size_bytes, \
                       checksum_sha256, original_filename, uploaded_by_user_id) \
                     VALUES ($1, $2, $3, $4, $5, $6, $7, NULL) \
                     ON CONFLICT (bucket, object_key) DO NOTHING",
                    vec![
                        Uuid::new_v4().into(),
                        b.clone().into(),
                        k.clone().into(),
                        content_type.into(),
                        size.into(),
                        checksum.clone().into(),
                        filename.into(),
                    ],
                ))
                .await
                .map_err(JobsError::storage)?;
                let row = tx
                    .query_one(stmt(
                        "SELECT id, checksum_sha256 FROM media_objects \
                         WHERE bucket = $1 AND object_key = $2",
                        vec![b.into(), k.into()],
                    ))
                    .await
                    .map_err(JobsError::storage)?
                    .ok_or_else(|| JobsError::dependency("email_in_media_row_missing"))?;
                let stored: String = row
                    .try_get("", "checksum_sha256")
                    .map_err(JobsError::storage)?;
                if stored != checksum {
                    return Err(JobsError::forbidden("email_in_media_checksum_mismatch"));
                }
                row.try_get::<Uuid>("", "id").map_err(JobsError::storage)
            })
        })
        .await?;
        Ok((media_id, bucket, key))
    }
}

impl PassSource for InboundMail {
    fn name(&self) -> &'static str {
        "email.inbound"
    }

    fn pull<'a>(
        &'a self,
        registry: &'a DbRegistry,
        principal: Uuid,
        tenants: &'a [TenantScope],
        stop: &'a AtomicBool,
    ) -> Pin<Box<dyn Future<Output = Result<LaneReport, JobsError>> + Send + 'a>> {
        Box::pin(async move {
            {
                let mut last = self
                    .last_pull
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if last.is_some_and(|at| at.elapsed() < self.policy.interval) {
                    return Ok(LaneReport::default());
                }
                *last = Some(Instant::now());
            }
            let r = self.pull_once(registry, principal, tenants, stop).await?;
            Ok(LaneReport {
                processed: r.fetched,
                completed: r.settled,
                failed: r.deferred,
                dead_lettered: 0,
                detail: Some(format!(
                    "accepted:{} documents:{} rejected:{} duplicates:{} dropped:{}",
                    r.accepted, r.documents, r.rejected, r.duplicates, r.dropped
                )),
            })
        })
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn stmt(sql: &str, values: Vec<sea_orm::Value>) -> Statement {
    Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, values)
}

/// Every route (active or retired) whose token this batch names, from every
/// served tenant. A tenant that cannot be read fails the pull, so no message
/// is dropped as unrouted because its workspace was briefly unreachable.
async fn load_routes(
    registry: &DbRegistry,
    principal: Uuid,
    tenants: &[TenantScope],
    tokens: &[String],
) -> Result<Vec<RouteRow>, JobsError> {
    let tokens: Vec<String> = tokens
        .iter()
        .filter(|t| super::valid_token(t))
        .cloned()
        .collect();
    let mut routes = Vec::new();
    if tokens.is_empty() {
        return Ok(routes);
    }
    for tenant in tenants {
        let Some(first) = tenant.entities.first() else {
            continue;
        };
        let ctx = resolve_worker(
            registry,
            principal,
            tenant.tenant_id,
            &RequestSelection {
                entity_id: Some(*first),
                book_id: None,
                correlation_id: Some("email-in:routes".into()),
                causation_id: None,
            },
        )
        .await
        .map_err(|e| JobsError::forbidden(format!("email_in_routes_ctx:{}", e.reason())))?;
        let target = open_routing_target(registry, ctx.route()).await?;
        let placeholders: Vec<String> = (1..=tokens.len()).map(|i| format!("${i}")).collect();
        let sql = format!(
            "SELECT token, entity_id, status FROM inbound_email_routes WHERE token IN ({})",
            placeholders.join(", ")
        );
        let values: Vec<sea_orm::Value> = tokens.iter().map(|t| t.clone().into()).collect();
        let tenant_id = tenant.tenant_id;
        let rows = routing::with_tenant_connection(registry, target, move |tx| {
            Box::pin(async move {
                let rows = tx
                    .query_all(stmt(&sql, values))
                    .await
                    .map_err(JobsError::storage)?;
                let mut out = Vec::with_capacity(rows.len());
                for r in rows {
                    let status: String = r.try_get("", "status").map_err(JobsError::storage)?;
                    out.push(RouteRow {
                        tenant_id,
                        entity_id: r.try_get("", "entity_id").map_err(JobsError::storage)?,
                        token: r.try_get("", "token").map_err(JobsError::storage)?,
                        active: status == "ACTIVE",
                    });
                }
                Ok::<_, JobsError>(out)
            })
        })
        .await?;
        routes.extend(rows);
    }
    Ok(routes)
}

/// The inbox identity of a message for one entity: its Message-ID digest,
/// qualified by the entity so two entities of one tenant that were both
/// addressed each settle their own row.
fn inbox_event_id(ctx: &ResolvedExecutionContext, facts: &MailFacts) -> String {
    format!("{}:{}", facts.message_key, ctx.entity_id())
}

/// The inbox row for this message in this workspace. The envelope is the
/// message's identity and verdict inputs, never its route token or text.
fn inbox_row(ctx: &ResolvedExecutionContext, facts: &MailFacts) -> NewInboxMessage {
    NewInboxMessage {
        connector_id: CONNECTOR_ID.to_string(),
        external_event_id: inbox_event_id(ctx, facts),
        payload: json!({
            "from": facts.from,
            "auth": auth_json(facts),
            "truncated": facts.truncated,
            "attachments": facts.attachments.iter().map(|a| json!({
                "filename": a.filename,
                "content_type": a.content_type,
                "size": a.bytes.len(),
                "sha256": a.sha256,
            })).collect::<Vec<_>>(),
            "refused_attachments": refused_json(facts),
        }),
        payload_ref: None,
        handler: None,
        entity_id: Some(ctx.entity_id()),
        correlation_id: ctx.correlation_id().map(str::to_string),
        max_attempts: 1,
    }
}

fn auth_json(facts: &MailFacts) -> Value {
    match &facts.auth {
        super::auth::AuthOutcome::Pass { method, domain } => {
            json!({"passed": true, "method": method.as_str(), "domain": domain})
        }
        super::auth::AuthOutcome::Fail(f) => json!({"passed": false, "code": f.code()}),
    }
}

fn refused_json(facts: &MailFacts) -> Vec<Value> {
    facts
        .refused
        .iter()
        .map(|r| json!({"filename": r.filename, "reason": r.reason, "size": r.size}))
        .collect()
}

fn rejection_text(reason: RejectReason) -> &'static str {
    match reason {
        RejectReason::RouteRetired => "Sent to an email-in address that was replaced.",
        RejectReason::MessageTooLarge => "The message is larger than email-in accepts.",
        RejectReason::FromInvalid => "The message does not have exactly one From address.",
        RejectReason::SenderUnverified => "The sender is not on this workspace's verified list.",
        RejectReason::Auth(_) => {
            "The receiving mail server did not confirm the sender's domain (DKIM or SPF)."
        }
        RejectReason::NoUsableAttachment => "The message has no attachment that can be read.",
    }
}

fn refusal_audit(
    ctx: &ResolvedExecutionContext,
    principal: Uuid,
    facts: &MailFacts,
    code: &str,
    text: &str,
    detail: Value,
) -> NewAudit {
    NewAudit {
        audit_id: Uuid::new_v4(),
        command_id: None,
        phase: AuditPhase::EXECUTION,
        outcome: OutcomeKind::Denied,
        operation: Some(OP_RECEIVE.to_string()),
        idempotency_key: Some(format!("email:{}", facts.message_key)),
        payload_digest: None,
        principal_kind: Some("SERVICE_PRINCIPAL".to_string()),
        principal_id: Some(principal),
        membership_id: None,
        entity_id: Some(ctx.entity_id()),
        book_id: None,
        tenant_id: Some(ctx.tenant_id()),
        channel: Some(AUDIT_CHANNEL.to_string()),
        claim_id: None,
        error_code: Some(code.to_string()),
        error_reason: Some(text.to_string()),
        state_before_digest: None,
        state_after_digest: None,
        correlation_id: ctx.correlation_id().map(str::to_string),
        causation_id: None,
        detail: Some(detail),
    }
}

/// A command key bound to the entity, the message and the attachment, so a
/// redo replays and two workspaces never share a receipt.
fn command_key(
    what: &str,
    ctx: &ResolvedExecutionContext,
    facts: &MailFacts,
    sha256: &str,
) -> String {
    let digest = sha256_hex(
        format!(
            "{}|{}|{}|{what}",
            ctx.entity_id(),
            facts.message_key,
            sha256
        )
        .as_bytes(),
    );
    format!("email-in:{what}:{}", &digest[..40])
}

/// The uuid field of a command's succeeded result.
fn succeeded_uuid(exec: &Execution, field: &str) -> Result<Uuid, JobsError> {
    let receipt = match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt,
    };
    if receipt.state != ReceiptState::Succeeded {
        return Err(JobsError::dependency(format!(
            "email_in_{}:{}",
            receipt.operation,
            receipt.error_code.as_deref().unwrap_or("not_succeeded")
        )));
    }
    receipt
        .result
        .as_ref()
        .and_then(|r| r.get(field))
        .and_then(Value::as_str)
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| JobsError::dependency(format!("email_in_{}_result", receipt.operation)))
}
