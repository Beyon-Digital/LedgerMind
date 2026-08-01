//! The `RootQuery` halves: the perimeter reads and the copilot reads.
//!
//! # Two objects, because the guards differ
//!
//! Splitting the root into [`Query`] and [`CopilotQuery`] is not organizational
//! tidiness — it mirrors the Legacy `class RootQuery(Query, CopilotQuery)`
//! inheritance, and the two halves carry *different* authorization:
//!
//! - the three perimeter reads carry `guard_chain(required_scopes(..))`, i.e.
//!   `TenantCtx.and(Scope::new(..))`, because the Legacy fields declared
//!   `permission_classes=[TenantContextRequired, ScopeRequired(...)]`;
//! - the three copilot reads carry [`TenantCtx`] **alone** (Requirement 6.15),
//!   because the Legacy copilot fields declared
//!   `permission_classes=[TenantContextRequired]` and their scope enforcement
//!   happens inside the `CommandGate` when an action reaches the ledger.
//!
//! Keeping them in separate objects makes that asymmetry visible in the file
//! layout rather than something to be spotted by reading fifteen attributes.
//!
//! Every scope-guarded field looks its scopes up in [`required_scopes`] **by its
//! own frozen name** and `expect`s the answer. A field whose name is absent from
//! the frozen table is a mistake in this file, and it must fail loudly at schema
//! construction rather than quietly become an unguarded field.
//!
//! # Some bodies are pending, and they say so
//!
//! The two reads of Requirements 6.17–6.19 are implemented below. Requirement
//! 10.x (the document URL) lands in task 4.11 and the copilot engine in phase 5;
//! until then those bodies return [`pending`], a GraphQL error naming the
//! operation and the task. Nothing here fabricates a balance, an entry, or a URL
//! — see [`super::pending`] for why that is the only honest placeholder.
//!
//! # The reads: what the ordering of the body buys
//!
//! [`resolve_transaction_ledger`] performs its steps in one obligatory order,
//! and each step is ordered where it is because a requirement says so:
//!
//! 1. **validate `limit`/`offset`** — Requirement 6.17 demands `BAD_USER_INPUT`
//!    *before a connection is opened and before any read*. [`validate_pagination`]
//!    is a pure function called first, so the rejection cannot be reached by any
//!    path that has already touched the database. Property S11 (task 4.8) checks
//!    the stronger form of this — zero database statements issued — and it is
//!    only checkable because this step precedes step 2 as well: a negative
//!    argument is rejected even when there is no database *at all*.
//! 2. **require the registry** — Requirement 1.14: an absent `Registry` is a
//!    GraphQL error, never a panic. [`require_registry`] is the one place that
//!    decides, so no resolver holds an `unwrap` to reach for (task 4.15).
//! 3. **open exactly one `tenant_txn`** — both the count and the page are read
//!    inside it, so `totalCount` and `entries` describe one snapshot rather than
//!    two, and no other tenant's rows are visible at all.
//!
//! # Tenant isolation is row visibility, not a `WHERE` clause
//!
//! Neither read filters by tenant. There is no `tenant_id` column on
//! `chart_of_accounts` or `projected_ledger_entries` to filter by: the tenant's
//! rows are the *only* rows the transaction can see, because
//! [`finops_db::tenant_txn`] resolves the target from the Global Catalog and
//! installs a transaction-local search path before handing the handle back.
//! Ownership therefore follows from the connection rather than from a predicate a
//! future edit could drop.
//!
//! This is also why the `tenantId` **argument** is read by the guard and by
//! nothing else. The guard has already established that it equals
//! `ctx.tenant_id`; routing on the argument rather than on the resolved context
//! would move the routing authority to a client-supplied value, which is exactly
//! the thing `finops-db`'s target resolution refuses to do.
//!
//! # Deviation from design §7.5's parameter list
//!
//! The design sketched `resolve_account_balances(reg, cat, ctx)` and
//! `resolve_transaction_ledger(reg, cat, ctx, limit, offset)`. Both take
//! `(&AppState, &TenantContext, ..)` here instead, because a `&Registry`
//! parameter cannot express the case Requirement 1.13 puts on the default path:
//! the registry may be **absent**. With `reg: &Registry` the caller must unwrap
//! before calling, which either reintroduces a panic site per resolver or forces
//! the registry check *ahead of* the pagination validation — and the latter would
//! report the wrong error for a negative `limit` on a registry-less process,
//! breaking Requirement 6.17's "before opening a connection". Passing the state
//! keeps both obligations in one function, in the right order. Everything else
//! about the signatures — the names, the argument order, the return types — is as
//! designed.

