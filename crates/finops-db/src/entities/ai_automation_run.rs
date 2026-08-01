//! Tenant-scoped copilot automation execution records.

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "ai_automation_runs")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub definition_id: Uuid,
    #[sea_orm(column_type = "String(StringLen::N(15))")]
    pub status: String,
    pub submitted_action_ref: Option<Uuid>,
    pub started_at: DateTimeWithTimeZone,
    pub finished_at: Option<DateTimeWithTimeZone>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::ai_automation_definition::Entity",
        from = "Column::DefinitionId",
        to = "super::ai_automation_definition::Column::Id",
        on_update = "NoAction",
        on_delete = "Cascade"
    )]
    AiAutomationDefinition,
}

impl Related<super::ai_automation_definition::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::AiAutomationDefinition.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
