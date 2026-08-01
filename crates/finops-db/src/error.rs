//! Errors exposed by the persistence layer.

/// Failures that can occur while configuring or using persistence.
#[derive(Debug, thiserror::Error)]
pub enum PersistenceError {
    /// A required configuration variable was absent or empty.
    #[error("{0} is missing or empty")]
    Config(String),

    /// No Global Catalog row exists for the requested tenant.
    #[error("No tenant found in Global_Catalog for tenant_id={0}")]
    TenantResolution(String),

    /// An enterprise tenant has no usable silo connection string.
    #[error(
        "ENTERPRISE_SILO tenant is misconfigured: missing db_connection_string for tenant_id={0}"
    )]
    SiloRouting(String),

    /// A schema identifier did not pass the shared identifier gate.
    #[error("Unsafe schema name: {0}")]
    UnsafeSchemaName(String),

    /// The database driver rejected an operation.
    #[error(transparent)]
    Db(#[from] sea_orm::DbErr),
}

#[cfg(test)]
mod tests {
    use super::PersistenceError;

    #[test]
    fn ported_error_messages_retain_context() {
        assert_eq!(
            PersistenceError::Config("TENANT_POOL_HOST".into()).to_string(),
            "TENANT_POOL_HOST is missing or empty"
        );
        assert_eq!(
            PersistenceError::TenantResolution("tenant-a".into()).to_string(),
            "No tenant found in Global_Catalog for tenant_id=tenant-a"
        );
        assert_eq!(
            PersistenceError::SiloRouting("tenant-b".into()).to_string(),
            "ENTERPRISE_SILO tenant is misconfigured: missing db_connection_string for tenant_id=tenant-b"
        );
        assert_eq!(
            PersistenceError::UnsafeSchemaName("unsafe-name".into()).to_string(),
            "Unsafe schema name: unsafe-name"
        );
    }
}
