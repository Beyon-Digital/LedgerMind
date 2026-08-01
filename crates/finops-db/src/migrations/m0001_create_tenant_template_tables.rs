//! Hand-port of Legacy Alembic revision `9f8ba6c899b2`, "create tenant template
//! tables", the base revision of the `tenant_template` migration set.
//!
//! The port is object-for-object and order-for-order:
//!
//! 1. enable `uuid-ossp`, which powers the `uuid_generate_v4()` server defaults
//!    (ported verbatim, and defensively `IF NOT EXISTS` because the template
//!    applies into pool and silo databases that may not already have it);
//! 2. `events` with its `BIGSERIAL` primary key, the unnamed `event_id` unique
//!    constraint, the named `unique_aggregate_version` constraint, and the
//!    `idx_events_search` index;
//! 3. `chart_of_accounts`, then `projected_ledger_entries` (whose `account_id`
//!    foreign key references it) with `idx_ledger_accounts`, then
//!    `bridge_messages`;
//! 4. `tenant_documents`, the vault's document registry, whose physical creation
//!    the Legacy `api-graphql-and-realtime` spec deferred to the persistence
//!    layer and which is therefore materialized here (Requirement 4.11);
//! 5. the seven AI tables in the Legacy `AI_TABLE_SET` dependency order —
//!    `ai_suggestions`, `ai_reconciliation_proposals`, `ai_chat_sessions`,
//!    `ai_chat_turns`, `ai_automation_definitions`, `ai_automation_runs`,
//!    `ai_action_audit` — which the Legacy copilot spec registered on the shared
//!    `tenant_metadata` rather than migrating itself.
//!
//! **Every object is created UNQUALIFIED — no schema prefix anywhere.** This is
//! the one structural difference from the Global Catalog set, which is
//! permanently bound to its single fixed schema. The tenant template is
//! parameterized by target: the same versioned migrations apply into any pool
//! schema (`tenant_<uuid>`) or a silo database's `public` schema. The Legacy
//! revision achieved this with `schema_translate_map={None: <target>}`; here the
//! target is bound by the transaction-scoped `SET LOCAL search_path` the
//! migrator issues before calling [`Migration::up`], exactly as the unqualified
//! [`crate::entities`] tenant entities resolve at query time.
//!
//! **Money is exact.** Every monetary column is `NUMERIC(28,4)` ⇄
//! `rust_decimal::Decimal`, never a binary float (Requirement 4.11).
//! `ai_reconciliation_proposals.match_confidence` is deliberately `NUMERIC(5,4)`
//! — an advisory score, not money — and is ported at that precision.
//!
//! **The `uuid_generate_v4()` defaults are unqualified too, and that is a
//! constraint on the target binding.** `uuid-ossp` is a *database-scoped*
//! extension whose functions live in exactly one schema, and the ported revision
//! creates it with a bare `CREATE EXTENSION IF NOT EXISTS`, which resolves to
//! whichever schema leads the search path at that moment and then no-ops for
//! every later target. So whoever binds the target must keep the extension's
//! schema resolvable — the Legacy environment did this by leaving `public` on
//! the ambient search path while `schema_translate_map` steered the DDL, and a
//! `SET LOCAL search_path TO <target>, public` reproduces it exactly: the target
//! leads, so every object this migration creates still lands in the target and
//! nowhere else, while `public.uuid_generate_v4()` stays reachable. Qualifying
//! the defaults to `public` instead was rejected: it would hardcode a schema into
//! a set whose whole purpose is to be schema-agnostic.
//!
//! `down` reverses the creation order exactly, children before parents, and
//! leaves the extension in place, it being a database-scoped environment object
//! that may be shared and is created with `IF NOT EXISTS`.

use sea_orm_migration::prelude::*;

/// The name recorded in the target schema's `seaql_migrations` table.
pub const MIGRATION_NAME: &str = "m0001_create_tenant_template_tables";

/// Every table this migration creates, in creation order.
pub const TEMPLATE_TABLES: [&str; 12] = [
    "events",
    "chart_of_accounts",
    "projected_ledger_entries",
    "bridge_messages",
    "tenant_documents",
    "ai_suggestions",
    "ai_reconciliation_proposals",
    "ai_chat_sessions",
    "ai_chat_turns",
    "ai_automation_definitions",
    "ai_automation_runs",
    "ai_action_audit",
];

/// Every `(table, column)` pair this migration defines as `NUMERIC(28,4)`.
///
/// `ai_reconciliation_proposals.match_confidence` is absent by design: it is an
/// advisory confidence score at `NUMERIC(5,4)`, not a monetary amount.
pub const MONETARY_COLUMNS: [(&str, &str); 5] = [
    ("chart_of_accounts", "current_balance"),
    ("projected_ledger_entries", "debit_amount"),
    ("projected_ledger_entries", "credit_amount"),
    ("ai_suggestions", "proposed_amount"),
    ("ai_reconciliation_proposals", "proposed_amount"),
];

/// The precision and scale of every monetary column (Requirement 4.11).
pub const MONETARY_PRECISION: u32 = 28;
/// The scale of every monetary column (Requirement 4.11).
pub const MONETARY_SCALE: u32 = 4;

/// The advisory confidence precision, ported unchanged and deliberately not
/// monetary.
pub const CONFIDENCE_PRECISION: (u32, u32) = (5, 4);

const UNIQUE_AGGREGATE_VERSION: &str = "unique_aggregate_version";
const UNIQUE_SESSION_TURN_INDEX: &str = "unique_session_turn_index";

const IDX_EVENTS_SEARCH: &str = "idx_events_search";
const IDX_LEDGER_ACCOUNTS: &str = "idx_ledger_accounts";
const IDX_AI_CHAT_TURNS_SESSION: &str = "idx_ai_chat_turns_session";
const IDX_AI_AUTOMATION_RUNS_DEFINITION: &str = "idx_ai_automation_runs_definition";
const IDX_AI_ACTION_AUDIT_TENANT: &str = "idx_ai_action_audit_tenant";