use async_graphql::{Context, Error, ErrorExtensions, ID, Object, Result};
use finops_core::{Monetary, TenantContext};
use finops_db::{Registry, tenant_repository, tenant_txn};

use super::{
    guards::{BAD_USER_INPUT, CODE_KEY, Denial, TenantCtx, guard_chain, required_scopes},
    pending::pending,
    scalars::UuidScalar,
    types::{
        AccountBalance, AutomationDefinitionType, ChatSessionType, LedgerEntry, LedgerResult,
        SecureUrlResult, SuggestionType,
    },
};
use crate::app::AppState;

/// Task delivering the object-store port and the document lookup.
const DOCUMENT_URL_TASK: &str = "4.11";
/// Phase delivering the copilot engine the copilot fields resolve through.
const COPILOT_TASK: &str = "5";

/// The message an absent [`Registry`] produces, naming the degraded mode.
pub const REGISTRY_ABSENT_MESSAGE: &str =
    "Database access is unavailable: the server started without database configuration";

/// A validated, non-negative pagination request.
///
/// The `u64` fields are the whole point: once a [`Page`] exists, a negative
/// `limit` or `offset` is unrepresentable, so the repository call downstream
/// cannot be reached with one. Constructing it is the only way past
/// [`validate_pagination`], which is what makes "validated" a property of the
/// type rather than a claim about control flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page {
    /// The maximum number of entries to return.
    pub limit: u64,
    /// The number of leading entries to skip.
    pub offset: u64,
}

/// Rejects a negative `limit` or `offset` with `BAD_USER_INPUT`.
///
/// Pure, and called before anything else in [`resolve_transaction_ledger`]:
/// Requirement 6.17 requires the rejection to precede opening a connection and
/// performing any read, and a function that touches nothing cannot do either.
///
/// `limit` is checked before `offset`, matching the Legacy resolver's two
/// sequential `if` statements, so a request with both negative names `limit` —
/// the same argument the Legacy service named.
pub fn validate_pagination(limit: i32, offset: i32) -> Result<Page> {
    let limit = non_negative("limit", limit)?;
    let offset = non_negative("offset", offset)?;

    Ok(Page { limit, offset })
}

/// Converts one pagination argument, or reports it as bad user input.
fn non_negative(field: &str, value: i32) -> Result<u64> {
    u64::try_from(value).map_err(|_| pagination_error(field, value))
}

/// Builds the `BAD_USER_INPUT` error a negative pagination argument produces.
///
/// The message is the Legacy `_pagination_error` wording verbatim, down to the
/// comma, because the golden-corpus comparison (property P12) compares error
/// messages and not only codes.
fn pagination_error(field: &str, value: i32) -> Error {
    let message = format!("{field} must be non-negative, got {value}");

    Error::new(message).extend_with(|_, extensions| extensions.set(CODE_KEY, BAD_USER_INPUT))
}

/// Renders a persistence failure as a GraphQL error carrying **no** code.
///
/// The absence of `extensions.code` is deliberate and is the faithful port: the
/// Legacy resolvers let a database failure propagate as an unhandled exception,
/// and Strawberry rendered that as an error with no `code` extension. Inventing
/// a fourth code here would make the Rust response differ from the captured
/// Python one on exactly the paths P12 compares, and would enlarge the frozen
/// three-code set (Requirement 2.6) by a code no client knows how to read.
fn database_error(error: impl std::fmt::Display) -> Error {
    Error::new(error.to_string())
}

/// Borrows the assembled state the schema was built with.
///
/// An absent datum is a wiring defect rather than a client error — the only
/// constructor of the schema installs it — so this reports a plain server-side
/// error instead of panicking. A resolver that panicked would take the request's
/// task down rather than answering, and Requirement 1.14's posture is that the
/// process keeps running.
///
/// `pub(super)` because [`super::mutation`] resolves state through this same
/// function rather than through a copy of it: both roots then agree on what an
/// absent datum means, and there is one place to change if that answer changes.
pub(super) fn app_state<'ctx>(ctx: &Context<'ctx>) -> Result<&'ctx AppState> {
    ctx.data_opt::<AppState>()
        .ok_or_else(|| Error::new("Server misconfiguration: no application state is installed"))
}

