//! The assembled GraphQL perimeter (SDL parity with the Strawberry reference).
//!
//! Type and field names are pinned byte-for-byte against
//! `tests/golden/sdl.txt` (modulo the documented normalizations in the parity
//! harness: description blocks, `@specifiedBy` directives on the shared JSON
//! scalar, explicit `= null` defaults that the GraphQL spec treats as
//! identical to implicit nulls, and type-block ordering). Monetary fields are
//! `String`-typed everywhere — never floats (Requirement 5.1).

mod guards;
mod scalars;
#[cfg(test)]
mod tests;
pub mod types;

pub use async_graphql::{EmptySubscription, Schema};
pub use guards::{PerimeterGuard, REQUIRED_SCOPES};

use crate::auth::TenantContext;
use crate::copilot;
use crate::copilot::errors::CopilotStoreError;
use crate::db;
use crate::errors::PersistenceError;
use crate::ledger;
use crate::render;
use async_graphql::{Context, ErrorExtensions, Object, Result, ID};
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use std::str::FromStr;

/// Request-scoped perimeter data injected per operation.
///
/// Mirrors the reference context getter: authentication failures at the HTTP
/// edge yield `tenant_context: None` — never an HTTP 401; guarded fields
/// surface GraphQL errors instead (Requirement 4.1).
#[derive(Clone, Default)]
pub struct PerimeterContext {
    pub tenant_context: Option<TenantContext>,
}

// ---------------------------------------------------------------------------
// Query root
// ---------------------------------------------------------------------------
pub struct RootQuery;

#[Object(name = "RootQuery")]
impl RootQuery {
    #[graphql(guard = "PerimeterGuard::new(&[\"ledger:read\"], Some(tenant_id.clone()))")]
    // tenant_id feeds the guard expression path
    #[allow(unused_variables)]
    async fn get_account_balances(
        &self,
        ctx: &Context<'_>,
        tenant_id: async_graphql::ID,
    ) -> Result<Vec<types::AccountBalance>> {
        let registry = required_registry(ctx)?;
        let tenant = required_tenant(ctx)?;
        let target = db::routing::resolve_target(registry.as_ref(), &tenant)
            .await
            .map_err(persistence_error)?;
        let result = db::with_tenant_connection(registry.as_ref(), target, |tx| {
            Box::pin(async move {
                // HC03: activated tenants read the canonical book-scoped
                // balance, never the retired cache column.
                let lane = crate::accounting::canonical::scope(tx).await?;
                let balance_col = match lane {
                    crate::accounting::canonical::LaneScope::Legacy => {
                        "current_balance".to_string()
                    }
                    _ => crate::accounting::canonical::balance_expr(
                        lane.canonical_book(),
                        "chart_of_accounts",
                    ),
                };
                let rows = tx
                    .query_all(Statement::from_string(
                        DbBackend::Postgres,
                        format!(
                            "SELECT id::text AS id, account_number, account_name, \
                             {balance_col}::text AS current_balance \
                             FROM chart_of_accounts"
                        ),
                    ))
                    .await
                    .map_err(pe_storage)?;
                let mut out = Vec::with_capacity(rows.len());
                for row in rows {
                    out.push(types::AccountBalance {
                        account_id: ID(row.try_get::<String>("", "id").map_err(pe_storage)?),
                        account_number: row
                            .try_get::<String>("", "account_number")
                            .map_err(pe_storage)?,
                        account_name: row
                            .try_get::<String>("", "account_name")
                            .map_err(pe_storage)?,
                        // Exact-decimal passthrough: text -> Decimal -> 4-dp string.
                        balance: render::format_money(
                            &Decimal::from_str(
                                &row.try_get::<String>("", "current_balance")
                                    .map_err(pe_storage)?,
                            )
                            .map_err(pe_decimal)?,
                        ),
                    });
                }
                Ok(out) // empty table => empty list, never an error (Req 7.1)
            })
        })
        .await;
        result.map_err(persistence_error)
    }