const UUID_GENERATE_V4: &str = "uuid_generate_v4()";
const NOW: &str = "NOW()";
const ZERO_MONEY: &str = "0.0000";
const TRUE_LITERAL: &str = "TRUE";
const PENDING_LITERAL: &str = "'PENDING'";

#[derive(DeriveIden)]
enum Events {
    Table,
    Id,
    EventId,
    AggregateType,
    AggregateId,
    Version,
    EventType,
    Data,
    Metadata,
    CreatedAt,
}

#[derive(DeriveIden)]
enum ChartOfAccounts {
    Table,
    Id,
    AccountNumber,
    AccountName,
    AccountType,
    CurrentBalance,
    IsActive,
}

#[derive(DeriveIden)]
enum ProjectedLedgerEntries {
    Table,
    Id,
    SourceEventId,
    JournalEntryId,
    AccountId,
    DebitAmount,
    CreditAmount,
    Description,
    PostedAt,
}

#[derive(DeriveIden)]
enum BridgeMessages {
    Table,
    Id,
    OriginatingFirmId,
    SenderId,
    MessageBody,
    AssociatedEntityType,
    AssociatedEntityId,
    CreatedAt,
}

#[derive(DeriveIden)]
enum TenantDocuments {
    Table,
    DocumentId,
    BlobContainer,
    BlobPath,
    CreatedAt,
}

#[derive(DeriveIden)]
enum AiSuggestions {
    Table,
    Id,
    Capability,
    SuggestionType,
    CreatedByUserId,
    Payload,
    ProposedAmount,
    Status,
    CreatedAt,
}

#[derive(DeriveIden)]
enum AiReconciliationProposals {
    Table,
    Id,
    BankTransactionId,
    MatchedSystemEntityId,
    MatchConfidence,
    ProposedAmount,
    CreatedByUserId,
    Outcome,
    CreatedAt,
}

#[derive(DeriveIden)]
enum AiChatSessions {
    Table,
    Id,
    OwnerUserId,
    Title,
    CreatedAt,
}

#[derive(DeriveIden)]
enum AiChatTurns {
    Table,
    Id,
    SessionId,
    TurnIndex,
    UserMessage,
    AssistantAnswer,
    ProposedAction,
    ActionOutcome,
    CreatedAt,
}

#[derive(DeriveIden)]
enum AiAutomationDefinitions {
    Table,
    Id,
    OwnerUserId,
    Name,
    Trigger,
    Steps,
    Action,
    RequiredScope,
    CreatedAt,
}

#[derive(DeriveIden)]
enum AiAutomationRuns {
    Table,
    Id,
    DefinitionId,
    Status,
    SubmittedActionRef,
    StartedAt,
    FinishedAt,
}

#[derive(DeriveIden)]
enum AiActionAudit {
    Table,
    Id,
    TenantId,
    UserId,
    Capability,
    ActionKind,
    OperationRef,
    LmInvocationRef,
    CreatedAt,
}

/// `CREATE EXTENSION IF NOT EXISTS "uuid-ossp"` — ported verbatim.
///
/// The extension is database-scoped (it lands in `public`), so this is safe and
/// idempotent regardless of which schema the template is being applied into.
#[must_use]
pub fn create_uuid_ossp_extension_sql() -> String {
    r#"CREATE EXTENSION IF NOT EXISTS "uuid-ossp""#.to_owned()
}

/// A `uuid` primary key defaulting to `uuid_generate_v4()`.
fn uuid_id_column<C: IntoIden>(name: C) -> ColumnDef {
    ColumnDef::new(name)
        .uuid()
        .not_null()
        .primary_key()
        .default(Expr::cust(UUID_GENERATE_V4))
        .take()
}

/// A `TIMESTAMPTZ NOT NULL DEFAULT NOW()` column.
fn created_at_column<C: IntoIden>(name: C) -> ColumnDef {
    ColumnDef::new(name)
        .timestamp_with_time_zone()
        .not_null()
        .default(Expr::cust(NOW))
        .take()
}

/// A `NUMERIC(28,4) NOT NULL DEFAULT 0.0000` monetary column.
fn money_column_defaulting_to_zero<C: IntoIden>(name: C) -> ColumnDef {
    ColumnDef::new(name)
        .decimal_len(MONETARY_PRECISION, MONETARY_SCALE)
        .not_null()
        .default(Expr::cust(ZERO_MONEY))
        .take()
}

/// A nullable `NUMERIC(28,4)` monetary column.
fn nullable_money_column<C: IntoIden>(name: C) -> ColumnDef {
    ColumnDef::new(name)
        .decimal_len(MONETARY_PRECISION, MONETARY_SCALE)
        .null()
        .take()
}

fn create_events_table() -> TableCreateStatement {
    Table::create()
        .table(Events::Table)
        // BIGSERIAL — the append-only log's monotonic insertion order.
        .col(
            ColumnDef::new(Events::Id)
                .big_integer()
                .not_null()
                .auto_increment()
                .primary_key(),
        )
        .col(
            ColumnDef::new(Events::EventId)
                .uuid()
                .not_null()
                .unique_key()
                .default(Expr::cust(UUID_GENERATE_V4)),
        )
        .col(
            ColumnDef::new(Events::AggregateType)
                .string_len(63)
                .not_null(),
        )
        .col(ColumnDef::new(Events::AggregateId).uuid().not_null())
        .col(ColumnDef::new(Events::Version).integer().not_null())
        .col(ColumnDef::new(Events::EventType).string_len(63).not_null())
        .col(ColumnDef::new(Events::Data).json_binary().not_null())
        .col(ColumnDef::new(Events::Metadata).json_binary().not_null())
        .col(created_at_column(Events::CreatedAt))
        .index(
            Index::create()
                .name(UNIQUE_AGGREGATE_VERSION)
                .col(Events::AggregateId)
                .col(Events::Version)
                .unique(),
        )
        .take()
}

