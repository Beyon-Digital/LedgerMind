//! Field guards: the authorization perimeter of `POST /graphql`.
//!
//! # The chain, and why its order is a contract
//!
//! Requirement 6.9 fixes the composition as `TenantCtx.and(Scope::new(..))`,
//! evaluated left to right, because the Legacy service applied
//! `permission_classes=[TenantContextRequired, ScopeRequired(...)]` in that
//! order and Strawberry evaluates them in order. Three consequences are frozen
//! by that ordering, and each is a separate requirement:
//!
//! - an absent context yields `UNAUTHENTICATED` and the scope guard **is never
//!   reached** (Requirement 6.10);
//! - a `tenantId` mismatch yields `FORBIDDEN` **before** the scope guard runs,
//!   so a caller who is both pointed at the wrong tenant *and* missing the scope
//!   is told about the tenant (Requirement 6.11);
//! - a missing scope yields `FORBIDDEN` and the resolver body never runs
//!   (Requirement 6.12).
//!
//! Only the third of those is about scopes at all, which is why the precedence
//! cannot be recovered by reading either guard alone. [`chain_verdict`] states it
//! in one place as a pure function, and [`guard_chain`] is the only constructor
//! of the composition — so the wiring in task 4.5 cannot accidentally build
//! `Scope::new(..).and(TenantCtx)` and invert the codes.
//!
//! async-graphql's `And` combinator short-circuits on the left guard's error
//! (`self.0.check(ctx).await?`), which is exactly Strawberry's behaviour, so the
//! composition preserves both the codes and their precedence rather than merely
//! reproducing them.
//!
//! # Denial is a response body, never a status
//!
//! Requirement 6.8: every denial here becomes a `200 OK` GraphQL response whose
//! `errors[].extensions.code` names the verdict. That is not incidental — it is
//! why [`crate::auth`] admits unauthenticated requests instead of answering
//! `401`. `apps/web` reads denials out of the response *body*, so a transport
//! status would be invisible to it. Guards return an [`async_graphql::Error`],
//! and an `Error` returned from a guard can only ever surface in `errors`.
//!
//! # `tenantId` is compared as STRINGS
//!
//! The Legacy comparison was `str(tenant_id) != str(ctx.tenant_id)`, and this
//! port keeps it byte-exact rather than parsing both sides as UUIDs. The
//! difference is observable: `0001` and `1` are distinct strings, and an
//! upper-case UUID is a distinct string from its lower-case spelling, whereas a
//! UUID parse would equate the latter pair and reject the former outright. A
//! parse would therefore both *grant* access the Legacy service denied and
//! *deny* access it granted, so it would break the frozen contract in both
//! directions.
//!
//! # Copilot fields carry `TenantCtx` alone
//!
//! Requirement 6.15: copilot fields are guarded by `TenantCtx` only, matching
//! Legacy `permission_classes=[TenantContextRequired]`, and their scope
//! enforcement happens *inside* the `CommandGate` when a copilot action reaches
//! the ledger. Guarding them with a `Scope` here would deny at the perimeter
//! callers the Legacy service admitted — an advisory suggestion is readable
//! without `ledger:write`; only *accepting* it writes. [`COPILOT_FIELDS`] names
//! them, and a test holds them disjoint from [`REQUIRED_SCOPES`].

use async_graphql::{Context, Error, ErrorExtensions, Guard, GuardExt, Value};
use finops_core::TenantContext;

/// The `extensions.code` for a request that established no tenant context.
pub const UNAUTHENTICATED: &str = "UNAUTHENTICATED";

/// The `extensions.code` for a request denied on tenancy or on scope.
///
/// One code for two distinct denials, deliberately: the Legacy service emitted
/// `FORBIDDEN` for both, and splitting them would leak which of the two checks
/// failed to a caller who is authenticated but not authorized.
pub const FORBIDDEN: &str = "FORBIDDEN";

/// The `extensions.code` for a request rejected on its own arguments.
///
/// The third and last of the frozen codes (Requirement 2.6), and the only one no
/// guard ever emits: it belongs to resolver *input validation* — currently
/// `resolve_transaction_ledger`'s negative-pagination rejection (Requirement
/// 6.17). It lives beside the two denial codes because the three form one closed
/// set that `apps/web` switches on, so a reader looking for "which codes can
/// cross this boundary" finds all three in one place. It is a bare `const`
/// rather than a [`Denial`] variant precisely because it is not a denial.
pub const BAD_USER_INPUT: &str = "BAD_USER_INPUT";

