//! X04 — isolated experimental scenario engine: the `simulation_*`
//! namespace (scenarios, hypothetical journal batches/lines, pinned
//! baseline lines, runs, diff reports, proposals) plus the
//! `simulation_authoritative_write_guard` trigger function, its guard
//! triggers on every authoritative financial surface (events,
//! projected_ledger_entries, book_journals, book_journal_lines,
//! book_heads, books, fiscal_years, fiscal_periods,
//! book_calendar_guard, chart_of_accounts), and the append-only
//! triggers on the five immutable artifact tables (handoff §15.4,
//! §25). The DDL body is `include_str!`'d from the adjacent `.sql`
//! file, byte-identical to
//! `apps/core/src/finance/simulation/migrations/tenant.sql` — fully
//! idempotent (`IF NOT EXISTS`, `CREATE OR REPLACE` functions, `DROP
//! TRIGGER IF EXISTS` before create) because both the module's
//! `ddl::TENANT_DDL` and this registered revision apply the same text.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(include_str!(
                "m2026MMDD_0000ALLOCATE_create_finance_simulation.sql"
            ))
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
DROP TRIGGER IF EXISTS simulation_no_authoritative_write ON events;
DROP TRIGGER IF EXISTS simulation_no_authoritative_write ON projected_ledger_entries;
DROP TRIGGER IF EXISTS simulation_no_authoritative_write ON book_journals;
DROP TRIGGER IF EXISTS simulation_no_authoritative_write ON book_journal_lines;
DROP TRIGGER IF EXISTS simulation_no_authoritative_write ON book_heads;
DROP TRIGGER IF EXISTS simulation_no_authoritative_write ON books;
DROP TRIGGER IF EXISTS simulation_no_authoritative_write ON fiscal_years;
DROP TRIGGER IF EXISTS simulation_no_authoritative_write ON fiscal_periods;
DROP TRIGGER IF EXISTS simulation_no_authoritative_write ON book_calendar_guard;
DROP TRIGGER IF EXISTS simulation_no_authoritative_write ON chart_of_accounts;
DROP TRIGGER IF EXISTS simulation_no_update ON simulation_journal_lines;
DROP TRIGGER IF EXISTS simulation_no_delete ON simulation_journal_lines;
DROP TRIGGER IF EXISTS simulation_no_update ON simulation_baseline_lines;
DROP TRIGGER IF EXISTS simulation_no_delete ON simulation_baseline_lines;
DROP TRIGGER IF EXISTS simulation_no_update ON simulation_runs;
DROP TRIGGER IF EXISTS simulation_no_delete ON simulation_runs;
DROP TRIGGER IF EXISTS simulation_no_update ON simulation_diff_reports;
DROP TRIGGER IF EXISTS simulation_no_delete ON simulation_diff_reports;
DROP TRIGGER IF EXISTS simulation_no_update ON simulation_proposals;
DROP TRIGGER IF EXISTS simulation_no_delete ON simulation_proposals;
DROP TABLE IF EXISTS simulation_proposals;
DROP TABLE IF EXISTS simulation_diff_reports;
DROP TABLE IF EXISTS simulation_runs;
DROP TABLE IF EXISTS simulation_baseline_lines;
DROP TABLE IF EXISTS simulation_journal_lines;
DROP TABLE IF EXISTS simulation_journal_batches;
DROP TABLE IF EXISTS simulation_scenarios;
DROP FUNCTION IF EXISTS simulation_authoritative_write_guard;
DROP FUNCTION IF EXISTS simulation_append_only;
"#,
            )
            .await?;
        Ok(())
    }
}