/// Borrows the registry, or reports its documented absence (Requirement 1.14).
///
/// The single decision point for degraded mode across every DB-touching read.
/// Returning an `Error` rather than unwrapping is what makes "an absent registry
/// leaves the process running" structural: there is no panic site to audit.
fn require_registry(state: &AppState) -> Result<&Registry> {
    state
        .registry()
        .ok_or_else(|| Error::new(REGISTRY_ABSENT_MESSAGE))
}

/// Borrows the tenant context the guards already judged.
///
/// The `Denial::Unauthenticated` branch is unreachable behind the frozen guard
/// chain, and it is written anyway: a resolver that inferred authentication from
/// the presence of a guard attribute would grant access the moment someone
/// removed the attribute. Deny-by-default (Requirement 6.14) has to hold here
/// too, and it costs one line to make it hold.
///
/// Shared with [`super::mutation`] for the reason given on [`app_state`].
pub(super) fn require_tenant_context<'ctx>(ctx: &Context<'ctx>) -> Result<&'ctx TenantContext> {
    super::guards::tenant_context(ctx).ok_or_else(|| Error::from(Denial::Unauthenticated))
}

/// Returns every account balance visible to `tenant`, rendered exactly.
///
/// An empty `chart_of_accounts` yields an empty vector, never an error
/// (Requirement 6.18) — and it does so without a special case, because "no rows"
/// is simply what the repository returns.
///
/// Each `balance` crosses the boundary through [`Monetary::render`] (Requirements
/// 5.5, 2.4): the `NUMERIC(28,4)` column is read as an exact decimal, rescaled to
/// four fractional digits, and formatted. No value passes through a float, and
/// none is parsed back into a number after rendering.
pub async fn resolve_account_balances(
    state: &AppState,
    ctx: &TenantContext,
) -> Result<Vec<AccountBalance>> {
    let registry = require_registry(state)?;
    let transaction = tenant_txn(registry, &registry.global_catalog, ctx)
        .await
        .map_err(database_error)?;

    let rows = tenant_repository::list_chart_of_accounts(&transaction)
        .await
        .map_err(database_error)?;

    // A read commits nothing. Rolling back explicitly ends the transaction —
    // and reverts the `SET LOCAL` search path — at a point we chose, rather than
    // whenever the handle happens to be dropped.
    transaction.rollback().await.map_err(database_error)?;

    Ok(rows
        .into_iter()
        .map(|row| AccountBalance {
            account_id: ID::from(row.id.to_string()),
            account_number: row.account_number,
            account_name: row.account_name,
            balance: Monetary::from_db(row.current_balance).render(),
        })
        .collect())
}

/// Returns one stable, exact-decimal page of `tenant`'s ledger.
///
/// Rejects a negative `limit` or `offset` with `BAD_USER_INPUT` before opening a
/// connection and before any read (Requirement 6.17). Otherwise reads the full
/// count and the ordered page inside **one** tenant transaction, so `totalCount`
/// and `entries` describe the same snapshot.
///
/// `totalCount` counts every visible row rather than the returned page, and stays
/// accurate when `offset` is at or past the end — that case yields an empty
/// `entries` with an unchanged `totalCount` (Requirement 6.19), which is what
/// lets a client that has paged off the end learn how far back to go.
///
/// `debits` and `credits` are rendered by [`Monetary::render`] (Requirement 5.5).
pub async fn resolve_transaction_ledger(
    state: &AppState,
    ctx: &TenantContext,
    limit: i32,
    offset: i32,
) -> Result<LedgerResult> {
    // First, and before touching the state: see the module note on ordering.
    let page = validate_pagination(limit, offset)?;

    let registry = require_registry(state)?;
    let transaction = tenant_txn(registry, &registry.global_catalog, ctx)
        .await
        .map_err(database_error)?;

    let total_count = tenant_repository::count_projected_ledger_entries(&transaction)
        .await
        .map_err(database_error)?;
    let rows = tenant_repository::list_projected_ledger_entries_page(
        &transaction,
        page.limit,
        page.offset,
    )
    .await
    .map_err(database_error)?;

    transaction.rollback().await.map_err(database_error)?;

    Ok(LedgerResult {
        total_count: saturating_total(total_count),
        entries: rows.into_iter().map(ledger_entry).collect(),
    })
}

