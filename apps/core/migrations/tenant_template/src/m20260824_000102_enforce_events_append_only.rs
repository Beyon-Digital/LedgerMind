//! Append-only enforcement for the tenant `events` log — re-baseline of
//! Alembic `c3a7f1d2e8b4_enforce_events_append_only`. The applier pins
//! `search_path` to the validated target schema before running this set, so
//! unqualified objects resolve into the same schema as `events` (Req 8.6).

use sea_orm_migration::async_trait;
use sea_orm_migration::sea_orm::DbErr;
use sea_orm_migration::sea_orm::ConnectionTrait;
use sea_orm_migration::{MigrationTrait, SchemaManager};

pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
-- plpgsql function rejecting any attempted mutation with the
-- restrict_violation error code.
CREATE OR REPLACE FUNCTION reject_event_mutation() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'events is append-only: % is not permitted', TG_OP
        USING ERRCODE = 'restrict_violation';
END;
$$ LANGUAGE plpgsql;

-- BEFORE UPDATE OR DELETE row trigger: INSERT is unaffected; every UPDATE or
-- DELETE of an existing row is rejected and leaves the row unchanged/present.
CREATE TRIGGER events_append_only
    BEFORE UPDATE OR DELETE ON events
    FOR EACH ROW EXECUTE FUNCTION reject_event_mutation();

-- Defense in depth: a FOR EACH ROW trigger does not fire on TRUNCATE, so
-- remove the TRUNCATE privilege as well.
REVOKE TRUNCATE ON events FROM PUBLIC;
"#,
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
GRANT TRUNCATE ON events TO PUBLIC;
DROP TRIGGER IF EXISTS events_append_only ON events;
DROP FUNCTION IF EXISTS reject_event_mutation();
"#,
            )
            .await?;
        Ok(())
    }
}


impl sea_orm_migration::MigrationName for Migration {
    fn name(&self) -> &str {
        "m20260824_000102_enforce_events_append_only"
    }
}