    #[graphql(guard = "PerimeterGuard::new(&[\"ledger:read\"], Some(tenant_id.clone()))")]
    // tenant_id feeds the guard expression path
    #[allow(unused_variables)]
    async fn get_transaction_ledger(
        &self,
        ctx: &Context<'_>,
        tenant_id: async_graphql::ID,
        limit: i32,
        offset: i32,
    ) -> Result<types::LedgerResult> {
        // Validation runs BEFORE any connection is opened or any read is
        // performed (Requirement 7.2) — this ordering is golden-pinned.
        if limit < 0 {
            return Err(validation_error("limit", limit));
        }
        if offset < 0 {
            return Err(validation_error("offset", offset));
        }
        let registry = required_registry(ctx)?;
        let tenant = required_tenant(ctx)?;
        let target = db::routing::resolve_target(registry.as_ref(), &tenant)
            .await
            .map_err(persistence_error)?;
        let result = db::with_tenant_connection(registry.as_ref(), target, |tx| {
            Box::pin(async move {
                // HC03: activated tenants read book-scoped lines; the
                // projected table is legacy-only there.
                let lane = crate::accounting::canonical::scope(tx).await?;
                let count_sql = match lane {
                    crate::accounting::canonical::LaneScope::Legacy => {
                        "SELECT count(*)::text AS n FROM projected_ledger_entries".to_string()
                    }
                    _ => format!(
                        "SELECT count(*)::text AS n FROM book_journal_lines \
                         WHERE book_id = '{}'",
                        lane.canonical_book()
                    ),
                };
                let (entries_from, desc_col) = match lane {
                    crate::accounting::canonical::LaneScope::Legacy => {
                        ("projected_ledger_entries e".to_string(), "e.description")
                    }
                    _ => (
                        crate::accounting::canonical::ledger_from(lane.canonical_book()),
                        "j.description",
                    ),
                };
                let count_row = tx
                    .query_one(Statement::from_string(DbBackend::Postgres, count_sql))
                    .await
                    .map_err(pe_storage)?
                    .ok_or_else(|| PersistenceError::Storage("count row missing".into()))?;
                let total_count: i64 = count_row
                    .try_get::<String>("", "n")
                    .map_err(pe_storage)?
                    .parse()
                    .unwrap_or(0);

                let rows = tx
                    .query_all(Statement::from_sql_and_values(
                        DbBackend::Postgres,
                        format!(
                            "SELECT e.id::text AS id, e.posted_at, {desc_col} AS description, \
                             e.debit_amount::text AS debit_amount, \
                             e.credit_amount::text AS credit_amount \
                             FROM {entries_from} \
                             ORDER BY e.posted_at ASC, e.id ASC LIMIT $1 OFFSET $2"
                        ),
                        [i64::from(limit).into(), i64::from(offset).into()],
                    ))
                    .await
                    .map_err(pe_storage)?;

                let entries = rows
                    .iter()
                    .map(|row| {
                        Ok::<types::LedgerEntry, PersistenceError>(types::LedgerEntry {
                            id: ID(row.try_get::<String>("", "id").map_err(pe_storage)?),
                            posted_at: render::format_utc_isoformat(
                                row.try_get::<chrono::DateTime<chrono::Utc>>("", "posted_at")
                                    .map_err(pe_storage)?,
                            ),
                            description: row
                                .try_get::<Option<String>>("", "description")
                                .map_err(pe_storage)?
                                .unwrap_or_default(),
                            debits: render::format_money(
                                &Decimal::from_str(
                                    &row.try_get::<String>("", "debit_amount")
                                        .map_err(pe_storage)?,
                                )
                                .map_err(pe_decimal)?,
                            ),
                            credits: render::format_money(
                                &Decimal::from_str(
                                    &row.try_get::<String>("", "credit_amount")
                                        .map_err(pe_storage)?,
                                )
                                .map_err(pe_decimal)?,
                            ),
                        })
                    })
                    .collect::<Result<Vec<_>, PersistenceError>>()?;

                // offset >= total_count => empty page, accurate count (Req 7.3).
                Ok(types::LedgerResult {
                    total_count: i32::try_from(total_count).unwrap_or(i32::MAX),
                    entries,
                })
            })
        })
        .await;
        result.map_err(persistence_error)
    }

