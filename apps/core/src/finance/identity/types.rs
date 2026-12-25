//! Shared types for the identity directory: catalog row shapes, the error
//! vocabulary subset the domain emits, and the provisioning protocol enums.

use chrono::{DateTime, Utc};
use uuid::Uuid;

/// Operation names recorded in `provisioning_operations.operation`.
pub const OP_PROVISION_COMPANY: &str = "provision_company";
pub const OP_CREATE_ORGANIZATION: &str = "create_organization";

/// Provisioning protocol steps in execution order (handoff §5.5). Each step
/// commits in exactly one database — catalog or tenant, never both.
pub mod step {
    pub const CATALOG_RECORDED: &str = "CATALOG_RECORDED";
    pub const SCHEMA_EXPANDED: &str = "SCHEMA_EXPANDED";
    pub const CONTEXT_SEEDED: &str = "CONTEXT_SEEDED";
    pub const MAPPING_VERIFIED: &str = "MAPPING_VERIFIED";
    pub const MEMBERSHIP_APPLIED: &str = "MEMBERSHIP_APPLIED";
    pub const ACTIVATED: &str = "ACTIVATED";
    pub const ALL: &[&str] = &[
        CATALOG_RECORDED,
        SCHEMA_EXPANDED,
        CONTEXT_SEEDED,
        MAPPING_VERIFIED,
        MEMBERSHIP_APPLIED,
        ACTIVATED,
    ];
}

/// Stored `failure_code` classes on provisioning operations. Stable,
/// sanitized — never a raw engine error.
pub mod failure {
    pub const SCHEMA_EXPAND: &str = "SCHEMA_EXPAND_FAILED";
    pub const CONTEXT_SEED: &str = "CONTEXT_SEED_FAILED";
    pub const MAPPING_MISMATCH: &str = "MAPPING_MISMATCH";
    pub const MEMBERSHIP: &str = "MEMBERSHIP_FAILED";
    pub const ACTIVATION: &str = "ACTIVATION_FAILED";
}

/// Wire-facing codes: the §error-vocabulary subset this domain emits.
/// `InvalidRequest` is a domain-level validation signal; the API adapter
/// renders it as a 400 with a safe `reason` (not a money-path code).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdentityErrorCode {
    InvalidRequest,
    Forbidden,
    ResourceNotFound,
    VersionConflict,
    IdempotencyConflict,
    FeatureUnavailable,
    DependencyUnavailable,
    RetryableConflict,
    Storage,
}

impl IdentityErrorCode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::InvalidRequest => "INVALID_REQUEST",
            Self::Forbidden => "FORBIDDEN",
            Self::ResourceNotFound => "RESOURCE_NOT_FOUND",
            Self::VersionConflict => "VERSION_CONFLICT",
            Self::IdempotencyConflict => "IDEMPOTENCY_CONFLICT",
            Self::FeatureUnavailable => "FEATURE_UNAVAILABLE",
            Self::DependencyUnavailable => "DEPENDENCY_UNAVAILABLE",
            Self::RetryableConflict => "RETRYABLE_CONFLICT",
            Self::Storage => "DEPENDENCY_UNAVAILABLE",
        }
    }
}

#[derive(Debug)]
pub struct IdentityError {
    pub code: IdentityErrorCode,
    pub detail: String,
}

impl IdentityError {
    pub fn new(code: IdentityErrorCode, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
        }
    }
    pub(crate) fn invalid(detail: &'static str) -> Self {
        Self::new(IdentityErrorCode::InvalidRequest, detail)
    }
    pub(crate) fn forbidden(detail: &'static str) -> Self {
        Self::new(IdentityErrorCode::Forbidden, detail)
    }
    pub(crate) fn not_found(detail: &'static str) -> Self {
        Self::new(IdentityErrorCode::ResourceNotFound, detail)
    }
    pub(crate) fn dependency(detail: &'static str) -> Self {
        Self::new(IdentityErrorCode::DependencyUnavailable, detail)
    }
}

impl std::fmt::Display for IdentityError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.detail)
    }
}
impl std::error::Error for IdentityError {}

impl From<sea_orm::DbErr> for IdentityError {
    fn from(e: sea_orm::DbErr) -> Self {
        // Storage errors carry no SQL text or parameters — only a bounded
        // engine message, safe to surface as a failure detail.
        let detail: String = e.to_string().chars().take(300).collect();
        Self::new(IdentityErrorCode::Storage, detail)
    }
}

impl From<crate::errors::PersistenceError> for IdentityError {
    fn from(_: crate::errors::PersistenceError) -> Self {
        Self::dependency("tenant storage dependency unavailable")
    }
}

