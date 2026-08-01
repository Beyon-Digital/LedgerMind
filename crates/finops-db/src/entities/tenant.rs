//! `global_catalog.tenants` routing records.

use sea_orm::entity::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Enum", enum_name = "tenant_tier")]
pub enum TenantTier {
    #[sea_orm(string_value = "STARTUP_POOL")]
    StartupPool,
    #[sea_orm(string_value = "ENTERPRISE_SILO")]
    EnterpriseSilo,
}

#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "tenants", schema_name = "global_catalog")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: Uuid,
    #[sea_orm(column_type = "String(StringLen::N(255))")]
    pub name: String,
    pub tier: TenantTier,
    #[sea_orm(column_type = "Text", nullable)]
    pub db_connection_string: Option<String>,
    #[sea_orm(column_type = "String(StringLen::N(63))")]
    pub target_schema_name: String,
    #[sea_orm(column_type = "String(StringLen::N(31))")]
    pub region: String,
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