    #[graphql(guard = "PerimeterGuard::new(&[\"ledger:read\"], Some(tenant_id.clone()))")]
    // tenant_id feeds the guard expression path
    #[allow(unused_variables)]
    async fn get_private_document_url(
        &self,
        ctx: &Context<'_>,
        tenant_id: async_graphql::ID,
        document_id: async_graphql::ID,
    ) -> Result<types::SecureUrlResult> {
        let registry = required_registry(ctx)?;
        let tenant = required_tenant(ctx)?;
        // A non-UUID document id can match no row — treated exactly like an
        // absent document (Python `_coerce_document_id`) ⇒ FORBIDDEN.
        let document_uuid = uuid::Uuid::parse_str(&document_id).ok();
        let target = db::routing::resolve_target(registry.as_ref(), &tenant)
            .await
            .map_err(persistence_error)?;
        let record = db::with_tenant_connection(registry.as_ref(), target, |tx| {
            Box::pin(async move {
                match document_uuid {
                    Some(id) => crate::vault::lookup_document(tx, id)
                        .await
                        .map_err(pe_storage),
                    None => Ok(None),
                }
            })
        })
        .await
        .map_err(persistence_error)?;
        let Some(record) = record else {
            // Ownership failure issues NO SAS and NO URL (Requirement 9.1);
            // message/code verbatim from the reference Authorization_Error.
            return Err(authorization_error());
        };
        let settings = crate::vault::load_vault_settings().map_err(vault_config_error)?;
        let (authorized_url, expires_at) =
            crate::vault::mint_read_sas_with_default_signer(&record, &settings, chrono::Utc::now())
                .await
                .map_err(vault_config_error)?;
        Ok(types::SecureUrlResult {
            document_id: ID(record.document_id.to_string()),
            authorized_url,
            expires_at: render::format_utc_isoformat(expires_at),
        })
    }

    #[graphql(guard = "PerimeterGuard::new(&[], Some(tenant_id.clone()))")]
    // tenant_id feeds the guard expression path
    #[allow(unused_variables)]
    // tenant_id feeds the guard expression path
    #[allow(unused_variables)]
    async fn copilot_suggestions(
        &self,
        ctx: &Context<'_>,
        tenant_id: async_graphql::ID,
    ) -> Result<Vec<types::SuggestionType>> {
        let registry = required_registry(ctx)?;
        let tenant = required_tenant(ctx)?;
        let engine = copilot::engine_for(registry);
        let suggestions = engine
            .list_suggestions(&tenant)
            .await
            .map_err(copilot_store_error)?;
        Ok(suggestions
            .iter()
            .map(types::SuggestionType::from_model)
            .collect())
    }

    #[graphql(guard = "PerimeterGuard::new(&[], Some(tenant_id.clone()))")]
    // tenant_id feeds the guard expression path
    #[allow(unused_variables)]
    async fn copilot_chat_session(
        &self,
        ctx: &Context<'_>,
        tenant_id: async_graphql::ID,
        session_id: uuid::Uuid,
    ) -> Result<Option<types::ChatSessionType>> {
        let registry = required_registry(ctx)?;
        let tenant = required_tenant(ctx)?;
        let engine = copilot::engine_for(registry);
        match engine.get_session(&tenant, session_id).await {
            Ok(session) => Ok(Some(types::ChatSessionType::from_model(&session))),
            // Absent from the acting tenant's scope ⇒ null (KeyError → None parity).
            Err(CopilotStoreError::NotFound(_)) => Ok(None),
            Err(e) => Err(copilot_error(e.into())),
        }
    }

    #[graphql(guard = "PerimeterGuard::new(&[], Some(tenant_id.clone()))")]
    // tenant_id feeds the guard expression path
    #[allow(unused_variables)]
    async fn copilot_automations(
        &self,
        ctx: &Context<'_>,
        tenant_id: async_graphql::ID,
    ) -> Result<Vec<types::AutomationDefinitionType>> {
        let registry = required_registry(ctx)?;
        let tenant = required_tenant(ctx)?;
        let engine = copilot::engine_for(registry);
        let definitions = engine
            .list_automations(&tenant)
            .await
            .map_err(copilot_store_error)?;
        Ok(definitions
            .iter()
            .map(types::AutomationDefinitionType::from_model)
            .collect())
    }
}

// ---------------------------------------------------------------------------
// Mutation root
// ---------------------------------------------------------------------------
pub struct RootMutation;

