//! Tenant-scoped copilot chat sessions.

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "ai_chat_sessions")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub owner_user_id: Uuid,
    #[sea_orm(column_type = "String(StringLen::N(255))", nullable)]
    pub title: Option<String>,
    pub created_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(has_many = "super::ai_chat_turn::Entity")]
    AiChatTurn,
}

impl Related<super::ai_chat_turn::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::AiChatTurn.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