impl From<crate::workspaces::WorkspaceError> for IdentityError {
    fn from(e: crate::workspaces::WorkspaceError) -> Self {
        use crate::workspaces::WorkspaceError as W;
        match e {
            W::Invalid(d) => Self::new(IdentityErrorCode::InvalidRequest, d),
            W::Conflict(d) => Self::new(IdentityErrorCode::RetryableConflict, d),
            W::Forbidden => Self::forbidden("identity binding rejected"),
            W::Refused { message, .. } => Self::forbidden(message),
            W::NotFound => Self::not_found("workspace identity not found"),
            W::Storage => Self::dependency("workspace storage unavailable"),
        }
    }
}

macro_rules! labeled_enum {
    ($name:ident, $(($variant:ident, $label:literal)),+) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name {
            $($variant),+
        }
        impl $name {
            pub fn as_str(&self) -> &'static str {
                match self {
                    $(Self::$variant => $label),+
                }
            }
            pub fn parse(raw: &str) -> Result<Self, IdentityError> {
                match raw {
                    $($label => Ok(Self::$variant),)+
                    _ => Err(IdentityError::invalid(concat!(
                        "unknown ", stringify!($name), " label"
                    ))),
                }
            }
        }
    };
}

labeled_enum!(
    OrganizationLifecycle,
    (Active, "ACTIVE"),
    (Archived, "ARCHIVED")
);
labeled_enum!(
    OrganizationRole,
    (Owner, "ORGANIZATION_OWNER"),
    (Admin, "ORGANIZATION_ADMIN"),
    (Member, "ORGANIZATION_MEMBER")
);
labeled_enum!(
    EntityStatus,
    (Provisioning, "PROVISIONING"),
    (Active, "ACTIVE"),
    (Suspended, "SUSPENDED"),
    (Archived, "ARCHIVED")
);
labeled_enum!(
    MembershipStatus,
    (Active, "ACTIVE"),
    (Suspended, "SUSPENDED"),
    (Ended, "ENDED")
);
labeled_enum!(
    ProvisioningState,
    (Recorded, "RECORDED"),
    (Provisioning, "PROVISIONING"),
    (Failed, "FAILED"),
    (Active, "ACTIVE")
);
labeled_enum!(
    PrincipalStatus,
    (Active, "ACTIVE"),
    (Suspended, "SUSPENDED"),
    (Revoked, "REVOKED")
);

/// `entity_memberships` subjects — exactly one of user / service principal
/// (enforced by CHECK constraint and by construction here).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MembershipSubject {
    User(Uuid),
    ServicePrincipal(Uuid),
}

#[derive(Debug, Clone)]
pub struct Organization {
    pub id: Uuid,
    pub name: String,
    pub lifecycle: OrganizationLifecycle,
    pub version: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct OrganizationMembership {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub user_id: Uuid,
    pub role: OrganizationRole,
    pub status: MembershipStatus,
    pub version: i32,
}

/// One row of `legal_entity_directory` — the catalog-side binding between an
/// organization and exactly one financial tenant (ADR-0002).
#[derive(Debug, Clone)]
pub struct LegalEntity {
    pub entity_id: Uuid,
    pub organization_id: Uuid,
    pub tenant_id: Uuid,
    pub display_name: String,
    pub status: EntityStatus,
    pub provisioning_operation_id: Option<Uuid>,
    pub config_version: i32,
    pub version: i32,
}

#[derive(Debug, Clone)]
pub struct EntityMembership {
    pub id: Uuid,
    pub entity_id: Uuid,
    pub subject: MembershipSubject,
    /// `global_catalog.user_role` label — preserves `tenant_assignments`
    /// semantics exactly (COMPANY_OWNER / FINANCE_MANAGER / ...).
    pub role: String,
    pub granted_scopes: Vec<String>,
    pub status: MembershipStatus,
    pub authorization_version: i32,
    /// Explicit mapping link to the compat `tenant_assignments` row — NULL
    /// for service-principal memberships (those have no assignment).
    pub tenant_assignment_id: Option<Uuid>,
}

#[derive(Debug, Clone)]
pub struct ProvisioningOperation {
    pub id: Uuid,
    pub operation: String,
    pub requester_identity: Uuid,
    pub idempotency_key: String,
    pub request_digest: String,
    pub state: ProvisioningState,
    pub completed_steps: Vec<String>,
    pub result_organization_id: Option<Uuid>,
    pub result_entity_id: Option<Uuid>,
    pub result_tenant_id: Option<Uuid>,
    pub failure_code: Option<String>,
    pub failure_detail: Option<String>,
    pub created_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
}

impl ProvisioningOperation {
    pub fn step_completed(&self, step: &str) -> bool {
        self.completed_steps.iter().any(|done| done == step)
    }
}

#[derive(Debug, Clone)]
pub struct ServicePrincipal {
    pub id: Uuid,
    pub entity_id: Uuid,
    pub tenant_id: Uuid,
    pub display_name: String,
    pub granted_capabilities: Vec<String>,
    /// Opaque external secret-store reference — never a cleartext credential.
    pub credential_ref: String,
    pub status: PrincipalStatus,
    pub expires_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub version: i32,
}