#[Object(name = "RootMutation")]
impl RootMutation {
    #[graphql(guard = "PerimeterGuard::new(&[\"ledger:write\"], Some(tenant_id.clone()))")]
    // tenant_id feeds the guard expression path
    #[allow(unused_variables)]
    async fn book_manual_journal_entry(
        &self,
        ctx: &Context<'_>,
        tenant_id: async_graphql::ID,
        input: types::JournalEntryInput,
    ) -> Result<types::TransactionStatus> {
        // Serialize VERBATIM: line amounts stay the client-supplied strings —
        // no float parsing anywhere on this boundary (Requirement 8.1).
        let payload_json = serde_json::json!({
            "description": input.description,
            "value_date": input.value_date,
            "lines": input.lines.iter().map(|l| serde_json::json!({
                "account_number": l.account_number,
                "debit_amount": l.debit_amount,
                "credit_amount": l.credit_amount,
            })).collect::<Vec<_>>(),
        });

        let aggregate = uuid::Uuid::new_v4();
        let tenant = required_tenant(ctx)?;
        let registry = required_registry(ctx)?;
        // HC03: activated tenants post through the canonical runtime —
        // same wire payload, claim-bound, dedupe via the journal identity.
        let outcome =
            match crate::accounting::canonical::activated(registry.as_ref(), &tenant).await {
                Ok(true) => {
                    match crate::accounting::canonical::post_wire_journal(
                        registry.as_ref(),
                        &tenant,
                        crate::finance::authorization::RequestChannel::Graphql,
                        &payload_json,
                        &format!("legacy:{aggregate}"),
                    )
                    .await
                    {
                        Ok(o) => o,
                        Err(e) => degraded(&format!("{e:?}")),
                    }
                }
                Ok(false) => {
                    let cmd = ledger::CommitCommand {
                        user_id: tenant.user_id.clone(),
                        command_type: BOOK_JOURNAL_ENTRY_COMMAND.to_string(),
                        aggregate_id: aggregate,
                        expected_version: 0,
                        raw_json_payload: payload_json.to_string(),
                        execution_id: None,
                        canonical_runtime: false,
                    };
                    commit_command(ctx, cmd).await
                }
                Err(e) => degraded(&format!("{e:?}")),
            };
        Ok(types::TransactionStatus {
            success: outcome.success,
            aggregate_version: outcome.dynamic_version,
            error_details: if outcome.tracking_error.is_empty() {
                None
            } else {
                Some(outcome.tracking_error)
            },
        })
    }

    #[graphql(guard = "PerimeterGuard::new(&[\"invoice:approve\"], Some(tenant_id.clone()))")]
    // tenant_id feeds the guard expression path
    #[allow(unused_variables)]
    async fn override_ai_reconciliation(
        &self,
        ctx: &Context<'_>,
        tenant_id: async_graphql::ID,
        input: types::ReconciliationOverrideInput,
    ) -> Result<types::ReconciliationStatus> {
        let reconciled_at = render::format_utc_isoformat(chrono::Utc::now());
        // NO AI matching here (Requirement 8.7): record/forward only.
        let payload = serde_json::json!({
            "bank_transaction_id": input.bank_transaction_id,
            "matched_system_entity_id": input.matched_system_entity_id,
            "override_reason": input.override_reason,
            "user_id": required_tenant(ctx)?.user_id.clone(),
        })
        .to_string();

        let tenant = required_tenant(ctx)?;
        let user_id = tenant.user_id.clone();
        let registry = required_registry(ctx)?;
        // HC03: marker command — recorded verbatim on either lane; the
        // lane flag follows the tenant's activation state.
        let canonical_runtime =
            match crate::accounting::canonical::activated(registry.as_ref(), &tenant).await {
                Ok(v) => v,
                Err(e) => {
                    let _ = degraded(&format!("{e:?}"));
                    false
                }
            };
        let cmd = ledger::CommitCommand {
            user_id,
            command_type: RECONCILIATION_OVERRIDE_COMMAND.to_string(),
            aggregate_id: input.bank_transaction_id,
            expected_version: 0,
            raw_json_payload: payload,
            execution_id: None,
            canonical_runtime,
        };
        let outcome = commit_command(ctx, cmd).await;
        Ok(types::ReconciliationStatus {
            success: outcome.success,
            reconciled_at,
        })
    }

