//! The DDL this module owns, embedded so tests and provisioning drivers can
//! apply it before (or alongside) the controller-registered migration in
//! `docs/finance-os/proposals/P05/migrations/`. The registered revision runs
//! the identical text — keep them byte-identical (same pattern as
//! `finance::identity::ddl`).

/// `global_catalog.authorization_claims` + its state enum (§19.1), then custom
/// roles and API keys, which `resolve.rs` reads with every membership.
pub const CATALOG_DDL: &str = concat!(
    include_str!("migrations/catalog.sql"),
    "\n",
    include_str!("migrations/access.sql")
);

#[cfg(test)]
mod tests {
    #[test]
    fn the_access_tables_are_the_registered_migration() {
        assert_eq!(
            include_str!("migrations/access.sql"),
            include_str!(
                "../../../migrations/global_catalog/src/m20261225_000038_workspace_access.sql"
            ),
        );
    }
}
