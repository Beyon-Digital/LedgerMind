//! SeaORM mappings for the frozen Legacy PostgreSQL schema.
//!
//! Global Catalog entities are schema-qualified so they remain resolvable under
//! the tenant pool's empty `search_path`. Tenant entities deliberately have no
//! schema qualifier and resolve only through a transaction-scoped search path.
//!
//! Most tenant entity modules are crate-private by design and are consumed by
//! transaction-only repositories incrementally as those repositories land.
#![allow(dead_code)]

pub(crate) mod ai_action_audit;
pub(crate) mod ai_automation_definition;
pub(crate) mod ai_automation_run;
pub(crate) mod ai_chat_session;
pub(crate) mod ai_chat_turn;
pub(crate) mod ai_reconciliation_proposal;
pub(crate) mod ai_suggestion;
pub(crate) mod bridge_message;
pub(crate) mod chart_of_account;
pub(crate) mod event;
pub mod internal_dm;
pub(crate) mod projected_ledger_entry;
pub mod tenant;
pub mod tenant_assignment;
pub(crate) mod tenant_document;
pub mod user;

use sea_orm::EntityTrait;

/// Application-level mutation capability of an entity.
///
/// Repository mutation helpers must bind to [`InsertableEntity`] or
/// [`MutableEntity`] rather than to `EntityTrait` directly. This keeps the
/// append-only entities out of generic update/delete paths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntityAccessMode {
    ReadOnly,
    InsertOnly,
    ReadWrite,
}

pub trait EntityAccess: EntityTrait {
    const ACCESS: EntityAccessMode;
}

/// Marker for entities accepted by repository insert helpers.
pub trait InsertableEntity: EntityAccess {}

/// Marker for entities accepted by repository update/delete helpers.
pub trait MutableEntity: InsertableEntity {}

macro_rules! read_write_entity {
    ($entity:path) => {
        impl EntityAccess for $entity {
            const ACCESS: EntityAccessMode = EntityAccessMode::ReadWrite;
        }
        impl InsertableEntity for $entity {}
        impl MutableEntity for $entity {}
    };
}

read_write_entity!(tenant::Entity);
read_write_entity!(user::Entity);
read_write_entity!(tenant_assignment::Entity);
read_write_entity!(internal_dm::Entity);
read_write_entity!(chart_of_account::Entity);
read_write_entity!(projected_ledger_entry::Entity);
read_write_entity!(bridge_message::Entity);
read_write_entity!(tenant_document::Entity);
read_write_entity!(ai_suggestion::Entity);
read_write_entity!(ai_reconciliation_proposal::Entity);
read_write_entity!(ai_chat_session::Entity);
read_write_entity!(ai_chat_turn::Entity);
read_write_entity!(ai_automation_definition::Entity);
read_write_entity!(ai_automation_run::Entity);

impl EntityAccess for event::Entity {
    const ACCESS: EntityAccessMode = EntityAccessMode::ReadOnly;
}

impl EntityAccess for ai_action_audit::Entity {
    const ACCESS: EntityAccessMode = EntityAccessMode::InsertOnly;
}
impl InsertableEntity for ai_action_audit::Entity {}

#[cfg(test)]
mod tests {
    use sea_orm::{ColumnTrait, DbBackend, EntityName, EntityTrait, Iterable, QueryTrait};

    use super::*;

    fn select_sql<E: EntityTrait>() -> String {
        E::find().build(DbBackend::Postgres).to_string()
    }

    #[test]
    fn global_catalog_tables_are_qualified_and_tenant_tables_are_not() {
        for sql in [
            select_sql::<tenant::Entity>(),
            select_sql::<user::Entity>(),
            select_sql::<tenant_assignment::Entity>(),
            select_sql::<internal_dm::Entity>(),
        ] {
            assert!(sql.contains("FROM \"global_catalog\"."), "{sql}");
        }

        for sql in [
            select_sql::<event::Entity>(),
            select_sql::<chart_of_account::Entity>(),
            select_sql::<projected_ledger_entry::Entity>(),
            select_sql::<bridge_message::Entity>(),
            select_sql::<tenant_document::Entity>(),
            select_sql::<ai_suggestion::Entity>(),
            select_sql::<ai_reconciliation_proposal::Entity>(),
            select_sql::<ai_chat_session::Entity>(),
            select_sql::<ai_chat_turn::Entity>(),
            select_sql::<ai_automation_definition::Entity>(),
            select_sql::<ai_automation_run::Entity>(),
            select_sql::<ai_action_audit::Entity>(),
        ] {
            assert!(!sql.contains("FROM \"global_catalog\"."), "{sql}");
            assert!(!sql.contains("FROM \"public\"."), "{sql}");
        }
    }