/// Renders one projection row as the frozen `LedgerEntry`.
///
/// Two field renderings are worth stating outright:
///
/// - `posted_at` is RFC 3339 with a colon in the offset and only the sub-second
///   digits it actually has, which is byte-identical to what Python's
///   `datetime.isoformat()` produced for the same `timestamptz` — including
///   emitting no fractional part at all when the value is whole-second.
/// - `description` is nullable in the database but `String!` in the frozen SDL,
///   so a null must become *something*. It becomes `""`, which is the convention
///   the Legacy codebase already applied to this very column in its grounding
///   renderer (`entry.description if entry.description is not None else ""`).
///   The Legacy *resolver* passed the null straight through and would have failed
///   its own non-null check; reproducing that would be reproducing a latent bug,
///   so this takes the neighbouring, deliberate answer instead.
fn ledger_entry(row: tenant_repository::ProjectedLedgerEntry) -> LedgerEntry {
    LedgerEntry {
        id: ID::from(row.id.to_string()),
        posted_at: row.posted_at.to_rfc3339(),
        description: row.description.unwrap_or_default(),
        debits: Monetary::from_db(row.debit_amount).render(),
        credits: Monetary::from_db(row.credit_amount).render(),
    }
}

/// Narrows a row count to the frozen `Int` field, saturating rather than wrapping.
///
/// `LedgerResult.totalCount` is `Int!`, i.e. signed 32-bit, while a count is a
/// `u64`. Saturating is the only option that cannot *understate* the count for
/// any reachable value: wrapping could report a negative total, and a truncating
/// cast could report a small one. A tenant holding more than two billion ledger
/// rows would be told `i32::MAX`, which is wrong but monotone and obviously so —
/// where `-3` would look like a computation the client should trust.
fn saturating_total(total: u64) -> i32 {
    i32::try_from(total).unwrap_or(i32::MAX)
}

// The perimeter `Query` fields, ported from the Legacy `Query` type.
#[derive(Debug, Clone, Copy, Default)]
pub struct Query;

// `tenant_id` is declared on every field for the frozen SDL and is read by the
// guard, which takes it off the query AST — never by a body, which routes on the
// resolved context instead (see the module note). The pending bodies additionally
// ignore their remaining arguments, hence the impl-wide allow.
#[Object]
#[allow(unused_variables)]
impl Query {
    // Returns the authorized tenant's chart-of-accounts balances.
    #[graphql(guard = guard_chain(
        required_scopes("getAccountBalances").expect("the frozen table lists getAccountBalances")
    ))]
    async fn get_account_balances(
        &self,
        ctx: &Context<'_>,
        tenant_id: ID,
    ) -> Result<Vec<AccountBalance>> {
        let state = app_state(ctx)?;
        let tenant = require_tenant_context(ctx)?;

        resolve_account_balances(state, tenant).await
    }

    // Returns one stable, exact-decimal page of the tenant's ledger.
    #[graphql(guard = guard_chain(
        required_scopes("getTransactionLedger").expect("the frozen table lists getTransactionLedger")
    ))]
    async fn get_transaction_ledger(
        &self,
        ctx: &Context<'_>,
        tenant_id: ID,
        limit: i32,
        offset: i32,
    ) -> Result<LedgerResult> {
        let state = app_state(ctx)?;
        let tenant = require_tenant_context(ctx)?;

        resolve_transaction_ledger(state, tenant, limit, offset).await
    }

    // Returns a short-lived authorized URL for an owned private document.
    #[graphql(guard = guard_chain(
        required_scopes("getPrivateDocumentUrl").expect("the frozen table lists getPrivateDocumentUrl")
    ))]
    async fn get_private_document_url(
        &self,
        tenant_id: ID,
        document_id: ID,
    ) -> Result<SecureUrlResult> {
        pending("getPrivateDocumentUrl", DOCUMENT_URL_TASK)
    }
}