    #[graphql(guard = "PerimeterGuard::new(&[], Some(tenant_id.clone()))")]
    // tenant_id feeds the guard expression path
    #[allow(unused_variables)]
    async fn copilot_suggest(
        &self,
        ctx: &Context<'_>,
        tenant_id: async_graphql::ID,
        input: types::CopilotSuggestInput,
    ) -> Result<types::SuggestionType> {
        let registry = required_registry(ctx)?;
        let tenant = required_tenant(ctx)?;
        let engine = copilot::engine_for(registry);
        let request = copilot::SuggestionRequest {
            transaction_text: input.transaction_text,
            suggestion_type: input.suggestion_type,
            proposed_amount: input.proposed_amount,
            payload: input.payload.map(|p| p.0).unwrap_or(serde_json::json!({})),
            aggregate_id: input.aggregate_id,
            expected_version: input.expected_version,
        };
        let suggestion = engine
            .suggest(&tenant, &request, None)
            .await
            .map_err(copilot_error)?;
        Ok(types::SuggestionType::from_model(&suggestion))
    }

    #[graphql(guard = "PerimeterGuard::new(&[], Some(tenant_id.clone()))")]
    // tenant_id feeds the guard expression path
    #[allow(unused_variables)]
    async fn copilot_accept_suggestion(
        &self,
        ctx: &Context<'_>,
        tenant_id: async_graphql::ID,
        suggestion_id: uuid::Uuid,
    ) -> Result<types::TransactionStatus> {
        let registry = required_registry(ctx)?;
        let tenant = required_tenant(ctx)?;
        let engine = copilot::engine_for(registry);
        let result = engine
            .accept_suggestion(&tenant, suggestion_id)
            .await
            .map_err(copilot_error)?;
        Ok(transaction_status_from_gate(&result, "ledger:write"))
    }

    #[graphql(guard = "PerimeterGuard::new(&[], Some(tenant_id.clone()))")]
    // tenant_id feeds the guard expression path
    #[allow(unused_variables)]
    async fn copilot_propose_reconciliation(
        &self,
        ctx: &Context<'_>,
        tenant_id: async_graphql::ID,
        input: types::CopilotProposeReconciliationInput,
    ) -> Result<types::ReconciliationProposalType> {
        let registry = required_registry(ctx)?;
        let tenant = required_tenant(ctx)?;
        let engine = copilot::engine_for(registry);
        let request = copilot::ProposeReconciliationRequest {
            bank_transaction_id: input.bank_transaction_id,
            bank_transaction: input.bank_transaction,
            candidates: input
                .candidates
                .iter()
                .map(|c| (c.system_entity_id, c.description.clone()))
                .collect(),
            proposed_amount: input.proposed_amount,
        };
        let proposal = engine
            .propose_reconciliation(&tenant, &request, None)
            .await
            .map_err(copilot_error)?;
        Ok(types::ReconciliationProposalType::from_model(&proposal))
    }

    #[graphql(guard = "PerimeterGuard::new(&[], Some(tenant_id.clone()))")]
    // tenant_id feeds the guard expression path
    #[allow(unused_variables)]
    async fn copilot_accept_reconciliation(
        &self,
        ctx: &Context<'_>,
        tenant_id: async_graphql::ID,
        proposal_id: uuid::Uuid,
        override_reason: String,
    ) -> Result<types::ReconciliationStatus> {
        let registry = required_registry(ctx)?;
        let tenant = required_tenant(ctx)?;
        let engine = copilot::engine_for(registry);
        let (result, _updated) = engine
            .accept_reconciliation(&tenant, proposal_id, &override_reason)
            .await
            .map_err(copilot_error)?;
        Ok(reconciliation_status_from_gate(&result))
    }

    #[graphql(guard = "PerimeterGuard::new(&[], Some(tenant_id.clone()))")]
    // tenant_id feeds the guard expression path
    #[allow(unused_variables)]
    async fn copilot_reject_reconciliation(
        &self,
        ctx: &Context<'_>,
        tenant_id: async_graphql::ID,
        proposal_id: uuid::Uuid,
    ) -> Result<types::ReconciliationProposalType> {
        let registry = required_registry(ctx)?;
        let tenant = required_tenant(ctx)?;
        let engine = copilot::engine_for(registry);
        let proposal = engine
            .reject_reconciliation(&tenant, proposal_id)
            .await
            .map_err(copilot_error)?;
        Ok(types::ReconciliationProposalType::from_model(&proposal))
    }

