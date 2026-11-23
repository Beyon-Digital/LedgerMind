//! Staging: turn raw model arguments into a sealed, digest-bound write.
//!
//! `StagedWrite` has private fields and is built only here, so a payload,
//! digest, amount or fact set cannot be supplied by a caller. The gate
//! re-derives what it needs from the tool and the staged payload; nothing the
//! caller hands over is trusted (spec sections 3 and 4).

use serde_json::{json, Value};

use super::gate::{check, ReachBinding};
use super::tool::{ReachError, ReachTool, ToolFacts};
use crate::auth::TenantContext;
use crate::copilot::command_gate::assert_no_float;
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::authority;
use crate::finance::commands::digest::PayloadView;
use crate::finance::copilot::act_gate;
use crate::finance::workflow::digest::{content_digest, intent_digest};

/// The 64 KiB envelope bound (`commands/envelope.rs`).
const MAX_PAYLOAD_BYTES: usize = 64 * 1024;
/// The readable preview is frozen into the approval; it must stay small enough
/// for a person to read and for the approval row.
const MAX_PREVIEW_BYTES: usize = 16 * 1024;

/// A write that has been normalised, decoded, given its facts and digested.
#[derive(Clone)]
pub struct StagedWrite {
    tool: &'static dyn ReachTool,
    op: &'static str,
    contract_version: u32,
    payload: Value,
    bound_digest: String,
    facts: ToolFacts,
    facts_hash: String,
    readable: Value,
    approval_view: Value,
}

impl std::fmt::Debug for StagedWrite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StagedWrite")
            .field("tool", &self.tool.name())
            .field("op", &self.op)
            .field("bound_digest", &self.bound_digest)
            .finish_non_exhaustive()
    }
}

impl StagedWrite {
    pub fn tool(&self) -> &'static dyn ReachTool {
        self.tool
    }
    pub fn op(&self) -> &'static str {
        self.op
    }
    pub fn contract_version(&self) -> u32 {
        self.contract_version
    }
    /// The normalised payload (what gets parked, approved and executed).
    pub fn payload(&self) -> &Value {
        &self.payload
    }
    pub fn bound_digest(&self) -> &str {
        &self.bound_digest
    }
    pub fn facts(&self) -> &ToolFacts {
        &self.facts
    }
    pub fn facts_hash(&self) -> &str {
        &self.facts_hash
    }
    pub fn readable(&self) -> &Value {
        &self.readable
    }
    /// The (possibly redacted) view frozen into the shared approval row.
    pub fn approval_view(&self) -> &Value {
        &self.approval_view
    }
}

/// The digest the approval binds: the same canonical view a journal intent uses,
/// over the normalised payload.
pub fn bound_digest(
    entity_id: &uuid::Uuid,
    book_id: Option<&uuid::Uuid>,
    op: &str,
    contract_version: u32,
    payload: &Value,
) -> String {
    intent_digest(&PayloadView {
        command_type: op,
        contract_version,
        entity_id,
        book_id,
        target: None,
        source_refs: &json!([]),
        approval_id: None,
        policy_revision: None,
        payload,
    })
}

/// Hash of the facts a person's click is bound to. If the world moves between
/// staging and execution (a tax rate, an open item), the hash differs and the
/// write is refused as stale.
pub fn facts_hash(facts: &ToolFacts) -> String {
    content_digest(&facts.canonical())
}

/// Reject facts a tool is not allowed to add.
pub(crate) fn check_fact_keys(tool: &dyn ReachTool, facts: &ToolFacts) -> Result<(), ReachError> {
    for key in facts.extra.keys() {
        if !tool.fact_keys().contains(&key.as_str()) {
            return Err(ReachError::Invalid(format!(
                "fact key {key} is not declared"
            )));
        }
    }
    Ok(())
}

/// An amount-bearing tool must yield an exact decimal amount and a 3-letter
/// currency; anything else is refused, never judged without them.
pub(crate) fn check_amount(tool: &dyn ReachTool, facts: &ToolFacts) -> Result<(), ReachError> {
    if !tool.amount_bearing() {
        return Ok(());
    }
    let amount_ok = facts
        .amount
        .as_deref()
        .map(|a| rust_decimal::Decimal::from_str_exact(a).is_ok())
        .unwrap_or(false);
    let currency_ok = facts
        .currency
        .as_deref()
        .map(|c| c.len() == 3 && c.chars().all(|ch| ch.is_ascii_uppercase()))
        .unwrap_or(false);
    if amount_ok && currency_ok {
        Ok(())
    } else {
        Err(ReachError::Invalid(
            "the amount and currency could not be established".into(),
        ))
    }
}

/// Stage a write: gate check, reject floats, normalise, read facts, digest.
/// Writes nothing and records nothing.
pub async fn stage(
    registry: &DbRegistry,
    ctx: &TenantContext,
    binding: &ReachBinding,
    tool: &'static dyn ReachTool,
    raw_args: &Value,
) -> Result<StagedWrite, ReachError> {
    check(binding, tool)?;
    if !ctx.scopes.iter().any(|s| s == tool.required_scope()) {
        return Err(ReachError::Refused("not permitted for this user".into()));
    }
    let fctx = match act_gate::resolve_lane(registry, ctx).await {
        Ok(Ok(fctx)) => fctx,
        Ok(Err(_)) => {
            return Err(ReachError::Refused(
                "not permitted in this workspace".into(),
            ))
        }
        Err(e) => {
            // Infrastructure detail stays server-side; the model sees a class.
            tracing::warn!(error = %e, "reach staging could not resolve the lane");
            return Err(ReachError::Dependency("temporarily unavailable".into()));
        }
    };
    stage_in(registry, &fctx, binding, tool, raw_args).await
}

/// [`stage`] with an already resolved context.
pub async fn stage_in(
    registry: &DbRegistry,
    fctx: &ResolvedExecutionContext,
    binding: &ReachBinding,
    tool: &'static dyn ReachTool,
    raw_args: &Value,
) -> Result<StagedWrite, ReachError> {
    check(binding, tool)?;
    assert_no_float(raw_args).map_err(ReachError::Invalid)?;
    for cap in tool.caps_all() {
        if !fctx.has_capability(cap) {
            return Err(ReachError::Refused("not permitted for this user".into()));
        }
    }
    let payload = tool.normalise(raw_args)?;
    if payload.to_string().len() > MAX_PAYLOAD_BYTES {
        return Err(ReachError::Invalid("the request is too large".into()));
    }
    let facts = tool.facts(registry, fctx, &payload).await?;
    check_fact_keys(tool, &facts)?;
    check_amount(tool, &facts)?;
    let contract_version = authority::policy_for(tool.op())
        .map(|p| p.contract_version)
        .ok_or_else(|| ReachError::Refused(format!("{} has no authority policy", tool.op())))?;
    let digest = bound_digest(
        &fctx.entity_id(),
        fctx.book_id().as_ref(),
        tool.op(),
        contract_version,
        &payload,
    );
    let readable = tool.readable(&payload, &facts).to_value();
    if readable.to_string().len() > MAX_PREVIEW_BYTES {
        return Err(ReachError::Invalid(
            "the change is too large to review in one step".into(),
        ));
    }
    let approval_view = tool.approval_view(&payload, &facts).to_value();
    Ok(StagedWrite {
        tool,
        op: tool.op(),
        contract_version,
        facts_hash: facts_hash(&facts),
        payload,
        bound_digest: digest,
        facts,
        readable,
        approval_view,
    })
}
