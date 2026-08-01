//! Insert-only attribution records for copilot actions.

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "ai_action_audit")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub user_id: Uuid,
    #[sea_orm(column_type = "String(StringLen::N(31))")]
    pub capability: String,
    #[sea_orm(column_type = "String(StringLen::N(31))")]
    pub action_kind: String,
    #[sea_orm(column_type = "String(StringLen::N(63))", nullable)]
    pub operation_ref: Option<String>,
    #[sea_orm(column_type = "String(StringLen::N(63))", nullable)]
    pub lm_invocation_ref: Option<String>,
    pub created_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}
