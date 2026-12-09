//! The in-process system principal, for maintenance that no person asks for
//! (today: workspace defaults).
//!
//! It holds no catalog membership, so no request or worker can resolve it
//! through [`super::resolve`]: the context exists only where crate code builds
//! it, carries exactly the capabilities that code names, and is recorded on
//! receipts and audit rows as a service principal.

use uuid::Uuid;

use super::types::{Principal, RequestChannel, ResolvedExecutionContext, ResolvedRoute};

/// The one identity system maintenance is recorded under.
pub const SYSTEM_PRINCIPAL_ID: Uuid = Uuid::from_u128(0x5f1e_9d4a_2c7b_4e08_9a61_7379_7374_656d);

pub(crate) fn system_context(
    tenant_id: Uuid,
    entity_id: Uuid,
    organization_id: Uuid,
    route: ResolvedRoute,
    book_id: Uuid,
    capabilities: &[&str],
    correlation_id: &str,
) -> ResolvedExecutionContext {
    ResolvedExecutionContext::new(
        Principal::ServicePrincipal(SYSTEM_PRINCIPAL_ID),
        tenant_id,
        entity_id,
        organization_id,
        Uuid::nil(),
        "SYSTEM".to_string(),
        Vec::new(),
        capabilities.iter().map(|c| c.to_string()).collect(),
        Some(book_id),
        route,
        Some(correlation_id.to_string()),
        None,
        0,
        RequestChannel::Worker,
    )
}
