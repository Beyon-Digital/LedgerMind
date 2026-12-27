//! Wire-free domain types for the authorization kernel.
//!
//! [`ResolvedExecutionContext`] is the trust-boundary type of the whole
//! module (contracts/v1/authorization-claims.md): it is produced ONLY by
//! `resolve::resolve_context` from catalog state — fields are private so
//! domain code cannot construct it from arbitrary strings, and the transport
//! never submits schema names, DSNs, owner ids, or asserted roles.

use chrono::{DateTime, Utc};
use uuid::Uuid;

/// Entrypoint channel a context was resolved for (§6.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestChannel {
    Rest,
    Graphql,
    Local,
    Mcp,
    Worker,
}

impl RequestChannel {
    pub fn as_str(&self) -> &'static str {
        match self {
            RequestChannel::Rest => "REST",
            RequestChannel::Graphql => "GRAPHQL",
            RequestChannel::Local => "LOCAL",
            RequestChannel::Mcp => "MCP",
            RequestChannel::Worker => "WORKER",
        }
    }

    fn parse(s: &str) -> Option<RequestChannel> {
        match s {
            "REST" => Some(RequestChannel::Rest),
            "GRAPHQL" => Some(RequestChannel::Graphql),
            "LOCAL" => Some(RequestChannel::Local),
            "MCP" => Some(RequestChannel::Mcp),
            "WORKER" => Some(RequestChannel::Worker),
            _ => None,
        }
    }
}

/// Canonical acting principal — a catalog user or a service principal
/// (§5.1). Adapters translate each entrypoint's authenticated identity into
/// this; the kernel never sees transport-specific identity shapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Principal {
    User(Uuid),
    ServicePrincipal(Uuid),
}

impl Principal {
    /// Storage form used by `entity_memberships` subject columns and
    /// `authorization_claims.principal_kind`.
    pub fn kind_str(&self) -> &'static str {
        match self {
            Principal::User(_) => "USER",
            Principal::ServicePrincipal(_) => "SERVICE_PRINCIPAL",
        }
    }

    pub fn id(&self) -> Uuid {
        match self {
            Principal::User(id) | Principal::ServicePrincipal(id) => *id,
        }
    }

    pub fn parse(kind: &str, id: Uuid) -> Option<Principal> {
        match kind {
            "USER" => Some(Principal::User(id)),
            "SERVICE_PRINCIPAL" => Some(Principal::ServicePrincipal(id)),
            _ => None,
        }
    }
}

/// Trusted routing target derived from the catalog `tenants` row alone —
/// never from client-supplied schema names or DSNs (FIN-001). This is the
/// routing fact; `resolve::open_routing_target` turns it into the
/// `db::routing::Target` the data plane consumes.
#[derive(Debug, Clone, PartialEq)]
pub enum ResolvedRoute {
    /// Shared tenant pool — routing is the catalog-stored schema name
    /// (already through `identifiers::assert_safe_schema_name`).
    PoolSchema(String),
    /// ENTERPRISE_SILO — dedicated connection string held server-side.
    SiloDsn(String),
}

/// Trusted execution context for one request (§6.1).
///
/// Carries the canonical principal, tenant/entity binding, selected book
/// scope, trusted routing target, correlation/causation ids, the
/// authorization revision observed at resolve, and the request channel.
/// Constructed only by [`super::resolve::resolve_context`]; private fields +
/// accessors make fabricated contexts unrepresentable in type.
#[derive(Debug, Clone)]
pub struct ResolvedExecutionContext {
    principal: Principal,
    tenant_id: Uuid,
    entity_id: Uuid,
    organization_id: Uuid,
    membership_id: Uuid,
    role: String,
    scopes: Vec<String>,
    capabilities: Vec<String>,
    book_id: Option<Uuid>,
    route: ResolvedRoute,
    correlation_id: Option<String>,
    causation_id: Option<String>,
    authorization_version: i32,
    channel: RequestChannel,
}

