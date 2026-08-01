//! Hand-port of Legacy Alembic revision `c3a7f1d2e8b4`, "enforce events
//! append-only", the second revision of the `tenant_template` migration set.
//!
//! **This migration stays raw SQL** (Requirement 4.12). The three objects it
//! installs have no schema-builder representation, and expressing them as
//! literal statements is the point: the text below is the Legacy revision's text.
//!
//! 1. `reject_event_mutation()` — a `plpgsql` trigger function that `RAISE`s with
//!    ERRCODE `restrict_violation` for any mutation, naming `TG_OP` in the
//!    message.
//! 2. `events_append_only` — a `BEFORE UPDATE OR DELETE ... FOR EACH ROW` trigger
//!    on `events` executing that function, so a fresh `INSERT` is accepted while
//!    every `UPDATE`/`DELETE` on an existing row is rejected and the targeted row
//!    is left unchanged and present (Requirement 4.13).
//! 3. `REVOKE TRUNCATE ON events FROM PUBLIC` — defense in depth, a `FOR EACH ROW`
//!    trigger not firing on the table-level `TRUNCATE`.
//!
//! **Schema targeting.** The Legacy revision issued its own
//! `SET LOCAL search_path` because a `schema_translate_map` does not rewrite raw
//! SQL strings, leaving these unqualified names to resolve against whatever the
//! connection's ambient `search_path` happened to be. Here that responsibility
//! belongs to `upgrade_tenant_template`, which validates the target schema and
//! issues the transaction-scoped `SET LOCAL search_path` **before** running any
//! migration in the set — so both revisions of the set resolve into the same
//! schema by the same mechanism, and neither carries target-selection logic of
//! its own. This migration is therefore, like its sibling, entirely unqualified:
//! the function, the trigger's `events` target, and the `REVOKE` all resolve
//! through the search path the migrator installed.
//!
//! `down` restores the `TRUNCATE` privilege and drops the trigger and function,
//! each with `IF EXISTS`, exactly as the Legacy revision does.

use sea_orm_migration::prelude::*;

/// The name recorded in the target schema's `seaql_migrations` table.
pub const MIGRATION_NAME: &str = "m0002_enforce_events_append_only";

/// The ported `plpgsql` trigger function's name.
pub const REJECT_EVENT_MUTATION_FUNCTION: &str = "reject_event_mutation";

/// The ported trigger's name.
pub const EVENTS_APPEND_ONLY_TRIGGER: &str = "events_append_only";

/// The PostgreSQL error code the trigger function raises.
pub const RESTRICT_VIOLATION: &str = "restrict_violation";

/// `CREATE OR REPLACE FUNCTION reject_event_mutation()` — ported verbatim.
///
/// `CREATE OR REPLACE` is ported as-is: the once-only guarantee comes from the
/// target schema's `seaql_migrations` table, exactly as it came from the Legacy
/// per-target `alembic_version` row, and the replace form additionally makes the
/// statement safe to re-issue.
#[must_use]
pub fn create_reject_event_mutation_function_sql() -> String {
    "CREATE OR REPLACE FUNCTION reject_event_mutation() RETURNS trigger AS $$\n\
     BEGIN\n\
     \x20   RAISE EXCEPTION 'events is append-only: % is not permitted', TG_OP\n\
     \x20       USING ERRCODE = 'restrict_violation';\n\
     END;\n\
     $$ LANGUAGE plpgsql;"
        .to_owned()
}

/// `CREATE TRIGGER events_append_only` — ported verbatim.
///
/// `BEFORE UPDATE OR DELETE` leaves `INSERT` unaffected; `FOR EACH ROW` means the
/// statement is rejected before the row is touched.
#[must_use]
pub fn create_events_append_only_trigger_sql() -> String {
    "CREATE TRIGGER events_append_only\n\
     \x20   BEFORE UPDATE OR DELETE ON events\n\
     \x20   FOR EACH ROW EXECUTE FUNCTION reject_event_mutation();"
        .to_owned()
}

/// `REVOKE TRUNCATE ON events FROM PUBLIC` — ported verbatim.
///
/// A `FOR EACH ROW` trigger does not fire on `TRUNCATE`, so the privilege itself
/// is removed.
#[must_use]
pub fn revoke_truncate_on_events_sql() -> String {
    "REVOKE TRUNCATE ON events FROM PUBLIC".to_owned()
}

/// `GRANT TRUNCATE ON events TO PUBLIC` — the ported reversal.
#[must_use]
pub fn grant_truncate_on_events_sql() -> String {
    "GRANT TRUNCATE ON events TO PUBLIC".to_owned()
}

/// `DROP TRIGGER IF EXISTS events_append_only ON events` — the ported reversal.
#[must_use]
pub fn drop_events_append_only_trigger_sql() -> String {
    "DROP TRIGGER IF EXISTS events_append_only ON events".to_owned()
}

/// `DROP FUNCTION IF EXISTS reject_event_mutation()` — the ported reversal.
#[must_use]
pub fn drop_reject_event_mutation_function_sql() -> String {
    "DROP FUNCTION IF EXISTS reject_event_mutation()".to_owned()
}

