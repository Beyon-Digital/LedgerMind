//! Tenant-scoped double-entry projection rows.

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "projected_ledger_entries")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub source_event_id: Uuid,
    pub journal_entry_id: Uuid,
    pub account_id: Uuid,
    #[sea_orm(column_type = "Decimal(Some((28, 4)))")]
    pub debit_amount: Decimal,
    #[sea_orm(column_type = "Decimal(Some((28, 4)))")]
    pub credit_amount: Decimal,
    #[sea_orm(column_type = "Text", nullable)]
    pub description: Option<String>,
    pub posted_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::chart_of_account::Entity",
        from = "Column::AccountId",
        to = "super::chart_of_account::Column::Id",
        on_update = "NoAction",
        on_delete = "NoAction"
    )]
    ChartOfAccount,
}

impl Related<super::chart_of_account::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::ChartOfAccount.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