/// The extension key every denial sets.
pub const CODE_KEY: &str = "code";

/// The frozen argument name [`TenantCtx`] reads, in the client-facing spelling.
///
/// `tenantId`, not `tenant_id`: guards read the *field's* arguments off the
/// query AST, which carries the camelCase names the SDL declares.
pub const TENANT_ID_ARG: &str = "tenantId";

/// Message for an absent tenant context, ported verbatim from the Legacy guard.
pub const MISSING_CONTEXT_MESSAGE: &str = "Missing authorization: no tenant context was resolved";

/// Message for a `tenantId` that does not match the context, ported verbatim.
pub const TENANT_MISMATCH_MESSAGE: &str =
    "Authorization failure: tenantId does not match the authenticated tenant context";

/// Message for a required scope the context does not hold, ported verbatim.
pub const MISSING_SCOPE_MESSAGE: &str = "Authorization failure: required scope is not granted";

/// Per-operation required scopes, keyed by the **frozen** operation names.
///
/// Requirement 6.13. A slice of pairs rather than a map because the table is
/// five entries long, is read at most once per field resolution, and — as a
/// `const` — is guaranteed to carry no allocation and no lazy initialization.
/// The keys are the SDL field names exactly as `apps/api/corpus/schema.graphql`
/// declares them; they are the contract, so they are written out rather than
/// derived from a Rust identifier by a case conversion that could drift.
///
/// Absence from this table is not permission: an operation not listed here is
/// simply not scope-guarded (the copilot fields, Requirement 6.15), and
/// [`required_scopes`] reports that absence as `None` rather than as an empty
/// requirement, so a mistyped key cannot silently become "no scope needed".
pub const REQUIRED_SCOPES: &[(&str, &[&str])] = &[
    ("getAccountBalances", &["ledger:read"]),
    ("getTransactionLedger", &["ledger:read"]),
    ("getPrivateDocumentUrl", &["ledger:read"]),
    ("bookManualJournalEntry", &["ledger:write"]),
    ("overrideAiReconciliation", &["invoice:approve"]),
];

/// The frozen copilot operation names, which carry [`TenantCtx`] **alone**.
///
/// Requirement 6.15. Named here so that "the copilot fields are not
/// scope-guarded" is a checkable claim rather than a property of whichever
/// `.guard(..)` attributes task 4.5 happens to write: a test asserts this list
/// and [`REQUIRED_SCOPES`] share no key.
pub const COPILOT_FIELDS: &[&str] = &[
    "copilotSuggestions",
    "copilotChatSession",
    "copilotAutomations",
    "copilotSuggest",
    "copilotAcceptSuggestion",
    "copilotProposeReconciliation",
    "copilotAcceptReconciliation",
    "copilotRejectReconciliation",
    "copilotChat",
    "copilotCreateAutomation",
];

/// Returns the scopes `operation` requires, or `None` when it is not listed.
///
/// `None` means "no entry in the frozen table", which is a different statement
/// from `Some(&[])` ("listed, requiring nothing"). Keeping them distinct is what
/// makes a typo in a wiring call site a visible `None` instead of an accidental
/// grant.
#[must_use]
pub fn required_scopes(operation: &str) -> Option<&'static [&'static str]> {
    REQUIRED_SCOPES
        .iter()
        .find(|(name, _)| *name == operation)
        .map(|(_, scopes)| *scopes)
}

/// A denial verdict: what was refused, and under which code.
///
/// Three variants for two codes, because the *precedence* is between the two
/// `FORBIDDEN` cases (Requirement 6.11) and cannot be expressed if they are the
/// same value. The codes a client sees still collapse to two — see [`FORBIDDEN`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Denial {
    /// No tenant context was resolved for this request (Requirement 6.10).
    Unauthenticated,
    /// The `tenantId` argument names a different tenant (Requirement 6.11).
    TenantMismatch,
    /// A required scope is absent from the context (Requirement 6.12).
    MissingScope,
}

impl Denial {
    /// The `extensions.code` this denial carries.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Unauthenticated => UNAUTHENTICATED,
            Self::TenantMismatch | Self::MissingScope => FORBIDDEN,
        }
    }

    /// The message this denial carries, as the Legacy service worded it.
    #[must_use]
    pub const fn message(self) -> &'static str {
        match self {
            Self::Unauthenticated => MISSING_CONTEXT_MESSAGE,
            Self::TenantMismatch => TENANT_MISMATCH_MESSAGE,
            Self::MissingScope => MISSING_SCOPE_MESSAGE,
        }
    }
}