// The copilot `Query` fields, ported from the Legacy `CopilotQuery` type.
#[derive(Debug, Clone, Copy, Default)]
pub struct CopilotQuery;

#[Object]
#[allow(unused_variables)]
impl CopilotQuery {
    // Returns every advisory suggestion resident in the acting tenant's scope.
    #[graphql(guard = TenantCtx)]
    async fn copilot_suggestions(&self, tenant_id: ID) -> Result<Vec<SuggestionType>> {
        pending("copilotSuggestions", COPILOT_TASK)
    }

    // Returns a chat session resident in the acting tenant's scope, or null.
    #[graphql(guard = TenantCtx)]
    async fn copilot_chat_session(
        &self,
        tenant_id: ID,
        session_id: UuidScalar,
    ) -> Result<Option<ChatSessionType>> {
        pending("copilotChatSession", COPILOT_TASK)
    }

    // Returns every automation definition resident in the acting tenant's scope.
    #[graphql(guard = TenantCtx)]
    async fn copilot_automations(&self, tenant_id: ID) -> Result<Vec<AutomationDefinitionType>> {
        pending("copilotAutomations", COPILOT_TASK)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use async_graphql::{Request, Response, Value};
    use chrono::DateTime;
    use finops_ledger::InProcessLedger;
    use rust_decimal::Decimal;
    use uuid::Uuid;

    use super::*;
    use crate::{
        graphql::{
            guards::{FORBIDDEN, UNAUTHENTICATED},
            schema::build_schema,
        },
        realtime::RealtimeHub,
        vault::StubStore,
    };

    const TENANT: &str = "2b1a9e4c-0000-4000-8000-000000000001";

    /// State in the documented degraded mode: **no registry** (Requirement
    /// 1.13). Every schema-level test below runs against it on purpose — a read
    /// that must be rejected before a connection is opened is best tested where
    /// no connection could possibly be opened.
    fn state() -> AppState {
        AppState::new(
            Arc::new(InProcessLedger::new()),
            Arc::new(RealtimeHub::new()),
            Arc::new(StubStore::new()),
        )
    }

    fn context(scopes: &[&str]) -> TenantContext {
        TenantContext {
            user_id: "user-1".to_owned(),
            tenant_id: TENANT.to_owned(),
            schema_name: "tenant_a".to_owned(),
            scopes: scopes.iter().map(|scope| (*scope).to_owned()).collect(),
        }
    }

    async fn run(query: &str, tenant: Option<TenantContext>) -> Response {
        build_schema(state())
            .execute(Request::new(query).data(tenant))
            .await
    }

    fn first_error(response: &Response) -> (String, Option<String>) {
        let error = response
            .errors
            .first()
            .unwrap_or_else(|| panic!("expected an error, got data: {:?}", response.data));
        let code = error
            .extensions
            .as_ref()
            .and_then(|extensions| extensions.get(CODE_KEY))
            .and_then(|value| match value {
                Value::String(code) => Some(code.clone()),
                _ => None,
            });

        (error.message.clone(), code)
    }

    fn ledger_query(limit: i32, offset: i32, tenant: &str) -> String {
        format!(
            "{{ getTransactionLedger(tenantId: \"{tenant}\", limit: {limit}, offset: {offset}) \
             {{ totalCount entries {{ id }} }} }}"
        )
    }

    fn entry_row(description: Option<&str>, debit: &str, credit: &str) -> ProjectedLedgerEntryRow {
        ProjectedLedgerEntryRow {
            id: Uuid::from_u128(9),
            source_event_id: Uuid::from_u128(10),
            journal_entry_id: Uuid::from_u128(11),
            account_id: Uuid::from_u128(12),
            debit_amount: debit.parse().expect("the test decimal parses"),
            credit_amount: credit.parse().expect("the test decimal parses"),
            description: description.map(str::to_owned),
            posted_at: DateTime::parse_from_rfc3339("2026-01-02T03:04:05+00:00")
                .expect("the test timestamp parses"),
        }
    }

    type ProjectedLedgerEntryRow = tenant_repository::ProjectedLedgerEntry;

    // -----------------------------------------------------------------------
    // Requirement 6.17: the validation, and where it sits.
    // -----------------------------------------------------------------------

    #[test]
    fn a_non_negative_pair_validates_to_itself() {
        assert_eq!(
            validate_pagination(0, 0).ok(),
            Some(Page {
                limit: 0,
                offset: 0
            })
        );
        assert_eq!(
            validate_pagination(25, 100).ok(),
            Some(Page {
                limit: 25,
                offset: 100
            })
        );
        assert_eq!(
            validate_pagination(i32::MAX, i32::MAX).ok(),
            Some(Page {
                limit: u64::from(i32::MAX.unsigned_abs()),
                offset: u64::from(i32::MAX.unsigned_abs()),
            })
        );
    }

    #[test]
    fn a_negative_argument_is_bad_user_input_worded_as_legacy_worded_it() {
        for (limit, offset, expected) in [
            (-1, 0, "limit must be non-negative, got -1"),
            (0, -1, "offset must be non-negative, got -1"),
            (i32::MIN, 0, "limit must be non-negative, got -2147483648"),
            (0, i32::MIN, "offset must be non-negative, got -2147483648"),
        ] {
            let error = validate_pagination(limit, offset)
                .expect_err("a negative argument must be rejected");

            assert_eq!(error.message, expected);
            assert_eq!(
                error
                    .extensions
                    .as_ref()
                    .and_then(|extensions| extensions.get(CODE_KEY)),
                Some(&Value::String(BAD_USER_INPUT.to_owned())),
                "limit={limit} offset={offset}"
            );
        }
    }

    /// The Legacy resolver tested `limit` first, so a doubly-negative request
    /// names `limit`. Reversing this would change the message a client sees.
    #[test]
    fn a_doubly_negative_request_names_limit_first() {
        let error = validate_pagination(-5, -9).expect_err("both arguments are negative");

        assert_eq!(error.message, "limit must be non-negative, got -5");
    }

    /// The heart of Requirement 6.17, and the reason the state is registry-less:
    /// a negative argument is rejected on a process with **no database at all**,
    /// while the same query with a valid argument gets as far as needing one. The
    /// contrast is what shows the validation precedes connection acquisition
    /// rather than merely appearing before it in the source.
    #[tokio::test]
    async fn a_negative_argument_is_rejected_before_any_connection_is_needed() {
        let authorized = Some(context(&["ledger:read"]));

        let rejected = run(&ledger_query(-1, 0, TENANT), authorized.clone()).await;
        assert_eq!(
            first_error(&rejected),
            (
                "limit must be non-negative, got -1".to_owned(),
                Some(BAD_USER_INPUT.to_owned())
            )
        );

        // Same query, same registry-less process, non-negative arguments: now the
        // database is genuinely required, and its absence is what is reported.
        let needed_a_database = run(&ledger_query(10, 0, TENANT), authorized).await;
        assert_eq!(
            first_error(&needed_a_database),
            (REGISTRY_ABSENT_MESSAGE.to_owned(), None),
            "a valid page must reach the point of needing a connection"
        );
    }

    /// The guards still come first (Requirement 6.9): a caller pointed at the
    /// wrong tenant, or carrying no context, is denied before their arguments are
    /// even looked at — so a bad `limit` cannot leak `BAD_USER_INPUT` to someone
    /// who was not authorized to ask the question.
    #[tokio::test]
    async fn the_guards_outrank_the_argument_validation() {
        let mismatched = run(
            &ledger_query(-1, -1, "some-other-tenant"),
            Some(context(&["ledger:read"])),
        )
        .await;
        assert_eq!(first_error(&mismatched).1, Some(FORBIDDEN.to_owned()));

        let unscoped = run(&ledger_query(-1, -1, TENANT), Some(context(&[]))).await;
        assert_eq!(first_error(&unscoped).1, Some(FORBIDDEN.to_owned()));

        let anonymous = run(&ledger_query(-1, -1, TENANT), None).await;
        assert_eq!(first_error(&anonymous).1, Some(UNAUTHENTICATED.to_owned()));
    }

    // -----------------------------------------------------------------------
    // Requirement 1.14: an absent registry is an error, never a panic.
    // -----------------------------------------------------------------------

    #[test]
    fn an_absent_registry_is_reported_rather_than_unwrapped() {
        let error = match require_registry(&state()) {
            Ok(_) => panic!("the degraded state has no registry"),
            Err(error) => error,
        };

        assert_eq!(error.message, REGISTRY_ABSENT_MESSAGE);
        assert!(
            error.extensions.is_none(),
            "a server-side failure carries none of the three frozen codes"
        );
    }

    #[tokio::test]
    async fn both_reads_degrade_to_an_error_and_leave_the_process_running() {
        let authorized = Some(context(&["ledger:read"]));

        let balances = run(
            &format!("{{ getAccountBalances(tenantId: \"{TENANT}\") {{ balance }} }}"),
            authorized.clone(),
        )
        .await;
        assert_eq!(
            first_error(&balances),
            (REGISTRY_ABSENT_MESSAGE.to_owned(), None)
        );

        let ledger = run(&ledger_query(1, 0, TENANT), authorized).await;
        assert_eq!(
            first_error(&ledger),
            (REGISTRY_ABSENT_MESSAGE.to_owned(), None)
        );
    }

    // -----------------------------------------------------------------------
    // Requirement 5.5 and 6.19: how a row becomes a frozen field.
    // -----------------------------------------------------------------------

    #[test]
    fn monetary_columns_cross_the_boundary_with_four_fractional_digits() {
        let entry = ledger_entry(entry_row(Some("Invoice 12"), "1200", "0"));

        assert_eq!(entry.debits, "1200.0000");
        assert_eq!(entry.credits, "0.0000");
        assert_eq!(entry.description, "Invoice 12");
    }

    #[test]
    fn a_negative_amount_renders_the_way_legacy_format_money_rendered_it() {
        let entry = ledger_entry(entry_row(None, "-318204.1", "0.0001"));

        assert_eq!(entry.debits, "-318204.1000");
        assert_eq!(entry.credits, "0.0001");
    }

    /// `description` is nullable in the database and `String!` in the frozen SDL.
    /// A null becomes `""` — the convention the Legacy grounding renderer already
    /// applied to this same column.
    #[test]
    fn a_null_description_becomes_the_empty_string_rather_than_a_null_violation() {
        assert_eq!(ledger_entry(entry_row(None, "0", "0")).description, "");
    }

    /// The rendering Python's `datetime.isoformat()` produced: a colon in the
    /// offset, and no fractional part when the value is whole-second.
    #[test]
    fn posted_at_renders_as_python_isoformat_did() {
        let whole_second = ledger_entry(entry_row(None, "0", "0"));
        assert_eq!(whole_second.posted_at, "2026-01-02T03:04:05+00:00");

        let mut row = entry_row(None, "0", "0");
        row.posted_at = DateTime::parse_from_rfc3339("2026-01-02T03:04:05.123456+05:30")
            .expect("the offset timestamp parses");
        assert_eq!(
            ledger_entry(row).posted_at,
            "2026-01-02T03:04:05.123456+05:30"
        );
    }

    #[test]
    fn the_row_identifier_crosses_as_its_own_uuid_spelling() {
        let entry = ledger_entry(entry_row(None, "0", "0"));

        assert_eq!(entry.id.as_str(), Uuid::from_u128(9).to_string());
    }

    /// `totalCount` is a signed 32-bit field and a count is not. Saturating
    /// cannot understate; wrapping or truncating could, and a negative total
    /// would look like an answer rather than an overflow.
    #[test]
    fn a_count_beyond_the_frozen_int_saturates_rather_than_wrapping() {
        assert_eq!(saturating_total(0), 0);
        assert_eq!(saturating_total(41), 41);
        assert_eq!(saturating_total(i32::MAX.unsigned_abs().into()), i32::MAX);
        assert_eq!(
            saturating_total(u64::from(i32::MAX.unsigned_abs()) + 1),
            i32::MAX
        );
        assert_eq!(saturating_total(u64::MAX), i32::MAX);
    }

    #[test]
    fn a_read_row_keeps_its_exact_decimal_all_the_way_to_the_string() {
        // The scale-4 rescale is the only transformation; no float appears.
        let row = ProjectedLedgerEntryRow {
            debit_amount: Decimal::new(1_234_500, 4),
            ..entry_row(None, "0", "0")
        };

        assert_eq!(ledger_entry(row).debits, "123.4500");
    }
}