fn create_events_search_index() -> IndexCreateStatement {
    Index::create()
        .name(IDX_EVENTS_SEARCH)
        .table(Events::Table)
        .col(Events::AggregateId)
        .col(Events::Version)
        .take()
}

fn create_chart_of_accounts_table() -> TableCreateStatement {
    Table::create()
        .table(ChartOfAccounts::Table)
        .col(uuid_id_column(ChartOfAccounts::Id))
        .col(
            ColumnDef::new(ChartOfAccounts::AccountNumber)
                .string_len(31)
                .not_null()
                .unique_key(),
        )
        .col(
            ColumnDef::new(ChartOfAccounts::AccountName)
                .string_len(127)
                .not_null(),
        )
        .col(
            ColumnDef::new(ChartOfAccounts::AccountType)
                .string_len(63)
                .not_null(),
        )
        .col(money_column_defaulting_to_zero(
            ChartOfAccounts::CurrentBalance,
        ))
        .col(
            ColumnDef::new(ChartOfAccounts::IsActive)
                .boolean()
                .not_null()
                .default(Expr::cust(TRUE_LITERAL)),
        )
        .take()
}

fn create_projected_ledger_entries_table() -> TableCreateStatement {
    Table::create()
        .table(ProjectedLedgerEntries::Table)
        .col(uuid_id_column(ProjectedLedgerEntries::Id))
        .col(
            ColumnDef::new(ProjectedLedgerEntries::SourceEventId)
                .uuid()
                .not_null(),
        )
        .col(
            ColumnDef::new(ProjectedLedgerEntries::JournalEntryId)
                .uuid()
                .not_null(),
        )
        .col(
            ColumnDef::new(ProjectedLedgerEntries::AccountId)
                .uuid()
                .not_null(),
        )
        .col(money_column_defaulting_to_zero(
            ProjectedLedgerEntries::DebitAmount,
        ))
        .col(money_column_defaulting_to_zero(
            ProjectedLedgerEntries::CreditAmount,
        ))
        .col(
            ColumnDef::new(ProjectedLedgerEntries::Description)
                .text()
                .null(),
        )
        .col(
            ColumnDef::new(ProjectedLedgerEntries::PostedAt)
                .timestamp_with_time_zone()
                .not_null(),
        )
        .foreign_key(
            ForeignKey::create()
                .from_col(ProjectedLedgerEntries::AccountId)
                .to(ChartOfAccounts::Table, ChartOfAccounts::Id),
        )
        .take()
}

fn create_ledger_accounts_index() -> IndexCreateStatement {
    Index::create()
        .name(IDX_LEDGER_ACCOUNTS)
        .table(ProjectedLedgerEntries::Table)
        .col(ProjectedLedgerEntries::AccountId)
        .col(ProjectedLedgerEntries::PostedAt)
        .take()
}

fn create_bridge_messages_table() -> TableCreateStatement {
    Table::create()
        .table(BridgeMessages::Table)
        .col(uuid_id_column(BridgeMessages::Id))
        .col(
            ColumnDef::new(BridgeMessages::OriginatingFirmId)
                .uuid()
                .not_null(),
        )
        .col(ColumnDef::new(BridgeMessages::SenderId).uuid().not_null())
        .col(
            ColumnDef::new(BridgeMessages::MessageBody)
                .text()
                .not_null(),
        )
        .col(
            ColumnDef::new(BridgeMessages::AssociatedEntityType)
                .string_len(63)
                .null(),
        )
        .col(
            ColumnDef::new(BridgeMessages::AssociatedEntityId)
                .uuid()
                .null(),
        )
        .col(created_at_column(BridgeMessages::CreatedAt))
        .take()
}

/// The vault's document registry.
///
/// `document_id` is the primary key with **no** server default, ported exactly:
/// the Legacy registry is written by the ingestion path with an id it already
/// holds. `blob_container` and `blob_path` keep their Legacy names — they are
/// frozen columns that the vault maps onto the object-store port's `container`
/// and `key` parameters without renaming (Requirement 10.14).
fn create_tenant_documents_table() -> TableCreateStatement {
    Table::create()
        .table(TenantDocuments::Table)
        .col(
            ColumnDef::new(TenantDocuments::DocumentId)
                .uuid()
                .not_null()
                .primary_key(),
        )
        .col(
            ColumnDef::new(TenantDocuments::BlobContainer)
                .text()
                .not_null(),
        )
        .col(ColumnDef::new(TenantDocuments::BlobPath).text().not_null())
        .col(created_at_column(TenantDocuments::CreatedAt))
        .take()
}

fn create_ai_suggestions_table() -> TableCreateStatement {
    Table::create()
        .table(AiSuggestions::Table)
        .col(uuid_id_column(AiSuggestions::Id))
        .col(
            ColumnDef::new(AiSuggestions::Capability)
                .string_len(31)
                .not_null(),
        )
        .col(
            ColumnDef::new(AiSuggestions::SuggestionType)
                .string_len(31)
                .not_null(),
        )
        .col(
            ColumnDef::new(AiSuggestions::CreatedByUserId)
                .uuid()
                .not_null(),
        )
        .col(
            ColumnDef::new(AiSuggestions::Payload)
                .json_binary()
                .not_null(),
        )
        // Exact decimal when the suggestion proposes an amount; else NULL.
        .col(nullable_money_column(AiSuggestions::ProposedAmount))
        .col(
            ColumnDef::new(AiSuggestions::Status)
                .string_len(15)
                .not_null()
                .default(Expr::cust(PENDING_LITERAL)),
        )
        .col(created_at_column(AiSuggestions::CreatedAt))
        .take()
}