impl From<Denial> for Error {
    /// Renders the denial as the GraphQL error the client receives.
    ///
    /// Every denial goes through this conversion, so there is exactly one place
    /// that can fail to set `extensions.code` — and no guard constructs an
    /// `Error` by hand.
    fn from(denial: Denial) -> Self {
        Error::new(denial.message())
            .extend_with(|_, extensions| extensions.set(CODE_KEY, denial.code()))
    }
}

/// The [`TenantCtx`] verdict, as a pure function of what it inspects.
///
/// Split out from the [`Guard`] impl so the precedence can be tested — and
/// property-tested in task 4.4 — without a schema, an executor, or a request.
///
/// A `tenant_id_argument` of `None` **passes**: the Legacy guard compared only
/// when the argument was present (`if tenant_id is not None`), and the guard is
/// also applied to fields that take no `tenantId`. The tenancy of those fields
/// is established by the context itself, which this function has already
/// required to exist.
pub fn tenant_ctx_verdict(
    context: Option<&TenantContext>,
    tenant_id_argument: Option<&str>,
) -> Result<(), Denial> {
    let Some(context) = context else {
        return Err(Denial::Unauthenticated);
    };

    match tenant_id_argument {
        // Compared as strings, byte for byte. See the module note.
        Some(argument) if argument != context.tenant_id => Err(Denial::TenantMismatch),
        _ => Ok(()),
    }
}

/// The [`Scope`] verdict, as a pure function of what it inspects.
///
/// Reports `Unauthenticated` on an absent context rather than assuming
/// [`TenantCtx`] ran first. In the frozen chain that branch is unreachable, but
/// a guard that inferred authentication from its position would grant access the
/// moment someone applied `Scope` on its own — deny-by-default (Requirement
/// 6.14) has to hold for each guard independently.
///
/// Requires **every** listed scope, not any of them: the Legacy check was
/// `all(scope in granted for scope in required)`.
pub fn scope_verdict(context: Option<&TenantContext>, required: &[&str]) -> Result<(), Denial> {
    let Some(context) = context else {
        return Err(Denial::Unauthenticated);
    };

    if required.iter().all(|required| context.has_scope(required)) {
        Ok(())
    } else {
        Err(Denial::MissingScope)
    }
}

/// The verdict of the whole `TenantCtx.and(Scope::new(..))` chain.
///
/// The single statement of Requirement 6.9's precedence: the left guard's
/// denial wins, so `Unauthenticated` precedes both `FORBIDDEN`s and
/// `TenantMismatch` precedes `MissingScope` when both hold. This mirrors
/// async-graphql's `And` short-circuit, which is why property S4 (task 4.4) can
/// check the composed behaviour against this function.
pub fn chain_verdict(
    context: Option<&TenantContext>,
    tenant_id_argument: Option<&str>,
    required: &[&str],
) -> Result<(), Denial> {
    tenant_ctx_verdict(context, tenant_id_argument)?;
    scope_verdict(context, required)
}

/// Requires a resolved tenant context whose tenant matches the field's argument.
///
/// A unit struct because the guard holds no configuration: every field applies
/// the same check. What varies per field is the *argument* it reads, and that
/// comes from the resolution context.
#[derive(Debug, Clone, Copy, Default)]
pub struct TenantCtx;

impl Guard for TenantCtx {
    async fn check(&self, ctx: &Context<'_>) -> async_graphql::Result<()> {
        let argument = tenant_id_argument(ctx)?;
        tenant_ctx_verdict(tenant_context(ctx), argument.as_deref()).map_err(Error::from)
    }
}

/// Requires every scope in a fixed, statically declared set.
///
/// The scopes are `&'static [&'static str]` borrowed from [`REQUIRED_SCOPES`],
/// so the guard allocates nothing and — more usefully — cannot be constructed
/// with a scope set computed per request, which is what keeps the frozen table
/// the single source of truth.
#[derive(Debug, Clone, Copy)]
pub struct Scope(&'static [&'static str]);

impl Scope {
    /// Builds a guard requiring all of `required`.
    #[must_use]
    pub const fn new(required: &'static [&'static str]) -> Self {
        Self(required)
    }

    /// Builds the guard for a frozen operation, or `None` if it is not listed.
    ///
    /// The lookup keeps the operation name — the contract — at the call site,
    /// rather than the scope strings, so a field cannot come to require a scope
    /// the frozen table does not record for it.
    #[must_use]
    pub fn for_operation(operation: &str) -> Option<Self> {
        required_scopes(operation).map(Self::new)
    }

    /// The scopes this guard requires.
    #[must_use]
    pub const fn required(&self) -> &'static [&'static str] {
        self.0
    }
}

