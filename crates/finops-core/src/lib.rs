//! Shared domain types for the unified FinOps backend.

pub mod auth;
pub mod chat;
pub mod identifiers;
pub mod money;

pub use auth::{
    AuthError, JWT_ALGORITHM, JWT_SIGNING_SECRET_ENV, TenantContext, TenantMapping,
    resolve_tenant_context,
};
pub use chat::{
    BRIDGE_ROUTING_KEY, BRIDGE_SCOPE, ChatEnvelope, DM_ROUTING_KEY, DM_SCOPE, EnvelopeError,
};
pub use identifiers::{
    SCHEMA_NAME_PATTERN, SCHEMA_NAME_PATTERN_TEXT, UnsafeSchemaName, assert_safe_schema_name,
    is_safe_schema_name,
};
pub use money::{MONETARY_SCALE, Monetary, MoneyError};