    #[graphql(guard = "PerimeterGuard::new(&[], Some(tenant_id.clone()))")]
    // tenant_id feeds the guard expression path
    #[allow(unused_variables)]
    async fn copilot_chat(
        &self,
        ctx: &Context<'_>,
        tenant_id: async_graphql::ID,
        message: String,
        session_id: Option<uuid::Uuid>,
    ) -> Result<types::ChatTurnType> {
        let registry = required_registry(ctx)?;
        let tenant = required_tenant(ctx)?;
        let engine = copilot::engine_for(registry);
        let turn = engine
            .chat(&tenant, session_id, &message, None)
            .await
            .map_err(copilot_error)?;
        Ok(types::ChatTurnType::from_model(&turn))
    }

    #[graphql(guard = "PerimeterGuard::new(&[], Some(tenant_id.clone()))")]
    // tenant_id feeds the guard expression path
    #[allow(unused_variables)]
    async fn copilot_create_automation(
        &self,
        ctx: &Context<'_>,
        tenant_id: async_graphql::ID,
        input: types::CopilotCreateAutomationInput,
    ) -> Result<types::AutomationDefinitionType> {
        let registry = required_registry(ctx)?;
        let tenant = required_tenant(ctx)?;
        let engine = copilot::engine_for(registry);
        let definition = engine
            .create_automation(
                &tenant,
                &input.name,
                input.trigger.0,
                input.steps.0,
                input.action.0,
            )
            .await
            .map_err(copilot_store_error)?;
        Ok(types::AutomationDefinitionType::from_model(&definition))
    }
}

/// Domain command names carried into `events.command_type`/`event_type`
/// (reference contract, Requirement 4.1 of the perimeter spec).
/// Perimeter command-type names — aliases of the dispatch registry's
/// canonical constants (`ledger::projections`), kept under the historical
/// names for the resolver surface.
pub const BOOK_JOURNAL_ENTRY_COMMAND: &str = ledger::projections::BOOK_JOURNAL_ENTRY;
pub const RECONCILIATION_OVERRIDE_COMMAND: &str = ledger::projections::RECONCILIATION_OVERRIDE;

/// Route one command through the native handler inside a tenant-scoped
/// transaction. Mirrors the reference resilience contract: downstream failure
/// NEVER raises out of the resolver — it degrades to a failure outcome.
async fn commit_command(ctx: &Context<'_>, cmd: ledger::CommitCommand) -> ledger::CommitOutcome {
    let registry = match required_registry(ctx) {
        Ok(r) => r,
        Err(e) => return degraded(&format!("{e:?}")),
    };
    let tenant = match required_tenant(ctx) {
        Ok(t) => t,
        Err(e) => return degraded(&format!("{e:?}")),
    };
    let target = match db::routing::resolve_target(registry.as_ref(), &tenant).await {
        Ok(t) => t,
        Err(e) => return degraded(&format!("{e:?}")),
    };
    match db::with_tenant_connection(registry.as_ref(), target, |tx| {
        Box::pin(async move {
            ledger::commit(tx, cmd)
                .await
                .map_err(PersistenceError::from)
        })
    })
    .await
    {
        Ok(outcome) => outcome,
        Err(e) => degraded(&e.to_string()),
    }
}

fn degraded(msg: &str) -> ledger::CommitOutcome {
    tracing::error!(error = msg, "command degraded to failure outcome");
    ledger::CommitOutcome::failure(ledger::EXECUTION_CODE_VALIDATION_ERROR, msg)
}

/// The reference `Authorization_Error` raised on ownership failure — verbatim
/// message and `FORBIDDEN` code; issuing it mints no SAS and no URL
/// (Requirement 9.1).
fn authorization_error() -> async_graphql::Error {
    async_graphql::Error::new(
        "Authorization failure: the requested document is not owned by this tenant",
    )
    .extend_with(|_, extensions: &mut async_graphql::ErrorExtensionValues| {
        extensions.set("code", "FORBIDDEN");
    })
}

/// Vault misconfiguration is a server problem (INTERNAL class), never a
/// client-auth failure; the message names only env variables, never values.
fn vault_config_error(e: crate::vault::VaultConfigurationError) -> async_graphql::Error {
    tracing::error!(error = %e, "vault misconfiguration");
    async_graphql::Error::new(e.to_string()).extend_with(
        |_, extensions: &mut async_graphql::ErrorExtensionValues| {
            extensions.set("code", "INTERNAL");
        },
    )
}