impl Guard for Scope {
    async fn check(&self, ctx: &Context<'_>) -> async_graphql::Result<()> {
        scope_verdict(tenant_context(ctx), self.0).map_err(Error::from)
    }
}

/// Builds the frozen chain `TenantCtx.and(Scope::new(required))`.
///
/// The **only** constructor of the composition, and the return type is opaque
/// on purpose: async-graphql does not export the `And` combinator, and keeping
/// it unnameable means a call site cannot destructure the pair, reorder the
/// operands, and silently invert `UNAUTHENTICATED` and `FORBIDDEN`. Callers get
/// something they can only pass to `#[graphql(guard = ..)]`.
#[must_use]
pub fn guard_chain(required: &'static [&'static str]) -> impl Guard + Send + Sync + use<> {
    TenantCtx.and(Scope::new(required))
}

/// Builds the chain for a frozen operation, or `None` if it is not scope-guarded.
///
/// `None` for a copilot field is the correct answer, not a failure: those fields
/// carry [`TenantCtx`] alone (Requirement 6.15).
#[must_use]
pub fn operation_guard(operation: &str) -> Option<impl Guard + Send + Sync + use<>> {
    required_scopes(operation).map(guard_chain)
}

/// Reads the `Option<TenantContext>` the authentication layer resolved.
///
/// Two layers of absence collapse to one: `data_opt` returns `None` when the
/// executor was handed no context data at all, and the datum itself is an
/// `Option` that is `None` for an unauthenticated request. Both mean "no
/// context", and both must deny, so flattening them here means no guard can
/// treat a wiring omission as permission.
///
/// Visible to the rest of the crate because the resolver bodies need the *same*
/// context the guards judged, read the *same* way. A resolver that reached for
/// `ctx.data` itself could pick up a different datum — or unwrap the `Option`
/// and panic on the unauthenticated case the guards are supposed to have
/// excluded — so there is deliberately one reader.
pub(crate) fn tenant_context<'ctx>(ctx: &Context<'ctx>) -> Option<&'ctx TenantContext> {
    ctx.data_opt::<Option<TenantContext>>()?.as_ref()
}

/// Reads the field's `tenantId` argument, resolving variables.
///
/// Reads the *field's* arguments rather than a typed resolver parameter because
/// a guard runs before the resolver and has no signature to draw on.
/// `arguments()` substitutes query variables, so `tenantId: $tenant` is
/// compared by value exactly as an inline literal is.
///
/// An unresolvable argument list denies with [`Denial::TenantMismatch`]: it is
/// unreachable in practice (variable coercion fails validation, before
/// execution), but the alternative — treating an unreadable argument as an
/// absent one — would *grant* on a case we cannot evaluate, and deny-by-default
/// (Requirement 6.14) forbids that.
fn tenant_id_argument(ctx: &Context<'_>) -> Result<Option<String>, Denial> {
    let arguments = ctx
        .field()
        .arguments()
        .map_err(|_| Denial::TenantMismatch)?;

    Ok(arguments
        .iter()
        .find(|(name, _)| name.as_str() == TENANT_ID_ARG)
        .and_then(|(_, value)| argument_as_string(value)))
}