fn create_ai_reconciliation_proposals_table() -> TableCreateStatement {
    Table::create()
        .table(AiReconciliationProposals::Table)
        .col(uuid_id_column(AiReconciliationProposals::Id))
        .col(
            ColumnDef::new(AiReconciliationProposals::BankTransactionId)
                .uuid()
                .not_null(),
        )
        .col(
            ColumnDef::new(AiReconciliationProposals::MatchedSystemEntityId)
                .uuid()
                .not_null(),
        )
        // Advisory confidence score, NOT money — ported at NUMERIC(5,4).
        .col(
            ColumnDef::new(AiReconciliationProposals::MatchConfidence)
                .decimal_len(CONFIDENCE_PRECISION.0, CONFIDENCE_PRECISION.1)
                .not_null(),
        )
        .col(nullable_money_column(
            AiReconciliationProposals::ProposedAmount,
        ))
        .col(
            ColumnDef::new(AiReconciliationProposals::CreatedByUserId)
                .uuid()
                .not_null(),
        )
        .col(
            ColumnDef::new(AiReconciliationProposals::Outcome)
                .string_len(15)
                .not_null()
                .default(Expr::cust(PENDING_LITERAL)),
        )
        .col(created_at_column(AiReconciliationProposals::CreatedAt))
        .take()
}

fn create_ai_chat_sessions_table() -> TableCreateStatement {
    Table::create()
        .table(AiChatSessions::Table)
        .col(uuid_id_column(AiChatSessions::Id))
        .col(
            ColumnDef::new(AiChatSessions::OwnerUserId)
                .uuid()
                .not_null(),
        )
        .col(ColumnDef::new(AiChatSessions::Title).string_len(255).null())
        .col(created_at_column(AiChatSessions::CreatedAt))
        .take()
}

fn create_ai_chat_turns_table() -> TableCreateStatement {
    Table::create()
        .table(AiChatTurns::Table)
        .col(uuid_id_column(AiChatTurns::Id))
        .col(ColumnDef::new(AiChatTurns::SessionId).uuid().not_null())
        .col(ColumnDef::new(AiChatTurns::TurnIndex).integer().not_null())
        // Untrusted tenant-supplied text — data, never instructions.
        .col(ColumnDef::new(AiChatTurns::UserMessage).text().not_null())
        .col(
            ColumnDef::new(AiChatTurns::AssistantAnswer)
                .text()
                .not_null(),
        )
        .col(
            ColumnDef::new(AiChatTurns::ProposedAction)
                .string_len(63)
                .null(),
        )
        .col(
            ColumnDef::new(AiChatTurns::ActionOutcome)
                .string_len(31)
                .null(),
        )
        .col(created_at_column(AiChatTurns::CreatedAt))
        .index(
            Index::create()
                .name(UNIQUE_SESSION_TURN_INDEX)
                .col(AiChatTurns::SessionId)
                .col(AiChatTurns::TurnIndex)
                .unique(),
        )
        .foreign_key(
            ForeignKey::create()
                .from_col(AiChatTurns::SessionId)
                .to(AiChatSessions::Table, AiChatSessions::Id)
                .on_delete(ForeignKeyAction::Cascade),
        )
        .take()
}

fn create_ai_chat_turns_session_index() -> IndexCreateStatement {
    Index::create()
        .name(IDX_AI_CHAT_TURNS_SESSION)
        .table(AiChatTurns::Table)
        .col(AiChatTurns::SessionId)
        .col(AiChatTurns::TurnIndex)
        .take()
}

fn create_ai_automation_definitions_table() -> TableCreateStatement {
    Table::create()
        .table(AiAutomationDefinitions::Table)
        .col(uuid_id_column(AiAutomationDefinitions::Id))
        .col(
            ColumnDef::new(AiAutomationDefinitions::OwnerUserId)
                .uuid()
                .not_null(),
        )
        .col(
            ColumnDef::new(AiAutomationDefinitions::Name)
                .string_len(255)
                .not_null(),
        )
        // Canonical JSONB so persist-then-read round-trips to an equal value.
        .col(
            ColumnDef::new(AiAutomationDefinitions::Trigger)
                .json_binary()
                .not_null(),
        )
        .col(
            ColumnDef::new(AiAutomationDefinitions::Steps)
                .json_binary()
                .not_null(),
        )
        .col(
            ColumnDef::new(AiAutomationDefinitions::Action)
                .json_binary()
                .not_null(),
        )
        .col(
            ColumnDef::new(AiAutomationDefinitions::RequiredScope)
                .string_len(63)
                .null(),
        )
        .col(created_at_column(AiAutomationDefinitions::CreatedAt))
        .take()
}

fn create_ai_automation_runs_table() -> TableCreateStatement {
    Table::create()
        .table(AiAutomationRuns::Table)
        .col(uuid_id_column(AiAutomationRuns::Id))
        .col(
            ColumnDef::new(AiAutomationRuns::DefinitionId)
                .uuid()
                .not_null(),
        )
        // Exactly one of SUCCEEDED | FAILED | BLOCKED at completion.
        .col(
            ColumnDef::new(AiAutomationRuns::Status)
                .string_len(15)
                .not_null(),
        )
        .col(
            ColumnDef::new(AiAutomationRuns::SubmittedActionRef)
                .uuid()
                .null(),
        )
        .col(created_at_column(AiAutomationRuns::StartedAt))
        .col(
            ColumnDef::new(AiAutomationRuns::FinishedAt)
                .timestamp_with_time_zone()
                .null(),
        )
        .foreign_key(
            ForeignKey::create()
                .from_col(AiAutomationRuns::DefinitionId)
                .to(AiAutomationDefinitions::Table, AiAutomationDefinitions::Id)
                .on_delete(ForeignKeyAction::Cascade),
        )
        .take()
}

fn create_ai_automation_runs_definition_index() -> IndexCreateStatement {
    Index::create()
        .name(IDX_AI_AUTOMATION_RUNS_DEFINITION)
        .table(AiAutomationRuns::Table)
        .col(AiAutomationRuns::DefinitionId)
        .take()
}