impl ResolvedExecutionContext {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        principal: Principal,
        tenant_id: Uuid,
        entity_id: Uuid,
        organization_id: Uuid,
        membership_id: Uuid,
        role: String,
        scopes: Vec<String>,
        capabilities: Vec<String>,
        book_id: Option<Uuid>,
        route: ResolvedRoute,
        correlation_id: Option<String>,
        causation_id: Option<String>,
        authorization_version: i32,
        channel: RequestChannel,
    ) -> Self {
        Self {
            principal,
            tenant_id,
            entity_id,
            organization_id,
            membership_id,
            role,
            scopes,
            capabilities,
            book_id,
            route,
            correlation_id,
            causation_id,
            authorization_version,
            channel,
        }
    }

    pub fn principal(&self) -> Principal {
        self.principal
    }
    pub fn tenant_id(&self) -> Uuid {
        self.tenant_id
    }
    pub fn entity_id(&self) -> Uuid {
        self.entity_id
    }
    pub fn organization_id(&self) -> Uuid {
        self.organization_id
    }
    /// The `entity_memberships` row this context's authority flows from —
    /// the row claims pin and revocation serializes on.
    pub fn membership_id(&self) -> Uuid {
        self.membership_id
    }
    /// Catalog role (`COMPANY_OWNER`, `FINANCE_MANAGER`, …), or
    /// `roles::CUSTOM` / `roles::API_KEY` when the capabilities were chosen.
    pub fn role(&self) -> &str {
        &self.role
    }
    /// The caller is an API key: never a person, whatever it may do.
    pub fn is_api_key(&self) -> bool {
        self.role == super::roles::API_KEY
    }
    /// The caller is an owner of the workspace, in person.
    pub fn is_owner(&self) -> bool {
        matches!(self.principal, Principal::User(_))
            && matches!(self.role.as_str(), "COMPANY_OWNER" | "SYSTEM_ADMIN")
    }
    /// Effective scopes: membership grants, additionally intersected with
    /// verified token scopes for REST/GraphQL/MCP perimeter contexts.
    pub fn scopes(&self) -> &[String] {
        &self.scopes
    }
    /// §8.1 capabilities — role-mapped then scope-gated (`roles.rs`).
    pub fn capabilities(&self) -> &[String] {
        &self.capabilities
    }
    /// Selected book scope; ownership is verified tenant-side by
    /// `resolve::verify_execution_binding` (books are tenant-local rows).
    pub fn book_id(&self) -> Option<Uuid> {
        self.book_id
    }
    /// Catalog-derived routing fact — trusted, never client-supplied.
    pub fn route(&self) -> &ResolvedRoute {
        &self.route
    }
    pub fn correlation_id(&self) -> Option<&str> {
        self.correlation_id.as_deref()
    }
    pub fn causation_id(&self) -> Option<&str> {
        self.causation_id.as_deref()
    }
    /// Membership `authorization_version` observed at resolve — the revision
    /// claims pin against (contract field "authorization revision").
    pub fn authorization_version(&self) -> i32 {
        self.authorization_version
    }
    pub fn channel(&self) -> RequestChannel {
        self.channel
    }
    /// `true` when `cap` is in this context's effective capability set.
    pub fn has_capability(&self, cap: &str) -> bool {
        self.capabilities.iter().any(|c| c == cap)
    }
    /// `true` when `scope` is in this context's granted scope set.
    pub fn has_scope(&self, scope: &str) -> bool {
        self.scopes.iter().any(|s| s == scope)
    }

    /// A verified transport may remove authority from the catalog result,
    /// never add scopes or restore a capability already absent there. Local,
    /// worker and claim-recovery entrypoints have no bearer to intersect.
    pub(super) fn restrict_to_scopes(mut self, allowed: &[String]) -> Self {
        self.scopes
            .retain(|scope| allowed.iter().any(|value| value == scope));
        let scopes = &self.scopes;
        self.capabilities
            .retain(|capability| super::roles::scopes_allow(capability, scopes));
        self
    }
}

/// Claim lifecycle (§19.1). `ISSUED` → `ACCEPTED` on the single consuming
/// acceptance; `EXPIRED`/`REVOKED` are terminal housekeeping states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimState {
    Issued,
    Accepted,
    Expired,
    Revoked,
}

impl ClaimState {
    pub fn as_str(&self) -> &'static str {
        match self {
            ClaimState::Issued => "ISSUED",
            ClaimState::Accepted => "ACCEPTED",
            ClaimState::Expired => "EXPIRED",
            ClaimState::Revoked => "REVOKED",
        }
    }

    fn parse(s: &str) -> Option<ClaimState> {
        match s {
            "ISSUED" => Some(ClaimState::Issued),
            "ACCEPTED" => Some(ClaimState::Accepted),
            "EXPIRED" => Some(ClaimState::Expired),
            "REVOKED" => Some(ClaimState::Revoked),
            _ => None,
        }
    }
}

