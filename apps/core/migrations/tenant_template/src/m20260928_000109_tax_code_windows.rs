//! Effective-window columns on `tax_codes`: pack materialization stamps
//! each code's in-force dates (`effective_from`/`effective_to`,
//! `YYYY-MM-DD`) so posting-time enforcement (`expand_taxed_entry`) reads
//! the row, not the descriptor — hand-authored codes may set the same
//! fields. NULL = no bound.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(TaxCodes::Table)
                    .add_column(
                        ColumnDef::new(TaxCodes::EffectiveFrom)
                            .string_len(10)
                            .null(),
                    )
                    .add_column(ColumnDef::new(TaxCodes::EffectiveTo).string_len(10).null())
                    .to_owned(),
            )
            .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .alter_table(
                Table::alter()
                    .table(TaxCodes::Table)
                    .drop_column(TaxCodes::EffectiveFrom)
                    .drop_column(TaxCodes::EffectiveTo)
                    .to_owned(),
            )
            .await
    }
}

#[derive(DeriveIden)]
enum TaxCodes {
    Table,
    EffectiveFrom,
    EffectiveTo,
}