/// Renders an argument value the way the Legacy `str(tenant_id)` did.
///
/// `null` yields `None` — an explicit null is an absent argument for comparison
/// purposes, matching Python's `tenant_id is not None` gate. A list or an object
/// cannot reach an `ID!` argument without failing validation first, so those
/// yield `None` too rather than a fabricated spelling.
fn argument_as_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        // `ID` accepts an integer literal, which Python stringified.
        Value::Number(number) => Some(number.to_string()),
        Value::Boolean(flag) => Some(flag.to_string()),
        Value::Enum(name) => Some(name.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context(tenant_id: &str, scopes: &[&str]) -> TenantContext {
        TenantContext {
            user_id: "user-1".to_owned(),
            tenant_id: tenant_id.to_owned(),
            schema_name: "tenant_a".to_owned(),
            scopes: scopes.iter().map(|scope| (*scope).to_owned()).collect(),
        }
    }

    /// Requirement 6.13, spelled out independently of the table so that editing
    /// the table cannot edit its own expectation.
    #[test]
    fn the_frozen_table_is_exactly_the_required_scopes() {
        assert_eq!(
            REQUIRED_SCOPES,
            &[
                ("getAccountBalances", &["ledger:read"][..]),
                ("getTransactionLedger", &["ledger:read"][..]),
                ("getPrivateDocumentUrl", &["ledger:read"][..]),
                ("bookManualJournalEntry", &["ledger:write"][..]),
                ("overrideAiReconciliation", &["invoice:approve"][..]),
            ][..]
        );
    }

    #[test]
    fn an_unlisted_operation_reports_absence_rather_than_an_empty_requirement() {
        assert_eq!(
            required_scopes("getAccountBalances"),
            Some(&["ledger:read"][..])
        );
        assert_eq!(required_scopes("getaccountbalances"), None);
        assert_eq!(required_scopes("getAccountBalance"), None);
        assert_eq!(required_scopes(""), None);
    }

    /// Requirement 6.15: guarding a copilot field with a scope would deny at the
    /// perimeter what the `CommandGate` is responsible for judging.
    #[test]
    fn no_copilot_field_is_scope_guarded() {
        for field in COPILOT_FIELDS {
            assert_eq!(
                required_scopes(field),
                None,
                "{field} must carry TenantCtx alone"
            );
            assert!(operation_guard(field).is_none(), "{field}");
        }
    }

    /// Requirement 6.10: no context denies before any scope is considered, and
    /// it denies even when the required set is empty.
    #[test]
    fn an_absent_context_is_unauthenticated_whatever_the_scopes_are() {
        assert_eq!(
            tenant_ctx_verdict(None, Some("tenant-a")),
            Err(Denial::Unauthenticated)
        );
        assert_eq!(scope_verdict(None, &[]), Err(Denial::Unauthenticated));
        assert_eq!(
            chain_verdict(None, Some("tenant-a"), &["ledger:read"]),
            Err(Denial::Unauthenticated)
        );
        assert_eq!(chain_verdict(None, None, &[]), Err(Denial::Unauthenticated));
    }

    /// Requirement 6.11, the ordering that matters most: both `FORBIDDEN`
    /// conditions hold, and the tenant one must be the one reported.
    #[test]
    fn a_tenant_mismatch_wins_over_a_missing_scope() {
        let context = context("tenant-a", &[]);

        assert_eq!(
            scope_verdict(Some(&context), &["ledger:read"]),
            Err(Denial::MissingScope),
            "the scope guard alone would report the scope"
        );
        assert_eq!(
            chain_verdict(Some(&context), Some("tenant-b"), &["ledger:read"]),
            Err(Denial::TenantMismatch),
            "the chain reports the tenant, because TenantCtx is evaluated first"
        );
    }

    /// The whole precedence table in one place: eight combinations of (context
    /// present, `tenantId` matches, scope held). Task 4.4 generalizes this as
    /// property S4.
    #[test]
    fn the_precedence_table_holds_for_every_combination() {
        let required = ["ledger:read"];
        let matching = "tenant-a";
        let other = "tenant-b";

        for (present, matches, holds, expected) in [
            (false, false, false, Err(Denial::Unauthenticated)),
            (false, false, true, Err(Denial::Unauthenticated)),
            (false, true, false, Err(Denial::Unauthenticated)),
            (false, true, true, Err(Denial::Unauthenticated)),
            (true, false, false, Err(Denial::TenantMismatch)),
            (true, false, true, Err(Denial::TenantMismatch)),
            (true, true, false, Err(Denial::MissingScope)),
            (true, true, true, Ok(())),
        ] {
            let held: &[&str] = if holds { &required } else { &[] };
            let resolved = context(matching, held);
            let argument = if matches { matching } else { other };

            assert_eq!(
                chain_verdict(present.then_some(&resolved), Some(argument), &required),
                expected,
                "present={present} matches={matches} holds={holds}"
            );
        }
    }

    /// Requirement 6.13, from the other direction: holding only the listed scope
    /// permits, and dropping it denies.
    #[test]
    fn each_frozen_entry_permits_on_its_scope_and_denies_without_it() {
        for (operation, required) in REQUIRED_SCOPES {
            let granted = context("tenant-a", required);
            assert_eq!(
                chain_verdict(Some(&granted), Some("tenant-a"), required),
                Ok(()),
                "{operation} must permit a caller holding exactly its scopes"
            );

            let denied = context("tenant-a", &[]);
            assert_eq!(
                chain_verdict(Some(&denied), Some("tenant-a"), required),
                Err(Denial::MissingScope),
                "{operation} must deny a caller holding none of its scopes"
            );
        }
    }

    /// An unrelated scope is not a substitute: deny-by-default (Requirement
    /// 6.14) means the *declared* scope is the only thing that grants.
    #[test]
    fn an_unrelated_scope_does_not_substitute_for_the_required_one() {
        let context = context("tenant-a", &["ledger:read", "reports:read"]);

        assert_eq!(
            scope_verdict(Some(&context), &["ledger:write"]),
            Err(Denial::MissingScope)
        );
        assert_eq!(
            scope_verdict(Some(&context), &["ledger:read", "ledger:write"]),
            Err(Denial::MissingScope),
            "every required scope must be held, not merely one of them"
        );
        assert_eq!(scope_verdict(Some(&context), &["ledger:read"]), Ok(()));
    }

    /// The comparison is `str != str`, and these two cases are exactly where a
    /// UUID parse would disagree — in opposite directions.
    #[test]
    fn tenant_ids_are_compared_as_strings_not_as_parsed_uuids() {
        let padded = context("0001", &[]);
        assert_eq!(
            tenant_ctx_verdict(Some(&padded), Some("1")),
            Err(Denial::TenantMismatch),
            "a numeric parse would have equated 0001 and 1"
        );

        let lower = context("2b1a9e4c-0000-4000-8000-000000000001", &[]);
        assert_eq!(
            tenant_ctx_verdict(Some(&lower), Some("2B1A9E4C-0000-4000-8000-000000000001")),
            Err(Denial::TenantMismatch),
            "a UUID parse would have equated the two spellings"
        );
        assert_eq!(
            tenant_ctx_verdict(Some(&lower), Some("2b1a9e4c-0000-4000-8000-000000000001")),
            Ok(())
        );
    }

    /// A field taking no `tenantId` is still guarded — by the requirement that a
    /// context exist at all.
    #[test]
    fn an_absent_tenant_id_argument_leaves_the_context_requirement_in_force() {
        let context = context("tenant-a", &[]);

        assert_eq!(tenant_ctx_verdict(Some(&context), None), Ok(()));
        assert_eq!(tenant_ctx_verdict(None, None), Err(Denial::Unauthenticated));
    }

    #[test]
    fn the_codes_are_the_two_frozen_strings() {
        assert_eq!(Denial::Unauthenticated.code(), "UNAUTHENTICATED");
        assert_eq!(Denial::TenantMismatch.code(), "FORBIDDEN");
        assert_eq!(
            Denial::MissingScope.code(),
            "FORBIDDEN",
            "the two authorization denials must be indistinguishable by code"
        );
    }

    /// Every denial must arrive with `extensions.code` set, because that is the
    /// only thing `apps/web` reads to classify it.
    #[test]
    fn every_denial_renders_as_an_error_carrying_its_code() {
        for denial in [
            Denial::Unauthenticated,
            Denial::TenantMismatch,
            Denial::MissingScope,
        ] {
            let error = Error::from(denial);

            assert_eq!(error.message, denial.message());
            assert_eq!(
                error
                    .extensions
                    .as_ref()
                    .and_then(|extensions| extensions.get(CODE_KEY)),
                Some(&Value::String(denial.code().to_owned())),
                "{denial:?}"
            );
        }
    }

    #[test]
    fn the_scope_guard_carries_the_frozen_scopes_it_was_built_from() {
        assert_eq!(
            Scope::for_operation("bookManualJournalEntry").map(|guard| guard.required()),
            Some(&["ledger:write"][..])
        );
        assert!(Scope::for_operation("copilotChat").is_none());
        assert_eq!(Scope::new(&["a", "b"]).required(), &["a", "b"]);
    }

    #[test]
    fn a_chain_exists_for_every_frozen_scope_guarded_operation() {
        for (operation, _) in REQUIRED_SCOPES {
            assert!(
                operation_guard(operation).is_some(),
                "{operation} must be guarded by the composed chain"
            );
        }
    }

    #[test]
    fn an_argument_is_rendered_the_way_python_stringified_it() {
        assert_eq!(
            argument_as_string(&Value::String("tenant-a".to_owned())),
            Some("tenant-a".to_owned())
        );
        assert_eq!(
            argument_as_string(&Value::Number(7.into())),
            Some("7".to_owned())
        );
        assert_eq!(argument_as_string(&Value::Null), None);
        assert_eq!(argument_as_string(&Value::List(Vec::new())), None);
    }
}