/// One catalog `authorization_claims` row.
#[derive(Debug, Clone)]
pub struct AuthorizationClaim {
    pub id: Uuid,
    pub principal: Principal,
    pub entity_id: Uuid,
    pub tenant_id: Uuid,
    pub membership_id: Uuid,
    pub book_id: Option<Uuid>,
    pub action: String,
    pub payload_digest: String,
    /// The membership `authorization_version` pinned at mint — acceptance
    /// denies the claim the moment the membership's version moves.
    pub authorization_version: i32,
    pub state: ClaimState,
    pub channel: RequestChannel,
    pub correlation_id: Option<String>,
    /// Command identity bound immutably at mint, when already known.
    pub bound_command_id: Option<Uuid>,
    pub issued_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub accepted_at: Option<DateTime<Utc>>,
    /// The command identity that consumed the claim (acceptance binds it).
    pub accepted_command_id: Option<Uuid>,
    pub version: i32,
}

/// `true` when the claim's recorded binding equals the caller's asserted
/// `(action, payload_digest)` — the check the command path performs so a
/// claim minted for one action cannot be replayed for another.
pub fn binding_matches(claim: &AuthorizationClaim, action: &str, payload_digest: &str) -> bool {
    claim.action == action && claim.payload_digest == payload_digest
}

pub(crate) fn parse_claim_row(row: &sea_orm::QueryResult) -> Result<AuthorizationClaim, String> {
    let uuid = |col: &str| -> Result<Uuid, String> {
        let s: String = row.try_get("", col).map_err(|e| format!("{col}: {e}"))?;
        Uuid::parse_str(&s).map_err(|e| format!("{col}: {e}"))
    };
    let principal_kind: String = row
        .try_get("", "principal_kind")
        .map_err(|e| e.to_string())?;
    let channel: String = row.try_get("", "channel").map_err(|e| e.to_string())?;
    let state: String = row.try_get("", "state").map_err(|e| e.to_string())?;
    let book: Option<String> = row.try_get("", "book_id").map_err(|e| e.to_string())?;
    let bound: Option<String> = row
        .try_get("", "bound_command_id")
        .map_err(|e| e.to_string())?;
    let accepted_cmd: Option<String> = row
        .try_get("", "accepted_command_id")
        .map_err(|e| e.to_string())?;
    Ok(AuthorizationClaim {
        id: uuid("id")?,
        principal: Principal::parse(&principal_kind, uuid("principal_id")?)
            .ok_or_else(|| format!("principal_kind:{principal_kind}"))?,
        entity_id: uuid("entity_id")?,
        tenant_id: uuid("tenant_id")?,
        membership_id: uuid("membership_id")?,
        book_id: book
            .map(|s| Uuid::parse_str(&s))
            .transpose()
            .map_err(|e| format!("book_id: {e}"))?,
        action: row.try_get("", "action").map_err(|e| e.to_string())?,
        payload_digest: row
            .try_get("", "payload_digest")
            .map_err(|e| e.to_string())?,
        authorization_version: row
            .try_get("", "authorization_version")
            .map_err(|e| e.to_string())?,
        state: ClaimState::parse(&state).ok_or_else(|| format!("state:{state}"))?,
        channel: RequestChannel::parse(&channel).ok_or_else(|| format!("channel:{channel}"))?,
        correlation_id: row
            .try_get("", "correlation_id")
            .map_err(|e| e.to_string())?,
        bound_command_id: bound
            .map(|s| Uuid::parse_str(&s))
            .transpose()
            .map_err(|e| format!("bound_command_id: {e}"))?,
        issued_at: row
            .try_get::<DateTime<Utc>>("", "issued_at")
            .map_err(|e| e.to_string())?,
        expires_at: row
            .try_get::<DateTime<Utc>>("", "expires_at")
            .map_err(|e| e.to_string())?,
        accepted_at: row
            .try_get::<Option<DateTime<Utc>>>("", "accepted_at")
            .map_err(|e| e.to_string())?,
        accepted_command_id: accepted_cmd
            .map(|s| Uuid::parse_str(&s))
            .transpose()
            .map_err(|e| format!("accepted_command_id: {e}"))?,
        version: row.try_get("", "version").map_err(|e| e.to_string())?,
    })
}

#[cfg(test)]
mod scope_tests {
    use super::super::roles::{self, capability};
    use super::{Principal, RequestChannel, ResolvedExecutionContext, ResolvedRoute};
    use uuid::Uuid;

    const MEMBERSHIP_SCOPES: &[&str] = &[
        "ledger:read",
        "ledger:write",
        "workspace:read",
        "workspace:write",
        "media:write",
        "invoice:approve",
    ];

    fn context(scopes: &[&str]) -> ResolvedExecutionContext {
        let scopes: Vec<String> = scopes.iter().map(|scope| scope.to_string()).collect();
        let capabilities = roles::capabilities_for("COMPANY_OWNER", &scopes);
        ResolvedExecutionContext::new(
            Principal::User(Uuid::from_u128(1)),
            Uuid::from_u128(2),
            Uuid::from_u128(3),
            Uuid::from_u128(4),
            Uuid::from_u128(5),
            "COMPANY_OWNER".to_string(),
            scopes,
            capabilities,
            Some(Uuid::from_u128(6)),
            ResolvedRoute::PoolSchema("tenant_scope_test".to_string()),
            Some("scope-correlation".to_string()),
            Some("scope-causation".to_string()),
            7,
            RequestChannel::Rest,
        )
    }

