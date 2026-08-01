//! Tenant-scoped reusable copilot automation definitions.

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "ai_automation_definitions")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub owner_user_id: Uuid,
    #[sea_orm(column_type = "String(StringLen::N(255))")]
    pub name: String,
    #[sea_orm(column_type = "JsonBinary")]
    pub trigger: Json,
    #[sea_orm(column_type = "JsonBinary")]
    pub steps: Json,
    #[sea_orm(column_type = "JsonBinary")]
    pub action: Json,
    #[sea_orm(column_type = "String(StringLen::N(63))", nullable)]
    pub required_scope: Option<String>,
    pub created_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(has_many = "super::ai_automation_run::Entity")]
    AiAutomationRun,
}

impl Related<super::ai_automation_run::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::AiAutomationRun.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