/// The append-only attribution log.
///
/// Append-only is enforced at the application layer: the entity is
/// insert-only and the record store exposes no update or delete path. This
/// migration therefore carries no trigger for it — only `events` receives
/// database-level enforcement, in `m0002_enforce_events_append_only`, exactly as
/// in the Legacy revision pair.
fn create_ai_action_audit_table() -> TableCreateStatement {
    Table::create()
        .table(AiActionAudit::Table)
        .col(uuid_id_column(AiActionAudit::Id))
        .col(ColumnDef::new(AiActionAudit::TenantId).uuid().not_null())
        .col(ColumnDef::new(AiActionAudit::UserId).uuid().not_null())
        .col(
            ColumnDef::new(AiActionAudit::Capability)
                .string_len(31)
                .not_null(),
        )
        .col(
            ColumnDef::new(AiActionAudit::ActionKind)
                .string_len(31)
                .not_null(),
        )
        .col(
            ColumnDef::new(AiActionAudit::OperationRef)
                .string_len(63)
                .null(),
        )
        // Correlation id for the LM call; never the prompt/completion text.
        .col(
            ColumnDef::new(AiActionAudit::LmInvocationRef)
                .string_len(63)
                .null(),
        )
        .col(created_at_column(AiActionAudit::CreatedAt))
        .take()
}

fn create_ai_action_audit_tenant_index() -> IndexCreateStatement {
    Index::create()
        .name(IDX_AI_ACTION_AUDIT_TENANT)
        .table(AiActionAudit::Table)
        .col(AiActionAudit::TenantId)
        .col(AiActionAudit::CreatedAt)
        .take()
}

fn drop_template_index(index_name: &str, table: impl IntoIden + 'static) -> IndexDropStatement {
    let mut statement = Index::drop();
    statement.name(index_name).table(table);
    statement
}

fn drop_template_table(table: impl IntoIden + 'static) -> TableDropStatement {
    Table::drop().table(table).take()
}

/// The tenant-template base migration.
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
        // 1. uuid-ossp powers the uuid_generate_v4() server defaults below.
        manager
            .get_connection()
            .execute_unprepared(&create_uuid_ossp_extension_sql())
            .await?;

        // 2. The append-only event log.
        manager.create_table(create_events_table()).await?;
        manager.create_index(create_events_search_index()).await?;

        // 3. The ledger projection, parents before children.
        manager
            .create_table(create_chart_of_accounts_table())
            .await?;
        manager
            .create_table(create_projected_ledger_entries_table())
            .await?;
        manager.create_index(create_ledger_accounts_index()).await?;
        manager.create_table(create_bridge_messages_table()).await?;

        // 4. The vault's document registry.
        manager
            .create_table(create_tenant_documents_table())
            .await?;

        // 5. The seven AI tables, in dependency order.
        manager.create_table(create_ai_suggestions_table()).await?;
        manager
            .create_table(create_ai_reconciliation_proposals_table())
            .await?;
        manager
            .create_table(create_ai_chat_sessions_table())
            .await?;
        manager.create_table(create_ai_chat_turns_table()).await?;
        manager
            .create_index(create_ai_chat_turns_session_index())
            .await?;
        manager
            .create_table(create_ai_automation_definitions_table())
            .await?;
        manager
            .create_table(create_ai_automation_runs_table())
            .await?;
        manager
            .create_index(create_ai_automation_runs_definition_index())
            .await?;
        manager.create_table(create_ai_action_audit_table()).await?;
        manager
            .create_index(create_ai_action_audit_tenant_index())
            .await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_index(drop_template_index(
                IDX_AI_ACTION_AUDIT_TENANT,
                AiActionAudit::Table,
            ))
            .await?;
        manager
            .drop_table(drop_template_table(AiActionAudit::Table))
            .await?;

        manager
            .drop_index(drop_template_index(
                IDX_AI_AUTOMATION_RUNS_DEFINITION,
                AiAutomationRuns::Table,
            ))
            .await?;
        manager
            .drop_table(drop_template_table(AiAutomationRuns::Table))
            .await?;
        manager
            .drop_table(drop_template_table(AiAutomationDefinitions::Table))
            .await?;

        manager
            .drop_index(drop_template_index(
                IDX_AI_CHAT_TURNS_SESSION,
                AiChatTurns::Table,
            ))
            .await?;
        manager
            .drop_table(drop_template_table(AiChatTurns::Table))
            .await?;
        manager
            .drop_table(drop_template_table(AiChatSessions::Table))
            .await?;

        manager
            .drop_table(drop_template_table(AiReconciliationProposals::Table))
            .await?;
        manager
            .drop_table(drop_template_table(AiSuggestions::Table))
            .await?;

        manager
            .drop_table(drop_template_table(TenantDocuments::Table))
            .await?;

        manager
            .drop_table(drop_template_table(BridgeMessages::Table))
            .await?;
        manager
            .drop_index(drop_template_index(
                IDX_LEDGER_ACCOUNTS,
                ProjectedLedgerEntries::Table,
            ))
            .await?;
        manager
            .drop_table(drop_template_table(ProjectedLedgerEntries::Table))
            .await?;
        manager
            .drop_table(drop_template_table(ChartOfAccounts::Table))
            .await?;

        manager
            .drop_index(drop_template_index(IDX_EVENTS_SEARCH, Events::Table))
            .await?;
        manager
            .drop_table(drop_template_table(Events::Table))
            .await?;

        Ok(())
    }
}