    #[test]
    fn workspace_read_token_cannot_recover_owner_financial_authority() {
        let original = context(MEMBERSHIP_SCOPES);
        assert!(original.has_capability(capability::JOURNAL_POST));
        let narrowed = original
            .clone()
            .restrict_to_scopes(&["workspace:read".to_string()]);
        assert_eq!(narrowed.scopes(), &["workspace:read".to_string()]);
        assert!(narrowed.capabilities().is_empty());
        assert!(!narrowed.has_scope("ledger:write"));
        assert_eq!(narrowed.principal(), original.principal());
        assert_eq!(narrowed.tenant_id(), original.tenant_id());
        assert_eq!(narrowed.entity_id(), original.entity_id());
        assert_eq!(narrowed.organization_id(), original.organization_id());
        assert_eq!(narrowed.membership_id(), original.membership_id());
        assert_eq!(narrowed.book_id(), original.book_id());
        assert_eq!(narrowed.route(), original.route());
        assert_eq!(
            narrowed.authorization_version(),
            original.authorization_version()
        );
        assert_eq!(narrowed.channel(), original.channel());
        assert_eq!(narrowed.correlation_id(), original.correlation_id());
        assert_eq!(narrowed.causation_id(), original.causation_id());
    }

    #[test]
    fn ledger_read_retains_reads_without_write_or_media_capabilities() {
        let narrowed = context(MEMBERSHIP_SCOPES).restrict_to_scopes(&["ledger:read".to_string()]);
        assert!(narrowed.has_capability(capability::PARTY_READ));
        assert!(narrowed.has_capability(capability::REPORT_EXPORT));
        assert!(!narrowed.has_capability(capability::JOURNAL_POST));
        assert!(!narrowed.has_capability(capability::EVIDENCE_MANAGE));
        assert!(!narrowed.has_capability(capability::POLICY_MANAGE));
    }

    #[test]
    fn broader_perimeter_cannot_add_membership_scopes_or_capabilities() {
        let original = context(&["ledger:read"]);
        let allowed = MEMBERSHIP_SCOPES
            .iter()
            .map(|scope| scope.to_string())
            .collect::<Vec<_>>();
        let narrowed = original.clone().restrict_to_scopes(&allowed);
        assert_eq!(narrowed.scopes(), original.scopes());
        assert_eq!(narrowed.capabilities(), original.capabilities());
        assert!(!narrowed.has_capability(capability::JOURNAL_POST));
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig { cases: 256, ..Default::default() })]

        /// Property 4: narrowing a context by token scopes never adds a
        /// capability, and keeps exactly those the scopes left still allow, for
        /// built-in and custom roles alike.
        /// Validates: enterprise-controls Requirements 1.3
        #[test]
        fn property_4_narrowing_never_widens(
            chosen in proptest::sample::subsequence(roles::ALL_CAPABILITIES.to_vec(), 0..=roles::ALL_CAPABILITIES.len()),
            custom in proptest::bool::ANY,
            held in proptest::sample::subsequence(MEMBERSHIP_SCOPES.to_vec(), 0..=6),
            token in proptest::sample::subsequence(MEMBERSHIP_SCOPES.to_vec(), 0..=6),
        ) {
            let text = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
            let source = if custom {
                roles::Source::Custom(Some(text(&chosen)))
            } else {
                roles::Source::BuiltIn("FINANCE_MANAGER".into())
            };
            let mut original = context(&held);
            original.capabilities = source.capabilities(&text(&held));
            original.role = source.role().to_string();
            let narrowed = original.clone().restrict_to_scopes(&text(&token));
            for capability in narrowed.capabilities() {
                proptest::prop_assert!(original.has_capability(capability));
            }
            let expected: Vec<String> = original
                .capabilities()
                .iter()
                .filter(|c| roles::scopes_allow(c, narrowed.scopes()))
                .cloned()
                .collect();
            proptest::prop_assert_eq!(narrowed.capabilities(), &expected[..]);
        }
    }

    #[test]
    fn empty_perimeter_grants_no_authority() {
        let narrowed = context(MEMBERSHIP_SCOPES).restrict_to_scopes(&[]);
        assert!(narrowed.scopes().is_empty());
        assert!(narrowed.capabilities().is_empty());
    }
}
