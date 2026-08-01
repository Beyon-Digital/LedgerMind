//! Tenant-scoped advisory reconciliation proposals.

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "ai_reconciliation_proposals")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub bank_transaction_id: Uuid,
    pub matched_system_entity_id: Uuid,
    #[sea_orm(column_type = "Decimal(Some((5, 4)))")]
    pub match_confidence: Decimal,
    #[sea_orm(column_type = "Decimal(Some((28, 4)))", nullable)]
    pub proposed_amount: Option<Decimal>,
    pub created_by_user_id: Uuid,
    #[sea_orm(column_type = "String(StringLen::N(15))")]
    pub outcome: String,
    pub created_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
