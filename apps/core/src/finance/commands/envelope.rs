//! The command envelope (handoff §6.2, contracts/v1/command-envelope.md).
//!
//! Every money-affecting request arrives as a `CommandEnvelope`: the typed
//! payload plus its scope (tenant/entity/book), the version expectations it
//! was authorized against, the idempotency key, and the P05 claim binding
//! when the operation is a critical write. Canonical payload → payload
//! digest → command identity is derived by the kernel — callers never
//! supply digests or command ids.
//!
//! There is deliberately no `requested_by`, `tenant_id` input, `schema`,
//! `model_name`, or free-form `sql`/`code` field: scope comes only from the
//! resolved execution context, and execution types are an allowlist the
//! caller chooses — never model-created execution scope.

use uuid::Uuid;

use super::digest;
use super::error::CommandError;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::context::AccountingDate;

/// Bounded request sizes (§20): keys, types, and payload bytes are capped.
pub const MAX_COMMAND_TYPE_LEN: usize = 128;
pub const MAX_IDEMPOTENCY_KEY_LEN: usize = 128;
pub const MAX_PAYLOAD_BYTES: usize = 64 * 1024;
pub const MAX_SOURCE_REFS: usize = 32;
pub const MAX_CORRELATION_LEN: usize = 128;

/// The versioned resource the command asserts it is operating on — the
/// `expected_version` / `If-Match` binding (§17.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandTarget {
    pub resource_kind: String,
    pub resource_id: String,
    /// `None` = unversioned write; `Some(v)` binds the command to the
    /// version the caller observed.
    pub expected_version: Option<i64>,
}

/// A provenance reference to a source document/event the command derives
/// from (§9.2 lineage).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceRef {
    pub kind: String,
    pub id: String,
    pub version: Option<String>,
}

/// Declared posting scope for commands that write journal lines: the UoW
/// takes the period `FOR SHARE` guards (sorted `book_id`) in the documented
/// lock order BEFORE the handler runs. The semantic open/closed evaluation
/// belongs to the handler's domain.
#[derive(Debug, Clone)]
pub struct PostingScope {
    pub accounting_date: AccountingDate,
    pub book_ids: Vec<Uuid>,
}

#[derive(Debug, Clone)]
pub struct CommandEnvelope {
    /// The command-family discriminator (e.g. `"journal.post"`) — also the
    /// recorded `operation` the receipt uniqueness binds to.
    pub command_type: String,
    /// Typed contract version of the operation.
    pub contract_version: u32,
    /// Caller-supplied idempotency key — mandatory for money-affecting
    /// commands (§17.3). Same UI retry = same key; a deliberate changed
    /// operation = new key.
    pub idempotency_key: String,
    /// The entity this command targets — validated against the resolved
    /// execution context (never trusted as routing input).
    pub entity_id: Uuid,
    /// Book scope; must equal the context's bound book when the context
    /// carries one.
    pub book_id: Option<Uuid>,
    /// Versioned target binding.
    pub target: Option<CommandTarget>,
    /// The typed payload — hashed through the canonical form.
    pub payload: serde_json::Value,
    /// Provenance references for lineage.
    pub source_refs: Vec<SourceRef>,
    pub correlation_id: Option<String>,
    pub causation_id: Option<String>,
    /// Approval/preview binding — the digest covers these so a stale or
    /// mismatched approval cannot ride in under the same key.
    pub approval_id: Option<Uuid>,
    pub policy_revision: Option<String>,
    /// The P05 authorization claim this execution consumes (`None` for
    /// operations that are not critical writes).
    pub claim_id: Option<Uuid>,
    /// Declared posting scope — when set, the UoW takes the period guards
    /// in lock order before the handler runs.
    pub posting: Option<PostingScope>,
}

impl CommandEnvelope {
    /// The recorded operation name — uniqueness binds (operation, key)
    /// within the tenant.
    pub fn operation(&self) -> String {
        self.command_type.clone()
    }