    #[test]
    fn table_inventory_and_column_counts_match_the_legacy_models() {
        let inventory = [
            (tenant::Entity.table_name(), tenant::Column::iter().count()),
            (user::Entity.table_name(), user::Column::iter().count()),
            (
                tenant_assignment::Entity.table_name(),
                tenant_assignment::Column::iter().count(),
            ),
            (
                internal_dm::Entity.table_name(),
                internal_dm::Column::iter().count(),
            ),
            (event::Entity.table_name(), event::Column::iter().count()),
            (
                chart_of_account::Entity.table_name(),
                chart_of_account::Column::iter().count(),
            ),
            (
                projected_ledger_entry::Entity.table_name(),
                projected_ledger_entry::Column::iter().count(),
            ),
            (
                bridge_message::Entity.table_name(),
                bridge_message::Column::iter().count(),
            ),
            (
                tenant_document::Entity.table_name(),
                tenant_document::Column::iter().count(),
            ),
            (
                ai_suggestion::Entity.table_name(),
                ai_suggestion::Column::iter().count(),
            ),
            (
                ai_reconciliation_proposal::Entity.table_name(),
                ai_reconciliation_proposal::Column::iter().count(),
            ),
            (
                ai_chat_session::Entity.table_name(),
                ai_chat_session::Column::iter().count(),
            ),
            (
                ai_chat_turn::Entity.table_name(),
                ai_chat_turn::Column::iter().count(),
            ),
            (
                ai_automation_definition::Entity.table_name(),
                ai_automation_definition::Column::iter().count(),
            ),
            (
                ai_automation_run::Entity.table_name(),
                ai_automation_run::Column::iter().count(),
            ),
            (
                ai_action_audit::Entity.table_name(),
                ai_action_audit::Column::iter().count(),
            ),
        ];

        assert_eq!(
            inventory,
            [
                ("tenants", 7),
                ("users", 7),
                ("tenant_assignments", 6),
                ("internal_dms", 6),
                ("events", 9),
                ("chart_of_accounts", 6),
                ("projected_ledger_entries", 8),
                ("bridge_messages", 7),
                ("tenant_documents", 4),
                ("ai_suggestions", 8),
                ("ai_reconciliation_proposals", 8),
                ("ai_chat_sessions", 4),
                ("ai_chat_turns", 8),
                ("ai_automation_definitions", 8),
                ("ai_automation_runs", 6),
                ("ai_action_audit", 8),
            ]
        );
    }

    #[test]
    fn decimal_metadata_retains_legacy_precision_and_scale() {
        let money = [
            chart_of_account::Column::CurrentBalance.def(),
            projected_ledger_entry::Column::DebitAmount.def(),
            projected_ledger_entry::Column::CreditAmount.def(),
            ai_suggestion::Column::ProposedAmount.def(),
            ai_reconciliation_proposal::Column::ProposedAmount.def(),
        ];
        for definition in money {
            assert!(format!("{definition:?}").contains("Decimal(Some((28, 4)))"));
        }
        assert!(
            format!(
                "{:?}",
                ai_reconciliation_proposal::Column::MatchConfidence.def()
            )
            .contains("Decimal(Some((5, 4)))")
        );
    }

    #[test]
    fn append_only_access_modes_are_explicit() {
        assert_eq!(event::Entity::ACCESS, EntityAccessMode::ReadOnly);
        assert_eq!(
            ai_action_audit::Entity::ACCESS,
            EntityAccessMode::InsertOnly
        );
        assert_eq!(tenant::Entity::ACCESS, EntityAccessMode::ReadWrite);
    }
}
