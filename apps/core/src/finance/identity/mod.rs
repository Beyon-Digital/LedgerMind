//! Finance OS identity directory (P03) — the catalog organization/entity
//! model, the legacy tenant→entity mapping, and the recorded, resumable
//! provisioning protocol that replaces the one-owner restriction.
//!
//! Authority lives in the global catalog (`organizations`,
//! `organization_memberships`, `legal_entity_directory`,
//! `entity_memberships`, `provisioning_operations`, `service_principals`);
//! each tenant carries a local `legal_entity_profile` so financial writes
//! resolve identity without a catalog read (§5.1–5.2, ADR-0002).
//!
//! No REST handlers live here — the API adapter wiring is
//! controller-integrated per `docs/finance-os/proposals/P03/registration.md`.

pub mod ddl;
pub mod directory;
pub mod ids;
pub mod mapping;
pub mod provisioning;
pub mod seed;
pub mod types;

pub use directory::{
    ENTITY_ADMIN_ROLES, ORGANIZATION_ADMIN_ROLES, add_organization_member, archive_organization,
    end_entity_membership, entities_for_principal, entities_for_user, entities_in_organization,
    entity, entity_by_tenant, grant_entity_membership, memberships_for_entity, organization,
    organization_members, register_service_principal, require_writable_entity,
    revoke_service_principal, service_principal,
};
pub use ids::{
    legacy_entity_id, legacy_organization_id, operation_id, provisioned_entity_id,
    provisioned_organization_id, provisioned_tenant_id,
};
pub use mapping::{MappingOutcome, map_existing_tenant, sync_membership_mappings};
pub use provisioning::{
    OrganizationTarget, ProvisionCompanyRequest, create_organization, operation, provision_company,
    resume_operation,
};
pub use types::{
    EntityMembership, EntityStatus, IdentityError, IdentityErrorCode, LegalEntity,
    MembershipStatus, MembershipSubject, OP_CREATE_ORGANIZATION, OP_PROVISION_COMPANY,
    Organization, OrganizationLifecycle, OrganizationMembership, OrganizationRole, PrincipalStatus,
    ProvisioningOperation, ProvisioningState, ServicePrincipal, step,
};