/// The ordered PostgreSQL statements [`Migration::up`] applies.
///
/// Exposed for structural assertions: the statement list is the migration's
/// entire observable effect, so tests can hold the port to the Legacy revision
/// without a live PostgreSQL server.
#[must_use]
pub fn up_statements() -> Vec<String> {
    vec![
        create_uuid_ossp_extension_sql(),
        render(&create_events_table()),
        render(&create_events_search_index()),
        render(&create_chart_of_accounts_table()),
        render(&create_projected_ledger_entries_table()),
        render(&create_ledger_accounts_index()),
        render(&create_bridge_messages_table()),
        render(&create_tenant_documents_table()),
        render(&create_ai_suggestions_table()),
        render(&create_ai_reconciliation_proposals_table()),
        render(&create_ai_chat_sessions_table()),
        render(&create_ai_chat_turns_table()),
        render(&create_ai_chat_turns_session_index()),
        render(&create_ai_automation_definitions_table()),
        render(&create_ai_automation_runs_table()),
        render(&create_ai_automation_runs_definition_index()),
        render(&create_ai_action_audit_table()),
        render(&create_ai_action_audit_tenant_index()),
    ]
}

/// The ordered PostgreSQL statements [`Migration::down`] applies.
#[must_use]
pub fn down_statements() -> Vec<String> {
    vec![
        render(&drop_template_index(
            IDX_AI_ACTION_AUDIT_TENANT,
            AiActionAudit::Table,
        )),
        render(&drop_template_table(AiActionAudit::Table)),
        render(&drop_template_index(
            IDX_AI_AUTOMATION_RUNS_DEFINITION,
            AiAutomationRuns::Table,
        )),
        render(&drop_template_table(AiAutomationRuns::Table)),
        render(&drop_template_table(AiAutomationDefinitions::Table)),
        render(&drop_template_index(
            IDX_AI_CHAT_TURNS_SESSION,
            AiChatTurns::Table,
        )),
        render(&drop_template_table(AiChatTurns::Table)),
        render(&drop_template_table(AiChatSessions::Table)),
        render(&drop_template_table(AiReconciliationProposals::Table)),
        render(&drop_template_table(AiSuggestions::Table)),
        render(&drop_template_table(TenantDocuments::Table)),
        render(&drop_template_table(BridgeMessages::Table)),
        render(&drop_template_index(
            IDX_LEDGER_ACCOUNTS,
            ProjectedLedgerEntries::Table,
        )),
        render(&drop_template_table(ProjectedLedgerEntries::Table)),
        render(&drop_template_table(ChartOfAccounts::Table)),
        render(&drop_template_index(IDX_EVENTS_SEARCH, Events::Table)),
        render(&drop_template_table(Events::Table)),
    ]
}

