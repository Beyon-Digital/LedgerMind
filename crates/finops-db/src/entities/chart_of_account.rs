//! Tenant-scoped chart of accounts.

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "chart_of_accounts")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    #[sea_orm(column_type = "String(StringLen::N(31))", unique)]
    pub account_number: String,
    #[sea_orm(column_type = "String(StringLen::N(127))")]
    pub account_name: String,
    #[sea_orm(column_type = "String(StringLen::N(63))")]
    pub account_type: String,
    #[sea_orm(column_type = "Decimal(Some((28, 4)))")]
    pub current_balance: Decimal,
    pub is_active: bool,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(has_many = "super::projected_ledger_entry::Entity")]
    ProjectedLedgerEntry,
}

impl Related<super::projected_ledger_entry::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::ProjectedLedgerEntry.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
