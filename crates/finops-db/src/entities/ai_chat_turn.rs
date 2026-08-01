//! Tenant-scoped persisted copilot chat turns.

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "ai_chat_turns")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    pub session_id: Uuid,
    pub turn_index: i32,
    #[sea_orm(column_type = "Text")]
    pub user_message: String,
    #[sea_orm(column_type = "Text")]
    pub assistant_answer: String,
    #[sea_orm(column_type = "String(StringLen::N(63))", nullable)]
    pub proposed_action: Option<String>,
    #[sea_orm(column_type = "String(StringLen::N(31))", nullable)]
    pub action_outcome: Option<String>,
    pub created_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "super::ai_chat_session::Entity",
        from = "Column::SessionId",
        to = "super::ai_chat_session::Column::Id",
        on_update = "NoAction",
        on_delete = "Cascade"
    )]
    AiChatSession,
}

impl Related<super::ai_chat_session::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::AiChatSession.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