/// The tenant-template append-only migration.
#[derive(Copy, Clone, Debug, Default)]
pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        MIGRATION_NAME
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for statement in up_statements() {
            manager
                .get_connection()
                .execute_unprepared(&statement)
                .await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for statement in down_statements() {
            manager
                .get_connection()
                .execute_unprepared(&statement)
                .await?;
        }
        Ok(())
    }
}

/// The ordered PostgreSQL statements [`Migration::up`] applies.
#[must_use]
pub fn up_statements() -> Vec<String> {
    vec![
        create_reject_event_mutation_function_sql(),
        create_events_append_only_trigger_sql(),
        revoke_truncate_on_events_sql(),
    ]
}

/// The ordered PostgreSQL statements [`Migration::down`] applies.
#[must_use]
pub fn down_statements() -> Vec<String> {
    vec![
        grant_truncate_on_events_sql(),
        drop_events_append_only_trigger_sql(),
        drop_reject_event_mutation_function_sql(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXPECTED_FUNCTION: &str =
        "CREATE OR REPLACE FUNCTION reject_event_mutation() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'events is append-only: % is not permitted', TG_OP
        USING ERRCODE = 'restrict_violation';
END;
$$ LANGUAGE plpgsql;";

    const EXPECTED_TRIGGER: &str = "CREATE TRIGGER events_append_only
    BEFORE UPDATE OR DELETE ON events
    FOR EACH ROW EXECUTE FUNCTION reject_event_mutation();";

    #[test]
    fn migration_name_is_the_ported_revision_slug() {
        assert_eq!(Migration.name(), "m0002_enforce_events_append_only");
        assert_eq!(Migration.name(), MIGRATION_NAME);
    }

    /// Requirement 4.12: the three objects, verbatim and in order.
    #[test]
    fn up_ports_the_three_raw_statements_verbatim_and_in_order() {
        assert_eq!(
            up_statements(),
            vec![
                EXPECTED_FUNCTION.to_owned(),
                EXPECTED_TRIGGER.to_owned(),
                "REVOKE TRUNCATE ON events FROM PUBLIC".to_owned(),
            ]
        );
    }

    #[test]
    fn down_reverses_the_three_statements() {
        assert_eq!(
            down_statements(),
            vec![
                "GRANT TRUNCATE ON events TO PUBLIC".to_owned(),
                "DROP TRIGGER IF EXISTS events_append_only ON events".to_owned(),
                "DROP FUNCTION IF EXISTS reject_event_mutation()".to_owned(),
            ]
        );
    }

    #[test]
    fn the_function_raises_a_restrict_violation_naming_the_operation() {
        let function = create_reject_event_mutation_function_sql();
        assert!(function.contains("LANGUAGE plpgsql"));
        assert!(function.contains("RAISE EXCEPTION"));
        assert!(function.contains(&format!("ERRCODE = '{RESTRICT_VIOLATION}'")));
        assert!(
            function.contains("TG_OP"),
            "the ported message names the rejected operation"
        );
    }

    /// The trigger fires before the row is touched, for updates and deletes
    /// only, so `INSERT` remains unaffected (Requirement 4.13).
    #[test]
    fn the_trigger_is_before_update_or_delete_for_each_row_on_events() {
        let trigger = create_events_append_only_trigger_sql();
        assert!(trigger.contains("BEFORE UPDATE OR DELETE ON events"));
        assert!(trigger.contains("FOR EACH ROW"));
        assert!(trigger.contains("EXECUTE FUNCTION reject_event_mutation()"));
        assert!(
            !trigger.contains("INSERT"),
            "INSERT must remain unaffected: {trigger}"
        );
        assert!(
            !trigger.contains("AFTER"),
            "the ported trigger is a BEFORE trigger: {trigger}"
        );
    }

    /// A `FOR EACH ROW` trigger never fires on `TRUNCATE`, so the privilege is
    /// revoked as well.
    #[test]
    fn truncate_is_revoked_from_public_because_a_row_trigger_cannot_catch_it() {
        assert_eq!(
            revoke_truncate_on_events_sql(),
            "REVOKE TRUNCATE ON events FROM PUBLIC"
        );
    }

    /// The migrator installs the transaction-scoped `SET LOCAL search_path`
    /// before running the set; no migration in the set carries its own.
    #[test]
    fn every_object_is_unqualified_and_no_statement_sets_the_search_path() {
        for statement in up_statements().into_iter().chain(down_statements()) {
            let lowered = statement.to_lowercase();
            assert!(
                !lowered.contains("search_path"),
                "target selection belongs to upgrade_tenant_template: {statement}"
            );
            for qualifier in ["global_catalog.", "public.", "tenant_"] {
                assert!(
                    !statement.contains(qualifier),
                    "the tenant template must be unqualified: {statement}"
                );
            }
        }
    }

    #[test]
    fn the_revision_installs_no_object_beyond_the_ported_three() {
        assert_eq!(up_statements().len(), 3);
        assert_eq!(down_statements().len(), 3);
        for statement in up_statements() {
            let lowered = statement.to_lowercase();
            for forbidden in ["create table", "create index", "create type", "drop table"] {
                assert!(!lowered.contains(forbidden), "{statement}");
            }
        }
    }
}
