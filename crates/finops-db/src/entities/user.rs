//! `global_catalog.users` identities.

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "user_role")]
pub enum UserRole {
    #[sea_orm(string_value = "SYSTEM_ADMIN")]
    SystemAdmin,
    #[sea_orm(string_value = "COMPANY_OWNER")]
    CompanyOwner,
    #[sea_orm(string_value = "FINANCE_MANAGER")]
    FinanceManager,
    #[sea_orm(string_value = "DATA_ENTRY")]
    DataEntry,
    #[sea_orm(string_value = "EXTERNAL_AUDITOR")]
    ExternalAuditor,
    #[sea_orm(string_value = "CA_PARTNER")]
    CaPartner,
}

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "users", schema_name = "global_catalog")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    #[sea_orm(column_type = "String(StringLen::N(255))", unique)]
    pub email: String,
    #[sea_orm(column_type = "String(StringLen::N(255))")]
    pub password_hash: String,
    #[sea_orm(column_type = "String(StringLen::N(100))")]
    pub first_name: String,
    #[sea_orm(column_type = "String(StringLen::N(100))")]
    pub last_name: String,
    pub is_active: bool,
    pub created_at: DateTimeWithTimeZone,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(has_many = "super::tenant_assignment::Entity")]
    TenantAssignment,
}

impl Related<super::tenant_assignment::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::TenantAssignment.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}