/// Copilot failures surface as GraphQL INTERNAL errors — the reference raised
/// its exception hierarchy through Strawberry as 500-class outcomes.
fn copilot_error(e: crate::copilot::engine::CopilotFailure) -> async_graphql::Error {
    tracing::error!(error = %e, "copilot operation failed");
    async_graphql::Error::new(e.to_string()).extend_with(
        |_, extensions: &mut async_graphql::ErrorExtensionValues| {
            extensions.set("code", "INTERNAL");
        },
    )
}

fn copilot_store_error(e: crate::copilot::errors::CopilotStoreError) -> async_graphql::Error {
    tracing::error!(error = %e, "copilot store read failed");
    async_graphql::Error::new(e.to_string()).extend_with(
        |_, extensions: &mut async_graphql::ErrorExtensionValues| {
            extensions.set("code", "INTERNAL");
        },
    )
}

/// GateResult → TransactionStatus mapping with the reference denied-message
/// wording (`Authorization denied: missing required scope '<scope>'`).
fn transaction_status_from_gate(
    result: &crate::copilot::GateResult,
    required_scope: &str,
) -> types::TransactionStatus {
    if !result.submitted {
        return types::TransactionStatus {
            success: false,
            aggregate_version: 0,
            error_details: Some(format!(
                "Authorization denied: missing required scope {required_scope:?}"
            )),
        };
    }
    let status = result.status.as_ref().expect("submitted carries status");
    types::TransactionStatus {
        success: status.success,
        aggregate_version: status.aggregate_version,
        error_details: status.error_details.clone(),
    }
}

/// GateResult → ReconciliationStatus; reconciled_at is ALWAYS returned
/// regardless of outcome (Requirement 8.7).
fn reconciliation_status_from_gate(
    result: &crate::copilot::GateResult,
) -> types::ReconciliationStatus {
    let success = match &result.status {
        Some(status) => status.success && result.submitted,
        None => false,
    };
    types::ReconciliationStatus {
        success,
        reconciled_at: render::format_utc_isoformat(chrono::Utc::now()),
    }
}

/// `BAD_USER_INPUT` validation error with the verbatim reference message:
/// `"{field} must be non-negative, got {value}"` (Requirement 5.2).
fn validation_error(field: &str, value: i32) -> async_graphql::Error {
    async_graphql::Error::new(format!("{field} must be non-negative, got {value}")).extend_with(
        |_, extensions| {
            extensions.set("code", "BAD_USER_INPUT");
        },
    )
}

/// Build the perimeter schema. SDL is pinned by `tests::sdl_matches_golden`.
pub fn build_schema() -> Schema<RootQuery, RootMutation, EmptySubscription> {
    Schema::build(RootQuery, RootMutation, EmptySubscription).finish()
}

/// Fetch the shared DB registry from request data; internal error when the
/// process runs perimeter-only (tests) — never a silent degradation.
fn required_registry(ctx: &Context<'_>) -> Result<std::sync::Arc<db::DbRegistry>> {
    ctx.data::<std::sync::Arc<db::DbRegistry>>()
        .cloned()
        .map_err(|_| internal_error())
}

/// Fetch the resolved TenantContext (guaranteed present post-guard).
fn required_tenant(ctx: &Context<'_>) -> Result<TenantContext> {
    ctx.data::<PerimeterContext>()?
        .tenant_context
        .clone()
        .ok_or_else(internal_error)
}

fn persistence_error(e: PersistenceError) -> async_graphql::Error {
    tracing::error!(error = %e, "persistence failure");
    async_graphql::Error::new(e.to_string()).extend_with(
        |_, extensions: &mut async_graphql::ErrorExtensionValues| {
            extensions.set("code", "INTERNAL");
        },
    )
}

fn internal_error() -> async_graphql::Error {
    async_graphql::Error::new("internal server error").extend_with(
        |_, extensions: &mut async_graphql::ErrorExtensionValues| {
            extensions.set("code", "INTERNAL");
        },
    )
}

fn pe_storage(e: sea_orm::DbErr) -> PersistenceError {
    PersistenceError::Storage(e.to_string())
}

fn pe_decimal(e: rust_decimal::Error) -> PersistenceError {
    PersistenceError::Storage(format!("decimal decode: {e}"))
}