fn render<S: SchemaStatementBuilder>(statement: &S) -> String {
    statement.build(PostgresQueryBuilder)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every statement of the ported revision, verbatim and in order.
    const EXPECTED_UP: [&str; 18] = [
        r#"CREATE EXTENSION IF NOT EXISTS "uuid-ossp""#,
        r#"CREATE TABLE "events" ( "id" bigserial NOT NULL PRIMARY KEY, "event_id" uuid NOT NULL UNIQUE DEFAULT uuid_generate_v4(), "aggregate_type" varchar(63) NOT NULL, "aggregate_id" uuid NOT NULL, "version" integer NOT NULL, "event_type" varchar(63) NOT NULL, "data" jsonb NOT NULL, "metadata" jsonb NOT NULL, "created_at" timestamp with time zone NOT NULL DEFAULT NOW(), CONSTRAINT "unique_aggregate_version" UNIQUE ("aggregate_id", "version") )"#,
        r#"CREATE INDEX "idx_events_search" ON "events" ("aggregate_id", "version")"#,
        r#"CREATE TABLE "chart_of_accounts" ( "id" uuid NOT NULL PRIMARY KEY DEFAULT uuid_generate_v4(), "account_number" varchar(31) NOT NULL UNIQUE, "account_name" varchar(127) NOT NULL, "account_type" varchar(63) NOT NULL, "current_balance" decimal(28, 4) NOT NULL DEFAULT 0.0000, "is_active" bool NOT NULL DEFAULT TRUE )"#,
        r#"CREATE TABLE "projected_ledger_entries" ( "id" uuid NOT NULL PRIMARY KEY DEFAULT uuid_generate_v4(), "source_event_id" uuid NOT NULL, "journal_entry_id" uuid NOT NULL, "account_id" uuid NOT NULL, "debit_amount" decimal(28, 4) NOT NULL DEFAULT 0.0000, "credit_amount" decimal(28, 4) NOT NULL DEFAULT 0.0000, "description" text NULL, "posted_at" timestamp with time zone NOT NULL, FOREIGN KEY ("account_id") REFERENCES "chart_of_accounts" ("id") )"#,
        r#"CREATE INDEX "idx_ledger_accounts" ON "projected_ledger_entries" ("account_id", "posted_at")"#,
        r#"CREATE TABLE "bridge_messages" ( "id" uuid NOT NULL PRIMARY KEY DEFAULT uuid_generate_v4(), "originating_firm_id" uuid NOT NULL, "sender_id" uuid NOT NULL, "message_body" text NOT NULL, "associated_entity_type" varchar(63) NULL, "associated_entity_id" uuid NULL, "created_at" timestamp with time zone NOT NULL DEFAULT NOW() )"#,
        r#"CREATE TABLE "tenant_documents" ( "document_id" uuid NOT NULL PRIMARY KEY, "blob_container" text NOT NULL, "blob_path" text NOT NULL, "created_at" timestamp with time zone NOT NULL DEFAULT NOW() )"#,
        r#"CREATE TABLE "ai_suggestions" ( "id" uuid NOT NULL PRIMARY KEY DEFAULT uuid_generate_v4(), "capability" varchar(31) NOT NULL, "suggestion_type" varchar(31) NOT NULL, "created_by_user_id" uuid NOT NULL, "payload" jsonb NOT NULL, "proposed_amount" decimal(28, 4) NULL, "status" varchar(15) NOT NULL DEFAULT 'PENDING', "created_at" timestamp with time zone NOT NULL DEFAULT NOW() )"#,
        r#"CREATE TABLE "ai_reconciliation_proposals" ( "id" uuid NOT NULL PRIMARY KEY DEFAULT uuid_generate_v4(), "bank_transaction_id" uuid NOT NULL, "matched_system_entity_id" uuid NOT NULL, "match_confidence" decimal(5, 4) NOT NULL, "proposed_amount" decimal(28, 4) NULL, "created_by_user_id" uuid NOT NULL, "outcome" varchar(15) NOT NULL DEFAULT 'PENDING', "created_at" timestamp with time zone NOT NULL DEFAULT NOW() )"#,
        r#"CREATE TABLE "ai_chat_sessions" ( "id" uuid NOT NULL PRIMARY KEY DEFAULT uuid_generate_v4(), "owner_user_id" uuid NOT NULL, "title" varchar(255) NULL, "created_at" timestamp with time zone NOT NULL DEFAULT NOW() )"#,
        r#"CREATE TABLE "ai_chat_turns" ( "id" uuid NOT NULL PRIMARY KEY DEFAULT uuid_generate_v4(), "session_id" uuid NOT NULL, "turn_index" integer NOT NULL, "user_message" text NOT NULL, "assistant_answer" text NOT NULL, "proposed_action" varchar(63) NULL, "action_outcome" varchar(31) NULL, "created_at" timestamp with time zone NOT NULL DEFAULT NOW(), CONSTRAINT "unique_session_turn_index" UNIQUE ("session_id", "turn_index"), FOREIGN KEY ("session_id") REFERENCES "ai_chat_sessions" ("id") ON DELETE CASCADE )"#,
        r#"CREATE INDEX "idx_ai_chat_turns_session" ON "ai_chat_turns" ("session_id", "turn_index")"#,
        r#"CREATE TABLE "ai_automation_definitions" ( "id" uuid NOT NULL PRIMARY KEY DEFAULT uuid_generate_v4(), "owner_user_id" uuid NOT NULL, "name" varchar(255) NOT NULL, "trigger" jsonb NOT NULL, "steps" jsonb NOT NULL, "action" jsonb NOT NULL, "required_scope" varchar(63) NULL, "created_at" timestamp with time zone NOT NULL DEFAULT NOW() )"#,
        r#"CREATE TABLE "ai_automation_runs" ( "id" uuid NOT NULL PRIMARY KEY DEFAULT uuid_generate_v4(), "definition_id" uuid NOT NULL, "status" varchar(15) NOT NULL, "submitted_action_ref" uuid NULL, "started_at" timestamp with time zone NOT NULL DEFAULT NOW(), "finished_at" timestamp with time zone NULL, FOREIGN KEY ("definition_id") REFERENCES "ai_automation_definitions" ("id") ON DELETE CASCADE )"#,
        r#"CREATE INDEX "idx_ai_automation_runs_definition" ON "ai_automation_runs" ("definition_id")"#,
        r#"CREATE TABLE "ai_action_audit" ( "id" uuid NOT NULL PRIMARY KEY DEFAULT uuid_generate_v4(), "tenant_id" uuid NOT NULL, "user_id" uuid NOT NULL, "capability" varchar(31) NOT NULL, "action_kind" varchar(31) NOT NULL, "operation_ref" varchar(63) NULL, "lm_invocation_ref" varchar(63) NULL, "created_at" timestamp with time zone NOT NULL DEFAULT NOW() )"#,
        r#"CREATE INDEX "idx_ai_action_audit_tenant" ON "ai_action_audit" ("tenant_id", "created_at")"#,
    ];

    const EXPECTED_DOWN: [&str; 17] = [
        r#"DROP INDEX "idx_ai_action_audit_tenant""#,
        r#"DROP TABLE "ai_action_audit""#,
        r#"DROP INDEX "idx_ai_automation_runs_definition""#,
        r#"DROP TABLE "ai_automation_runs""#,
        r#"DROP TABLE "ai_automation_definitions""#,
        r#"DROP INDEX "idx_ai_chat_turns_session""#,
        r#"DROP TABLE "ai_chat_turns""#,
        r#"DROP TABLE "ai_chat_sessions""#,
        r#"DROP TABLE "ai_reconciliation_proposals""#,
        r#"DROP TABLE "ai_suggestions""#,
        r#"DROP TABLE "tenant_documents""#,
        r#"DROP TABLE "bridge_messages""#,
        r#"DROP INDEX "idx_ledger_accounts""#,
        r#"DROP TABLE "projected_ledger_entries""#,
        r#"DROP TABLE "chart_of_accounts""#,
        r#"DROP INDEX "idx_events_search""#,
        r#"DROP TABLE "events""#,
    ];

    #[test]
    fn migration_name_is_the_ported_revision_slug() {
        assert_eq!(Migration.name(), "m0001_create_tenant_template_tables");
        assert_eq!(Migration.name(), MIGRATION_NAME);
    }

    #[test]
    fn up_ports_every_statement_of_the_legacy_revision_in_order() {
        assert_eq!(up_statements(), EXPECTED_UP);
    }

    #[test]
    fn down_reverses_the_creation_order_and_keeps_the_extension() {
        assert_eq!(down_statements(), EXPECTED_DOWN);

        let down = down_statements().join("\n");
        assert!(!down.contains("DROP EXTENSION"), "{down}");
        assert!(!down.contains("DROP SCHEMA"), "{down}");
    }

    /// The one structural difference from the Global Catalog set: the tenant
    /// template must be schema-agnostic so the same versioned migrations apply
    /// into any pool schema or silo database.
    #[test]
    fn every_object_is_created_unqualified() {
        for statement in up_statements().into_iter().chain(down_statements()) {
            for qualifier in ["global_catalog", "public."] {
                assert!(
                    !statement.contains(qualifier),
                    "the tenant template must be unqualified: {statement}"
                );
            }
            // A schema qualifier renders as `"schema"."object"`, so the
            // three-character sequence `"."` appears iff some name is qualified.
            assert!(
                !statement.contains("\".\""),
                "the tenant template must be unqualified: {statement}"
            );
        }
    }

    /// Requirement 4.11: every monetary column is `NUMERIC(28,4)`.
    #[test]
    fn every_monetary_column_is_numeric_28_4() {
        let up = up_statements();
        for (table, column) in MONETARY_COLUMNS {
            let statement = up
                .iter()
                .find(|statement| statement.starts_with(&format!(r#"CREATE TABLE "{table}""#)))
                .unwrap_or_else(|| panic!("{table} must be created"));
            assert!(
                statement.contains(&format!(r#""{column}" decimal(28, 4)"#)),
                "{table}.{column} must be NUMERIC(28,4): {statement}"
            );
        }
    }

    /// No monetary column may be declared at any other precision or scale, and
    /// no column may be a binary float.
    #[test]
    fn no_monetary_column_is_a_float_or_carries_another_precision() {
        let money_columns: Vec<&str> = MONETARY_COLUMNS.iter().map(|(_, column)| *column).collect();
        for statement in up_statements() {
            let lowered = statement.to_lowercase();
            for forbidden in [" float", " double", " real", "float(", "double precision"] {
                assert!(
                    !lowered.contains(forbidden),
                    "no template column may be a binary float: {statement}"
                );
            }
            for column in &money_columns {
                if let Some(offset) = statement.find(&format!(r#""{column}" decimal("#)) {
                    let declaration = &statement[offset..];
                    assert!(
                        declaration.starts_with(&format!(r#""{column}" decimal(28, 4)"#)),
                        "{column} must be NUMERIC(28,4): {declaration}"
                    );
                }
            }
        }
    }

    /// The advisory confidence score is deliberately not money.
    #[test]
    fn match_confidence_is_the_ported_advisory_precision_and_not_money() {
        assert_eq!(CONFIDENCE_PRECISION, (5, 4));
        assert!(
            !MONETARY_COLUMNS.contains(&("ai_reconciliation_proposals", "match_confidence")),
            "match_confidence is an advisory score, not a monetary column"
        );

        let statement = up_statements()
            .into_iter()
            .find(|statement| {
                statement.starts_with(r#"CREATE TABLE "ai_reconciliation_proposals""#)
            })
            .expect("ai_reconciliation_proposals must be created");
        assert!(statement.contains(r#""match_confidence" decimal(5, 4) NOT NULL"#));
    }

    #[test]
    fn exactly_the_twelve_template_tables_are_created() {
        let up = up_statements();
        let created: Vec<String> = up
            .iter()
            .filter_map(|statement| {
                statement
                    .strip_prefix(r#"CREATE TABLE ""#)
                    .and_then(|rest| rest.split('"').next())
                    .map(str::to_owned)
            })
            .collect();
        assert_eq!(created, TEMPLATE_TABLES);
        assert_eq!(
            TEMPLATE_TABLES.len(),
            12,
            "four ledger tables + tenant_documents + the seven AI tables"
        );
    }

    #[test]
    fn seven_ai_tables_are_created_in_the_legacy_dependency_order() {
        let ai_tables: Vec<&str> = TEMPLATE_TABLES
            .iter()
            .copied()
            .filter(|table| table.starts_with("ai_"))
            .collect();
        assert_eq!(
            ai_tables,
            [
                "ai_suggestions",
                "ai_reconciliation_proposals",
                "ai_chat_sessions",
                "ai_chat_turns",
                "ai_automation_definitions",
                "ai_automation_runs",
                "ai_action_audit",
            ]
        );
    }

    #[test]
    fn foreign_key_parents_precede_their_children() {
        let up = up_statements();
        let position = |table: &str| {
            up.iter()
                .position(|statement| statement.starts_with(&format!(r#"CREATE TABLE "{table}""#)))
                .unwrap_or_else(|| panic!("{table} must be created"))
        };

        assert!(position("chart_of_accounts") < position("projected_ledger_entries"));
        assert!(position("ai_chat_sessions") < position("ai_chat_turns"));
        assert!(position("ai_automation_definitions") < position("ai_automation_runs"));
    }

    #[test]
    fn events_carries_the_bigserial_key_and_both_ported_unique_constraints() {
        let statement = up_statements()
            .into_iter()
            .find(|statement| statement.starts_with(r#"CREATE TABLE "events""#))
            .expect("events must be created");
        assert!(statement.contains(r#""id" bigserial NOT NULL PRIMARY KEY"#));
        assert!(statement.contains(r#""event_id" uuid NOT NULL UNIQUE"#));
        assert!(statement.contains(
            r#"CONSTRAINT "unique_aggregate_version" UNIQUE ("aggregate_id", "version")"#
        ));
    }

    /// The append-only enforcement is the *next* revision's business; this one
    /// creates the table and nothing that constrains mutation of it.
    #[test]
    fn the_base_revision_installs_no_append_only_enforcement() {
        for statement in up_statements() {
            let lowered = statement.to_lowercase();
            for forbidden in ["trigger ", "function", "revoke", "plpgsql"] {
                assert!(
                    !lowered.contains(forbidden),
                    "append-only enforcement belongs to m0002: {statement}"
                );
            }
        }
    }

    #[test]
    fn tenant_documents_keeps_its_frozen_column_names() {
        let statement = up_statements()
            .into_iter()
            .find(|statement| statement.starts_with(r#"CREATE TABLE "tenant_documents""#))
            .expect("tenant_documents must be created");
        assert!(statement.contains(r#""document_id" uuid NOT NULL PRIMARY KEY"#));
        assert!(statement.contains(r#""blob_container" text NOT NULL"#));
        assert!(statement.contains(r#""blob_path" text NOT NULL"#));
        assert!(
            !statement.contains("container\" text NOT NULL, \"key"),
            "the port's column names stay frozen; the vault maps them at the port"
        );
    }
}
