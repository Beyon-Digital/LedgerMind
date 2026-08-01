//! Tenant-scoped advisory suggestions.

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "ai_suggestions")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    #[sea_orm(column_type = "String(StringLen::N(31))")]
    pub capability: String,
    #[sea_orm(column_type = "String(StringLen::N(31))")]
    pub suggestion_type: String,
    pub created_by_user_id: Uuid,
    #[sea_orm(column_type = "JsonBinary")]
    pub payload: Json,
    #[sea_orm(column_type = "Decimal(Some((28, 4)))", nullable)]
    pub proposed_amount: Option<Decimal>,
    #[sea_orm(column_type = "String(StringLen::N(15))")]
    pub status: String,
    pub created_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
