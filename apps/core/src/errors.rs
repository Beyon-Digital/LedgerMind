//! Persistence-layer and perimeter error taxonomy.
//!
//! Port of `finops_api.db.errors`, extended with the auth/hub/copilot failure
//! modes the unified core owns. Each variant carries the offending identifier —
//! the missing environment variable, the unresolvable tenant, or the
//! misconfigured silo tenant — both as a structured field and inside its
//! human-readable message, so failures are self-describing in logs and tests.
//!
//! The variants are deliberately distinct so callers and property tests can
//! assert on the precise failure mode.

use sea_orm;
use std::fmt;

/// Base class for all persistence-layer failures.
///
/// Mirrors `PersistenceError`; catching this enum captures every configuration,
/// resolution, and routing failure raised by the data plane without catching
/// unrelated errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PersistenceError {
    /// A required connection environment variable is missing or empty.
    ///
    /// Raised at startup when a required connection parameter (host, port,
    /// database, user, or password) for the Global_Catalog or
    /// Tenant_Storage_Pool is absent or empty. The core fails fast and never
    /// opens a partially configured pool (Requirement 1.2).
    Config(PersistenceConfigError),
    /// A tenant context references a tenant absent from the catalog.
    ///
    /// Raised when a `tenant_id` has no corresponding row in the catalog
    /// `tenants` table; no connection is returned (Requirement 6.3).
    TenantResolution(TenantResolutionError),
    /// An ENTERPRISE_SILO tenant is missing its connection string.
    ///
    /// Raised when an ENTERPRISE_SILO tenant has a null/empty
    /// `db_connection_string`. The router never falls back to the shared pool
    /// (Requirement 6.2).
    SiloRouting(SiloRoutingError),
    /// A lower-level storage failure (driver/SQL error), carried as its
    /// rendered form. Domain code maps known cases onto the variants above;
    /// anything else surfaces here without losing the driver's message.
    Storage(String),
}

impl fmt::Display for PersistenceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PersistenceError::Config(e) => write!(f, "{e}"),
            PersistenceError::TenantResolution(e) => write!(f, "{e}"),
            PersistenceError::SiloRouting(e) => write!(f, "{e}"),
            PersistenceError::Storage(msg) => write!(f, "storage error: {msg}"),
        }
    }
}

impl std::error::Error for PersistenceError {}

impl From<PersistenceConfigError> for PersistenceError {
    fn from(e: PersistenceConfigError) -> Self {
        PersistenceError::Config(e)
    }
}

impl From<TenantResolutionError> for PersistenceError {
    fn from(e: TenantResolutionError) -> Self {
        PersistenceError::TenantResolution(e)
    }
}

impl From<SiloRoutingError> for PersistenceError {
    fn from(e: SiloRoutingError) -> Self {
        PersistenceError::SiloRouting(e)
    }
}

/// A required connection environment variable is missing or empty.
///
/// Message parity with the reference implementation: `"{variable_name} is
/// missing or empty"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistenceConfigError {
    /// The name of the offending environment variable.
    pub variable_name: String,
}

impl PersistenceConfigError {
    pub fn new(variable_name: impl Into<String>) -> Self {
        Self {
            variable_name: variable_name.into(),
        }
    }
}

impl fmt::Display for PersistenceConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} is missing or empty", self.variable_name)
    }
}

impl std::error::Error for PersistenceConfigError {}

/// A tenant context references a tenant absent from the catalog.
///
/// Message parity: `"No tenant found in Global_Catalog for tenant_id={id!r}"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TenantResolutionError {
    /// The unresolvable tenant identifier.
    pub tenant_id: String,
}

impl TenantResolutionError {
    pub fn new(tenant_id: impl Into<String>) -> Self {
        Self {
            tenant_id: tenant_id.into(),
        }
    }
}

impl fmt::Display for TenantResolutionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "No tenant found in Global_Catalog for tenant_id='{}'",
            self.tenant_id
        )
    }
}

impl std::error::Error for TenantResolutionError {}

/// An ENTERPRISE_SILO tenant is missing its connection string.
///
/// Message parity:
/// `"ENTERPRISE_SILO tenant is misconfigured: missing db_connection_string for
/// tenant_id={id!r}"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiloRoutingError {
    /// The misconfigured silo tenant's identifier.
    pub tenant_id: String,
}

impl SiloRoutingError {
    pub fn new(tenant_id: impl Into<String>) -> Self {
        Self {
            tenant_id: tenant_id.into(),
        }
    }
}

impl fmt::Display for SiloRoutingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "ENTERPRISE_SILO tenant is misconfigured: missing db_connection_string \
             for tenant_id='{}'",
            self.tenant_id
        )
    }
}

impl std::error::Error for SiloRoutingError {}

/// Authentication/authorization failures at the HTTP perimeter.
///
/// `ServerMisconfiguration` covers a missing signing secret — a server problem,
/// not a client-authentication problem (Requirement 1.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthError {
    /// Missing/invalid/expired bearer token (401 semantics).
    Unauthorized(&'static str),
    /// BOLA violation: active context not among mappings (403 semantics).
    Forbidden(&'static str),
    /// Server misconfiguration, e.g. JWT signing secret absent (500 semantics).
    ServerMisconfiguration(&'static str),
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (kind, detail) = match self {
            AuthError::Unauthorized(d) => ("unauthorized", *d),
            AuthError::Forbidden(d) => ("forbidden", *d),
            AuthError::ServerMisconfiguration(d) => ("server misconfiguration", *d),
        };
        write!(f, "{kind}: {detail}")
    }
}

impl std::error::Error for AuthError {}

impl From<sea_orm::DbErr> for PersistenceError {
    fn from(e: sea_orm::DbErr) -> Self {
        PersistenceError::Storage(e.to_string())
    }
}

/// Realtime hub failures (port of `realtime.hub` error types).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubError {
    /// Missing/invalid/expired envelope bearer token.
    Authentication(&'static str),
    /// Malformed scope/routing.
    Validation(String),
    /// BOLA violation inside the envelope identity.
    Authorization(&'static str),
    /// Durable-write or broker failure (persist ordering still honored).
    Storage(String),
}

impl fmt::Display for HubError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HubError::Authentication(d) => write!(f, "authentication: {d}"),
            HubError::Validation(d) => write!(f, "validation: {d}"),
            HubError::Authorization(d) => write!(f, "authorization: {d}"),
            HubError::Storage(d) => write!(f, "storage: {d}"),
        }
    }
}

impl std::error::Error for HubError {}