    /// The canonical payload digest — the business-meaning binding stored
    /// on the receipt.
    pub fn payload_digest(&self) -> String {
        let target = self.target.as_ref().map(|t| {
            serde_json::json!({
                "kind": t.resource_kind,
                "id": t.resource_id,
                "expected_version": t.expected_version,
            })
        });
        let refs = self.source_refs_value();
        digest::payload_digest(&digest::PayloadView {
            command_type: &self.command_type,
            contract_version: self.contract_version,
            entity_id: &self.entity_id,
            book_id: self.book_id.as_ref(),
            target: target.as_ref(),
            source_refs: &refs,
            approval_id: self.approval_id.as_ref(),
            policy_revision: self.policy_revision.as_deref(),
            payload: &self.payload,
        })
    }

    /// The digest an `approvals.bound_digest` is minted against — the
    /// payload view with the approval and provenance normalized out
    /// (`approval_id = None`, `source_refs = []`). This is the canonical
    /// approval-binding convention (§8.2): a bound artifact can be
    /// re-derived from the envelope it authorizes, so the UoW can compare
    /// the recorded binding with the actual invocation (LM-PAR-02).
    pub fn bound_artifact_digest(&self) -> String {
        let target = self.target.as_ref().map(|t| {
            serde_json::json!({
                "kind": t.resource_kind,
                "id": t.resource_id,
                "expected_version": t.expected_version,
            })
        });
        digest::payload_digest(&digest::PayloadView {
            command_type: &self.command_type,
            contract_version: self.contract_version,
            entity_id: &self.entity_id,
            book_id: self.book_id.as_ref(),
            target: target.as_ref(),
            source_refs: &serde_json::Value::Array(Vec::new()),
            approval_id: None,
            policy_revision: self.policy_revision.as_deref(),
            payload: &self.payload,
        })
    }

    fn source_refs_value(&self) -> serde_json::Value {
        serde_json::Value::Array(
            self.source_refs
                .iter()
                .map(|r| {
                    serde_json::json!({
                        "kind": r.kind,
                        "id": r.id,
                        "version": r.version,
                    })
                })
                .collect(),
        )
    }

    /// The deterministic command identity for (tenant, operation, key,
    /// digest). A retry derives the same id.
    pub fn command_id(&self, tenant_id: &Uuid, payload_digest: &str) -> Uuid {
        digest::command_identity(
            tenant_id,
            &self.operation(),
            &self.idempotency_key,
            payload_digest,
        )
    }

    /// The book this command executes against: the envelope's explicit book
    /// or the context's bound book.
    pub fn effective_book(&self, ctx: &ResolvedExecutionContext) -> Option<Uuid> {
        self.book_id.or_else(|| ctx.book_id())
    }

    /// Shape/size/scope validation — §6.4 step 2 (before any transaction).
    pub fn validate(&self, ctx: &ResolvedExecutionContext) -> Result<(), CommandError> {
        if self.command_type.is_empty() || self.command_type.len() > MAX_COMMAND_TYPE_LEN {
            return Err(CommandError::forbidden("command_type_bounds"));
        }
        if self.contract_version == 0 {
            return Err(CommandError::forbidden("contract_version_invalid"));
        }
        if self.idempotency_key.is_empty() || self.idempotency_key.len() > MAX_IDEMPOTENCY_KEY_LEN {
            return Err(CommandError::forbidden("idempotency_key_bounds"));
        }
        if self.source_refs.len() > MAX_SOURCE_REFS {
            return Err(CommandError::forbidden("source_refs_bound"));
        }
        for corr in [&self.correlation_id, &self.causation_id]
            .into_iter()
            .flatten()
        {
            if corr.len() > MAX_CORRELATION_LEN {
                return Err(CommandError::forbidden("correlation_bounds"));
            }
        }
        if self.entity_id != ctx.entity_id() {
            // Scope declared by the envelope must equal the resolved
            // context — anything else would smuggle cross-entity intent.
            return Err(CommandError::forbidden("entity_scope_mismatch"));
        }
        if let (Some(env_book), Some(ctx_book)) = (self.book_id, ctx.book_id()) {
            if env_book != ctx_book {
                return Err(CommandError::forbidden("book_scope_mismatch"));
            }
        }
        let canonical_len = digest::canonical_json(&self.payload).len();
        if canonical_len > MAX_PAYLOAD_BYTES {
            return Err(CommandError::forbidden("payload_size_bound"));
        }
        Ok(())
    }
}
