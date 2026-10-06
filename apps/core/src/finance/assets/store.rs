//! Row helpers over the `fa_*` tables — typed inserts, guarded loads, and
//! lifecycle transitions. All SQL is parameterized; every money column is
//! bound as `NUMERIC(28,4)` text.

use sea_orm::{ConnectionTrait, DatabaseTransaction, Statement};
use uuid::Uuid;

use crate::finance::commands::digest;
use crate::finance::context::AccountingDate;

use super::error::AssetsError;
use super::types::{
    AssetRow, AssetStatus, DeferralKind, DeferralRow, DeferralStatus, EventKind, LeaseProfileRow,
    LeaseRow, LeaseStatus, LinkKind, OccurrenceKind, OccurrenceRow, OccurrenceStatus,
    ProfileStatus, ScheduleRow, ScheduleStatus, ScheduleVersionRow, SubjectKind,
};

fn get_uuid(row: &sea_orm::QueryResult, col: &str) -> Result<Uuid, AssetsError> {
    let s: String = row
        .try_get("", col)
        .map_err(|e| AssetsError::retryable(format!("decode:{col}:{e}")))?;
    Uuid::parse_str(&s).map_err(|_| AssetsError::retryable(format!("uuid_decode:{col}")))
}

fn opt_uuid(row: &sea_orm::QueryResult, col: &str) -> Result<Option<Uuid>, AssetsError> {
    let s: Option<String> = row
        .try_get("", col)
        .map_err(|e| AssetsError::retryable(format!("decode:{col}:{e}")))?;
    match s {
        Some(v) => Uuid::parse_str(&v)
            .map(Some)
            .map_err(|_| AssetsError::retryable(format!("uuid_decode:{col}"))),
        None => Ok(None),
    }
}

fn uuid_param(id: &Uuid) -> sea_orm::Value {
    id.to_string().into()
}

fn get_date(row: &sea_orm::QueryResult, col: &str) -> Result<AccountingDate, AssetsError> {
    let s: String = row
        .try_get("", col)
        .map_err(|e| AssetsError::retryable(format!("decode:{col}:{e}")))?;
    AccountingDate::parse(&s[..10])
        .map_err(|_| AssetsError::retryable(format!("date_decode:{col}")))
}

fn get_i64(row: &sea_orm::QueryResult, col: &str) -> Result<i64, AssetsError> {
    let s: String = row
        .try_get("", col)
        .map_err(|e| AssetsError::retryable(format!("decode:{col}:{e}")))?;
    s.parse::<i64>()
        .map_err(|_| AssetsError::retryable(format!("i64_decode:{col}")))
}

// ---------------------------------------------------------------------------
// Assets
// ---------------------------------------------------------------------------

const ASSET_COLS: &str = "asset_id::text, entity_id::text, code, status, \
    cost::text, residual_value::text, currency, capitalization_date::text, \
    asset_account, expense_account, acc_dep_account, \
    acquisition_journal_id::text, disposal_journal_id::text, row_version::text";

fn row_to_asset(row: &sea_orm::QueryResult) -> Result<AssetRow, AssetsError> {
    let status: String = row
        .try_get("", "status")
        .map_err(|e| AssetsError::retryable(format!("decode:status:{e}")))?;
    Ok(AssetRow {
        asset_id: get_uuid(row, "asset_id")?,
        entity_id: get_uuid(row, "entity_id")?,
        code: row
            .try_get("", "code")
            .map_err(|e| AssetsError::retryable(format!("decode:code:{e}")))?,
        status: AssetStatus::parse(&status)
            .ok_or_else(|| AssetsError::retryable("asset_status_decode"))?,
        cost: row
            .try_get("", "cost")
            .map_err(|e| AssetsError::retryable(format!("decode:cost:{e}")))?,
        residual_value: row
            .try_get("", "residual_value")
            .map_err(|e| AssetsError::retryable(format!("decode:residual:{e}")))?,
        currency: row
            .try_get("", "currency")
            .map_err(|e| AssetsError::retryable(format!("decode:currency:{e}")))?,
        capitalization_date: get_date(row, "capitalization_date")?,
        asset_account: row
            .try_get("", "asset_account")
            .map_err(|e| AssetsError::retryable(format!("decode:asset_account:{e}")))?,
        expense_account: row
            .try_get("", "expense_account")
            .map_err(|e| AssetsError::retryable(format!("decode:expense_account:{e}")))?,
        acc_dep_account: row
            .try_get("", "acc_dep_account")
            .map_err(|e| AssetsError::retryable(format!("decode:acc_dep_account:{e}")))?,
        acquisition_journal_id: opt_uuid(row, "acquisition_journal_id")?,
        disposal_journal_id: opt_uuid(row, "disposal_journal_id")?,
        row_version: get_i64(row, "row_version")?,
    })
}

/// Fetch an asset row `FOR UPDATE` — the serialized write path.
pub async fn lock_asset(
    tx: &DatabaseTransaction,
    asset_id: Uuid,
) -> Result<Option<AssetRow>, AssetsError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            format!("SELECT {ASSET_COLS} FROM fa_assets WHERE asset_id = $1::uuid FOR UPDATE"),
            [uuid_param(&asset_id)],
        ))
        .await
        .map_err(AssetsError::storage)?;
    row.map(|r| row_to_asset(&r)).transpose()
}

/// Insert the asset register row.
#[allow(clippy::too_many_arguments)]
pub async fn insert_asset(
    tx: &DatabaseTransaction,
    asset_id: Uuid,
    entity_id: Uuid,
    spec: &super::types::AssetRegisterSpec,
    command_id: Uuid,
    principal: &str,
) -> Result<(), AssetsError> {
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO fa_assets \
         (asset_id, entity_id, code, description, asset_class, \
          acquisition_source_kind, acquisition_source_id, acquisition_date, \
          capitalization_date, location, custodian, cost, residual_value, \
          currency, useful_life_months, method, asset_account, expense_account, \
          acc_dep_account, status, created_command_id, created_by_kind, created_by_id) \
         VALUES ($1::uuid,$2::uuid,$3,$4,$5,$6,$7,$8::date,$9::date,$10,$11,\
         $12::numeric,$13::numeric,$14,$15,$16,$17,$18,$19,'REGISTERED',$20::uuid,'USER',$21::uuid)",
        vec![
            uuid_param(&asset_id),
            uuid_param(&entity_id),
            spec.code.clone().into(),
            spec.description.clone().into(),
            spec.asset_class.clone().into(),
            spec.acquisition_source_kind.clone().into(),
            spec.acquisition_source_id.clone().into(),
            spec.acquisition_date.to_db_string().into(),
            spec.capitalization_date.to_db_string().into(),
            spec.location.clone().into(),
            spec.custodian.clone().into(),
            spec.cost.clone().into(),
            spec.residual_value.clone().into(),
            spec.currency.clone().into(),
            spec.useful_life_months.into(),
            spec.method.clone().into(),
            spec.asset_account.clone().into(),
            spec.expense_account.clone().into(),
            spec.acc_dep_account.clone().into(),
            uuid_param(&command_id),
            Uuid::parse_str(principal)
                .unwrap_or_else(|_| Uuid::nil())
                .to_string()
                .into(),
        ],
    ))
    .await
    .map_err(AssetsError::storage)?;
    Ok(())
}

/// Insert one component row.
#[allow(clippy::too_many_arguments)]
pub async fn insert_component(
    tx: &DatabaseTransaction,
    asset_id: Uuid,
    entity_id: Uuid,
    ordinal: i32,
    spec: &super::types::ComponentSpec,
    command_id: Uuid,
) -> Result<(), AssetsError> {
    let component_id = {
        let d = digest::sha256(
            format!(
                "ledgermind/finance/fa-component/v1\0{asset_id}:{ordinal}:{}",
                spec.code
            )
            .as_bytes(),
        );
        let mut b = [0u8; 16];
        b.copy_from_slice(&d[..16]);
        Uuid::from_bytes(b)
    };
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO fa_asset_components \
         (component_id, asset_id, entity_id, code, description, ordinal, cost, \
          residual_value, useful_life_months, created_command_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5,$6,$7::numeric,$8::numeric,$9,$10::uuid)",
        vec![
            uuid_param(&component_id),
            uuid_param(&asset_id),
            uuid_param(&entity_id),
            spec.code.clone().into(),
            spec.description.clone().into(),
            ordinal.into(),
            spec.cost.clone().into(),
            spec.residual_value.clone().into(),
            spec.useful_life_months.into(),
            uuid_param(&command_id),
        ],
    ))
    .await
    .map_err(AssetsError::storage)?;
    Ok(())
}

/// Flip REGISTERED → CAPITALIZED under the row guard.
pub async fn capitalize_asset(
    tx: &DatabaseTransaction,
    asset_id: Uuid,
    acquisition_journal_id: Uuid,
    expected_version: i64,
) -> Result<(), AssetsError> {
    let row = tx
        .execute(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "UPDATE fa_assets SET status = 'CAPITALIZED', \
             acquisition_journal_id = $2::uuid, updated_at = NOW(), \
             row_version = row_version + 1 \
             WHERE asset_id = $1::uuid AND row_version = $3::bigint \
             AND status = 'REGISTERED'",
            vec![
                uuid_param(&asset_id),
                uuid_param(&acquisition_journal_id),
                expected_version.into(),
            ],
        ))
        .await
        .map_err(AssetsError::storage)?;
    if row.rows_affected() == 0 {
        return Err(AssetsError::version_conflict("fa_assets", asset_id));
    }
    Ok(())
}

/// Flip → DISPOSED under the row guard.
pub async fn dispose_asset(
    tx: &DatabaseTransaction,
    asset_id: Uuid,
    expected_version: i64,
) -> Result<(), AssetsError> {
    let row = tx
        .execute(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "UPDATE fa_assets SET status = 'DISPOSED', disposed_at = NOW(), \
             updated_at = NOW(), row_version = row_version + 1 \
             WHERE asset_id = $1::uuid AND row_version = $2::bigint \
             AND status IN ('REGISTERED','CAPITALIZED')",
            vec![uuid_param(&asset_id), expected_version.into()],
        ))
        .await
        .map_err(AssetsError::storage)?;
    if row.rows_affected() == 0 {
        return Err(AssetsError::version_conflict("fa_assets", asset_id));
    }
    Ok(())
}

/// The accumulated depreciation + impairment total posted against an
/// asset, in the asset's currency — posted charge occurrences deduped per
/// fiscal period (each book posts the same source amount) plus impairment
/// amounts deduped per impairing command (one link row per book).
pub async fn asset_accumulated(
    tx: &DatabaseTransaction,
    asset_id: Uuid,
) -> Result<rust_decimal::Decimal, AssetsError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT COALESCE(SUM(amount),0)::text AS dep FROM \
             (SELECT DISTINCT ON (o.fiscal_period_id) o.amount \
              FROM fa_schedule_occurrences o \
              JOIN fa_schedules s ON s.schedule_id = o.schedule_id \
              WHERE s.subject_id = $1::uuid AND s.subject_kind = 'ASSET' \
              AND o.status = 'POSTED' AND o.kind = 'CHARGE') per_period",
            [uuid_param(&asset_id)],
        ))
        .await
        .map_err(AssetsError::storage)?
        .ok_or_else(|| AssetsError::dependency("accumulated_missing"))?;
    let dep: String = row.try_get("", "dep").map_err(AssetsError::storage)?;
    let dep: rust_decimal::Decimal = dep
        .parse()
        .map_err(|_| AssetsError::retryable("accumulated_decode"))?;
    let imp_row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT COALESCE(SUM(amount),0)::text AS imp FROM \
             (SELECT DISTINCT ON (command_id) amount FROM fa_journal_links \
              WHERE subject_id = $1::uuid AND subject_kind = 'ASSET' \
              AND link_kind = 'IMPAIRMENT') per_command",
            [uuid_param(&asset_id)],
        ))
        .await
        .map_err(AssetsError::storage)?
        .ok_or_else(|| AssetsError::dependency("impairment_missing"))?;
    let imp: String = imp_row.try_get("", "imp").map_err(AssetsError::storage)?;
    let imp: rust_decimal::Decimal = imp
        .parse()
        .map_err(|_| AssetsError::retryable("impairment_decode"))?;
    Ok(dep + imp)
}

// ---------------------------------------------------------------------------
// Deferrals
// ---------------------------------------------------------------------------

const DEFERRAL_COLS: &str = "deferral_id::text, entity_id::text, kind, code, status, \
    total_amount::text, currency, start_date::text, period_months::text, \
    balance_account, expense_account, row_version::text";

fn row_to_deferral(row: &sea_orm::QueryResult) -> Result<DeferralRow, AssetsError> {
    let kind: String = row
        .try_get("", "kind")
        .map_err(|e| AssetsError::retryable(format!("decode:kind:{e}")))?;
    let status: String = row
        .try_get("", "status")
        .map_err(|e| AssetsError::retryable(format!("decode:status:{e}")))?;
    Ok(DeferralRow {
        deferral_id: get_uuid(row, "deferral_id")?,
        entity_id: get_uuid(row, "entity_id")?,
        kind: DeferralKind::parse(&kind)
            .ok_or_else(|| AssetsError::retryable("deferral_kind_decode"))?,
        code: row
            .try_get("", "code")
            .map_err(|e| AssetsError::retryable(format!("decode:code:{e}")))?,
        status: DeferralStatus::parse(&status)
            .ok_or_else(|| AssetsError::retryable("deferral_status_decode"))?,
        total_amount: row
            .try_get("", "total_amount")
            .map_err(|e| AssetsError::retryable(format!("decode:total:{e}")))?,
        currency: row
            .try_get("", "currency")
            .map_err(|e| AssetsError::retryable(format!("decode:currency:{e}")))?,
        start_date: get_date(row, "start_date")?,
        period_months: get_i64(row, "period_months")? as i32,
        balance_account: row
            .try_get("", "balance_account")
            .map_err(|e| AssetsError::retryable(format!("decode:balance_account:{e}")))?,
        expense_account: row
            .try_get("", "expense_account")
            .map_err(|e| AssetsError::retryable(format!("decode:expense_account:{e}")))?,
        row_version: get_i64(row, "row_version")?,
    })
}

/// Fetch a deferral `FOR UPDATE`.
pub async fn lock_deferral(
    tx: &DatabaseTransaction,
    deferral_id: Uuid,
) -> Result<Option<DeferralRow>, AssetsError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT {DEFERRAL_COLS} FROM fa_deferrals WHERE deferral_id = $1::uuid FOR UPDATE"
            ),
            [uuid_param(&deferral_id)],
        ))
        .await
        .map_err(AssetsError::storage)?;
    row.map(|r| row_to_deferral(&r)).transpose()
}

/// Insert the deferral row.
pub async fn insert_deferral(
    tx: &DatabaseTransaction,
    deferral_id: Uuid,
    entity_id: Uuid,
    spec: &super::types::DeferralSpec,
    command_id: Uuid,
    principal: &str,
) -> Result<(), AssetsError> {
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO fa_deferrals \
         (deferral_id, entity_id, kind, code, description, source_kind, source_id, \
          total_amount, currency, start_date, period_months, allocation_basis, \
          balance_account, expense_account, status, created_command_id, \
          created_by_kind, created_by_id) \
         VALUES ($1::uuid,$2::uuid,$3,$4,$5,$6,$7,$8::numeric,$9,$10::date,$11,$12,\
         $13,$14,'ACTIVE',$15::uuid,'USER',$16::uuid)",
        vec![
            uuid_param(&deferral_id),
            uuid_param(&entity_id),
            spec.kind.clone().into(),
            spec.code.clone().into(),
            spec.description.clone().into(),
            spec.source_kind.clone().into(),
            spec.source_id.clone().into(),
            spec.total_amount.clone().into(),
            spec.currency.clone().into(),
            spec.start_date.to_db_string().into(),
            spec.period_months.into(),
            spec.allocation_basis.clone().into(),
            spec.balance_account.clone().into(),
            spec.expense_account.clone().into(),
            uuid_param(&command_id),
            Uuid::parse_str(principal)
                .unwrap_or_else(|_| Uuid::nil())
                .to_string()
                .into(),
        ],
    ))
    .await
    .map_err(AssetsError::storage)?;
    Ok(())
}

/// Flip a deferral's status (ACTIVE → COMPLETE | SETTLED) under the row guard.
pub async fn deferral_transition(
    tx: &DatabaseTransaction,
    deferral_id: Uuid,
    to: DeferralStatus,
    expected_version: i64,
    settlement_journal: Option<Uuid>,
) -> Result<(), AssetsError> {
    let row = tx
        .execute(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "UPDATE fa_deferrals SET status = $2, \
             settlement_journal_id = COALESCE($4::uuid, settlement_journal_id), \
             updated_at = NOW(), row_version = row_version + 1 \
             WHERE deferral_id = $1::uuid AND row_version = $3::bigint",
            vec![
                uuid_param(&deferral_id),
                to.as_str().into(),
                expected_version.into(),
                settlement_journal.map(|u| u.to_string()).into(),
            ],
        ))
        .await
        .map_err(AssetsError::storage)?;
    if row.rows_affected() == 0 {
        return Err(AssetsError::version_conflict("fa_deferrals", deferral_id));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Schedules + versions
// ---------------------------------------------------------------------------

const SCHEDULE_COLS: &str = "schedule_id::text, entity_id::text, subject_kind, \
    subject_id::text, source_kind, status, current_version::text, row_version::text";

fn row_to_schedule(row: &sea_orm::QueryResult) -> Result<ScheduleRow, AssetsError> {
    let kind: String = row
        .try_get("", "subject_kind")
        .map_err(|e| AssetsError::retryable(format!("decode:kind:{e}")))?;
    let status: String = row
        .try_get("", "status")
        .map_err(|e| AssetsError::retryable(format!("decode:status:{e}")))?;
    Ok(ScheduleRow {
        schedule_id: get_uuid(row, "schedule_id")?,
        entity_id: get_uuid(row, "entity_id")?,
        subject_kind: SubjectKind::parse(&kind)
            .ok_or_else(|| AssetsError::retryable("subject_kind_decode"))?,
        subject_id: get_uuid(row, "subject_id")?,
        source_kind: row
            .try_get("", "source_kind")
            .map_err(|e| AssetsError::retryable(format!("decode:source_kind:{e}")))?,
        status: ScheduleStatus::parse(&status)
            .ok_or_else(|| AssetsError::retryable("schedule_status_decode"))?,
        current_version: get_i64(row, "current_version")?,
        row_version: get_i64(row, "row_version")?,
    })
}

/// Fetch a schedule `FOR UPDATE`.
pub async fn lock_schedule(
    tx: &DatabaseTransaction,
    schedule_id: Uuid,
) -> Result<Option<ScheduleRow>, AssetsError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT {SCHEDULE_COLS} FROM fa_schedules WHERE schedule_id = $1::uuid FOR UPDATE"
            ),
            [uuid_param(&schedule_id)],
        ))
        .await
        .map_err(AssetsError::storage)?;
    row.map(|r| row_to_schedule(&r)).transpose()
}

/// Status-filtered keyset read — inspectors/pickers discover schedules
/// without a pasted UUID.
pub async fn list_schedules(
    tx: &DatabaseTransaction,
    status: Option<&str>,
    cursor: Option<&str>,
    limit: i64,
) -> Result<Vec<ScheduleRow>, AssetsError> {
    let mut sql = format!("SELECT {SCHEDULE_COLS} FROM fa_schedules WHERE true");
    let mut params: Vec<sea_orm::Value> = Vec::new();
    let mut i = 1;
    if let Some(s) = status {
        sql += &format!(" AND status = ${i}");
        params.push(s.to_string().into());
        i += 1;
    }
    if let Some(c) = cursor {
        sql += &format!(" AND schedule_id::text > ${i}");
        params.push(c.to_string().into());
        i += 1;
    }
    sql += &format!(" ORDER BY schedule_id LIMIT ${i}");
    params.push(limit.clamp(1, 200).into());
    tx.query_all(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        sql,
        params,
    ))
    .await
    .map_err(AssetsError::storage)?
    .iter()
    .map(row_to_schedule)
    .collect()
}

/// The schedule owning a subject.
pub async fn schedule_for_subject(
    tx: &DatabaseTransaction,
    subject_kind: SubjectKind,
    subject_id: Uuid,
) -> Result<Option<ScheduleRow>, AssetsError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT {SCHEDULE_COLS} FROM fa_schedules \
                 WHERE subject_kind = $1 AND subject_id = $2::uuid"
            ),
            [subject_kind.as_str().into(), uuid_param(&subject_id)],
        ))
        .await
        .map_err(AssetsError::storage)?;
    row.map(|r| row_to_schedule(&r)).transpose()
}

/// Insert the schedule header.
#[allow(clippy::too_many_arguments)]
pub async fn insert_schedule(
    tx: &DatabaseTransaction,
    schedule_id: Uuid,
    entity_id: Uuid,
    subject_kind: SubjectKind,
    subject_id: Uuid,
    source_kind: &str,
    command_id: Uuid,
    principal: &str,
) -> Result<(), AssetsError> {
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO fa_schedules \
         (schedule_id, entity_id, subject_kind, subject_id, source_kind, status, \
          current_version, created_command_id, created_by_kind, created_by_id) \
         VALUES ($1::uuid,$2::uuid,$3,$4::uuid,$5,'ACTIVE',1,$6::uuid,'USER',$7::uuid)",
        vec![
            uuid_param(&schedule_id),
            uuid_param(&entity_id),
            subject_kind.as_str().into(),
            uuid_param(&subject_id),
            source_kind.into(),
            uuid_param(&command_id),
            Uuid::parse_str(principal)
                .unwrap_or_else(|_| Uuid::nil())
                .to_string()
                .into(),
        ],
    ))
    .await
    .map_err(AssetsError::storage)?;
    Ok(())
}

/// Insert one immutable schedule version.
#[allow(clippy::too_many_arguments)]
pub async fn insert_version(
    tx: &DatabaseTransaction,
    schedule_version_id: Uuid,
    schedule_id: Uuid,
    entity_id: Uuid,
    version: i64,
    effective_from: &AccountingDate,
    method: &str,
    spec: &serde_json::Value,
    spec_digest: &str,
    treatment_map_id: Option<Uuid>,
    approval_id: Option<Uuid>,
    command_id: Uuid,
    principal: &str,
) -> Result<(), AssetsError> {
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO fa_schedule_versions \
         (schedule_version_id, schedule_id, entity_id, version, effective_from, \
          method, spec, spec_digest, treatment_map_id, approval_id, \
          created_command_id, created_by_kind, created_by_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5::date,$6,$7::jsonb,$8,$9::uuid,$10::uuid,\
         $11::uuid,'USER',$12::uuid)",
        vec![
            uuid_param(&schedule_version_id),
            uuid_param(&schedule_id),
            uuid_param(&entity_id),
            version.into(),
            effective_from.to_db_string().into(),
            method.into(),
            spec.to_string().into(),
            spec_digest.into(),
            treatment_map_id.map(|u| u.to_string()).into(),
            approval_id.map(|u| u.to_string()).into(),
            uuid_param(&command_id),
            Uuid::parse_str(principal)
                .unwrap_or_else(|_| Uuid::nil())
                .to_string()
                .into(),
        ],
    ))
    .await
    .map_err(AssetsError::storage)?;
    Ok(())
}

/// Fetch a schedule version by id.
pub async fn get_version(
    tx: &DatabaseTransaction,
    schedule_version_id: Uuid,
) -> Result<Option<ScheduleVersionRow>, AssetsError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT schedule_version_id::text, schedule_id::text, entity_id::text, \
             version::text, effective_from::text, method, spec::text, spec_digest, \
             approval_id::text FROM fa_schedule_versions \
             WHERE schedule_version_id = $1::uuid",
            [uuid_param(&schedule_version_id)],
        ))
        .await
        .map_err(AssetsError::storage)?;
    row.map(|r| row_to_version(&r)).transpose()
}

/// The current (max version) row for a schedule.
pub async fn current_version(
    tx: &DatabaseTransaction,
    schedule_id: Uuid,
) -> Result<Option<ScheduleVersionRow>, AssetsError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT schedule_version_id::text, schedule_id::text, entity_id::text, \
             version::text, effective_from::text, method, spec::text, spec_digest, \
             approval_id::text FROM fa_schedule_versions \
             WHERE schedule_id = $1::uuid ORDER BY version DESC LIMIT 1",
            [uuid_param(&schedule_id)],
        ))
        .await
        .map_err(AssetsError::storage)?;
    row.map(|r| row_to_version(&r)).transpose()
}

fn row_to_version(row: &sea_orm::QueryResult) -> Result<ScheduleVersionRow, AssetsError> {
    let spec_text: String = row
        .try_get("", "spec")
        .map_err(|e| AssetsError::retryable(format!("decode:spec:{e}")))?;
    Ok(ScheduleVersionRow {
        schedule_version_id: get_uuid(row, "schedule_version_id")?,
        schedule_id: get_uuid(row, "schedule_id")?,
        entity_id: get_uuid(row, "entity_id")?,
        version: get_i64(row, "version")?,
        effective_from: get_date(row, "effective_from")?,
        method: row
            .try_get("", "method")
            .map_err(|e| AssetsError::retryable(format!("decode:method:{e}")))?,
        spec: serde_json::from_str(&spec_text)
            .map_err(|_| AssetsError::retryable("spec_json_decode"))?,
        spec_digest: row
            .try_get("", "spec_digest")
            .map_err(|e| AssetsError::retryable(format!("decode:spec_digest:{e}")))?,
        approval_id: opt_uuid(row, "approval_id")?,
    })
}

/// Bump the schedule's current_version / status under the row guard.
pub async fn advance_schedule(
    tx: &DatabaseTransaction,
    schedule_id: Uuid,
    expected_version: i64,
    current_version: Option<i64>,
    status: Option<ScheduleStatus>,
) -> Result<(), AssetsError> {
    let row = tx
        .execute(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "UPDATE fa_schedules SET \
             current_version = COALESCE($3::bigint, current_version), \
             status = COALESCE($4, status), updated_at = NOW(), \
             row_version = row_version + 1 \
             WHERE schedule_id = $1::uuid AND row_version = $2::bigint",
            vec![
                uuid_param(&schedule_id),
                expected_version.into(),
                current_version.into(),
                status.map(|s| s.as_str()).into(),
            ],
        ))
        .await
        .map_err(AssetsError::storage)?;
    if row.rows_affected() == 0 {
        return Err(AssetsError::version_conflict("fa_schedules", schedule_id));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Occurrences
// ---------------------------------------------------------------------------

const OCCURRENCE_COLS: &str = "occurrence_id::text, occurrence_key, schedule_id::text, \
    schedule_version_id::text, entity_id::text, book_id::text, fiscal_period_id::text, \
    seq::text, kind, accounting_date::text, amount::text, status, journal_id::text, \
    posted_command_id::text";

fn row_to_occurrence(row: &sea_orm::QueryResult) -> Result<OccurrenceRow, AssetsError> {
    let kind: String = row
        .try_get("", "kind")
        .map_err(|e| AssetsError::retryable(format!("decode:kind:{e}")))?;
    let status: String = row
        .try_get("", "status")
        .map_err(|e| AssetsError::retryable(format!("decode:status:{e}")))?;
    Ok(OccurrenceRow {
        occurrence_id: get_uuid(row, "occurrence_id")?,
        occurrence_key: row
            .try_get("", "occurrence_key")
            .map_err(|e| AssetsError::retryable(format!("decode:key:{e}")))?,
        schedule_id: get_uuid(row, "schedule_id")?,
        schedule_version_id: get_uuid(row, "schedule_version_id")?,
        entity_id: get_uuid(row, "entity_id")?,
        book_id: get_uuid(row, "book_id")?,
        fiscal_period_id: get_uuid(row, "fiscal_period_id")?,
        seq: get_i64(row, "seq")?,
        kind: OccurrenceKind::parse(&kind)
            .ok_or_else(|| AssetsError::retryable("occurrence_kind_decode"))?,
        accounting_date: get_date(row, "accounting_date")?,
        amount: row
            .try_get("", "amount")
            .map_err(|e| AssetsError::retryable(format!("decode:amount:{e}")))?,
        status: OccurrenceStatus::parse(&status)
            .ok_or_else(|| AssetsError::retryable("occurrence_status_decode"))?,
        journal_id: opt_uuid(row, "journal_id")?,
        posted_command_id: opt_uuid(row, "posted_command_id")?,
    })
}

/// Fetch an occurrence `FOR UPDATE` — the claim before posting.
pub async fn lock_occurrence(
    tx: &DatabaseTransaction,
    occurrence_id: Uuid,
) -> Result<Option<OccurrenceRow>, AssetsError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT {OCCURRENCE_COLS} FROM fa_schedule_occurrences \
                 WHERE occurrence_id = $1::uuid FOR UPDATE"
            ),
            [uuid_param(&occurrence_id)],
        ))
        .await
        .map_err(AssetsError::storage)?;
    row.map(|r| row_to_occurrence(&r)).transpose()
}

/// Claim every PENDING occurrence of a schedule due on/before `through` —
/// `FOR UPDATE`, ordered by `(accounting_date, book_id)` (a fixed order so
/// concurrent sweeps never deadlock).
pub async fn lock_due_occurrences(
    tx: &DatabaseTransaction,
    schedule_id: Uuid,
    through: &AccountingDate,
) -> Result<Vec<OccurrenceRow>, AssetsError> {
    let rows = tx
        .query_all(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT {OCCURRENCE_COLS} FROM fa_schedule_occurrences \
                 WHERE schedule_id = $1::uuid AND status = 'PENDING' \
                 AND accounting_date <= $2::date \
                 ORDER BY accounting_date, book_id FOR UPDATE"
            ),
            [uuid_param(&schedule_id), through.to_db_string().into()],
        ))
        .await
        .map_err(AssetsError::storage)?;
    rows.iter().map(row_to_occurrence).collect()
}

/// Mark an occurrence POSTED with its journal link — the row guard enforces
/// PENDING → POSTED; a concurrent claim fails this CAS.
pub async fn mark_posted(
    tx: &DatabaseTransaction,
    occurrence_id: Uuid,
    journal_id: Uuid,
    command_id: Uuid,
) -> Result<(), AssetsError> {
    let row = tx
        .execute(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "UPDATE fa_schedule_occurrences SET status = 'POSTED', \
             journal_id = $2::uuid, posted_command_id = $3::uuid, \
             posted_at = NOW(), updated_at = NOW() \
             WHERE occurrence_id = $1::uuid AND status = 'PENDING'",
            vec![
                uuid_param(&occurrence_id),
                uuid_param(&journal_id),
                uuid_param(&command_id),
            ],
        ))
        .await
        .map_err(AssetsError::storage)?;
    if row.rows_affected() == 0 {
        return Err(AssetsError::forbidden("occurrence_not_pending"));
    }
    Ok(())
}

/// Mark POSTED occurrences of a schedule REVERSED (settlement).
pub async fn mark_charges_reversed(
    tx: &DatabaseTransaction,
    schedule_id: Uuid,
) -> Result<i64, AssetsError> {
    let row = tx
        .execute(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "UPDATE fa_schedule_occurrences SET status = 'REVERSED', updated_at = NOW() \
             WHERE schedule_id = $1::uuid AND status = 'POSTED' AND kind = 'CHARGE'",
            [uuid_param(&schedule_id)],
        ))
        .await
        .map_err(AssetsError::storage)?;
    Ok(row.rows_affected() as i64)
}

/// Insert a REVERSAL-kind occurrence (settlement/release) already POSTED
/// — it is born inside the command that posts its journal.
#[allow(clippy::too_many_arguments)]
pub async fn insert_reversal(
    tx: &DatabaseTransaction,
    schedule_id: Uuid,
    schedule_version_id: Uuid,
    entity_id: Uuid,
    subject_id: Uuid,
    book_id: Uuid,
    fiscal_period_id: Uuid,
    seq: i64,
    accounting_date: &AccountingDate,
    amount: rust_decimal::Decimal,
    journal_id: Uuid,
    command_id: Uuid,
) -> Result<Uuid, AssetsError> {
    let occurrence_id = super::engine::occurrence_identity(
        &schedule_id,
        &book_id,
        &fiscal_period_id,
        OccurrenceKind::Reversal,
        &schedule_version_id,
    );
    let key = super::engine::occurrence_key(
        &subject_id,
        &book_id,
        &fiscal_period_id,
        OccurrenceKind::Reversal,
        &schedule_version_id,
    );
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO fa_schedule_occurrences \
         (occurrence_id, occurrence_key, schedule_id, schedule_version_id, entity_id, \
          book_id, fiscal_period_id, seq, kind, accounting_date, amount, status, \
          journal_id, posted_command_id, posted_at, created_command_id) \
         VALUES ($1::uuid,$2,$3::uuid,$4::uuid,$5::uuid,$6::uuid,$7::uuid,$8::bigint,\
         'REVERSAL',$9::date,$10::numeric,'POSTED',$11::uuid,$12::uuid,NOW(),$12::uuid)",
        vec![
            uuid_param(&occurrence_id),
            key.into(),
            uuid_param(&schedule_id),
            uuid_param(&schedule_version_id),
            uuid_param(&entity_id),
            uuid_param(&book_id),
            uuid_param(&fiscal_period_id),
            seq.into(),
            accounting_date.to_db_string().into(),
            amount.into(),
            uuid_param(&journal_id),
            uuid_param(&command_id),
        ],
    ))
    .await
    .map_err(AssetsError::storage)?;
    Ok(occurrence_id)
}

// ---------------------------------------------------------------------------
// Leases + profiles
// ---------------------------------------------------------------------------

const PROFILE_COLS: &str = "profile_id::text, entity_id::text, code, adapter, status, \
    capabilities::text, row_version::text";

fn row_to_profile(row: &sea_orm::QueryResult) -> Result<LeaseProfileRow, AssetsError> {
    let status: String = row
        .try_get("", "status")
        .map_err(|e| AssetsError::retryable(format!("decode:status:{e}")))?;
    let caps: String = row
        .try_get("", "capabilities")
        .map_err(|e| AssetsError::retryable(format!("decode:capabilities:{e}")))?;
    Ok(LeaseProfileRow {
        profile_id: get_uuid(row, "profile_id")?,
        entity_id: get_uuid(row, "entity_id")?,
        code: row
            .try_get("", "code")
            .map_err(|e| AssetsError::retryable(format!("decode:code:{e}")))?,
        adapter: row
            .try_get("", "adapter")
            .map_err(|e| AssetsError::retryable(format!("decode:adapter:{e}")))?,
        status: ProfileStatus::parse(&status)
            .ok_or_else(|| AssetsError::retryable("profile_status_decode"))?,
        capabilities: serde_json::from_str(&caps)
            .map_err(|_| AssetsError::retryable("capabilities_decode"))?,
        row_version: get_i64(row, "row_version")?,
    })
}

/// Fetch a lease profile `FOR UPDATE`.
pub async fn lock_profile(
    tx: &DatabaseTransaction,
    profile_id: Uuid,
) -> Result<Option<LeaseProfileRow>, AssetsError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            format!(
                "SELECT {PROFILE_COLS} FROM fa_lease_profiles WHERE profile_id = $1::uuid FOR UPDATE"
            ),
            [uuid_param(&profile_id)],
        ))
        .await
        .map_err(AssetsError::storage)?;
    row.map(|r| row_to_profile(&r)).transpose()
}

/// Status-filtered keyset read — inspectors/pickers discover profiles
/// without a pasted UUID.
pub async fn list_profiles(
    tx: &DatabaseTransaction,
    status: Option<&str>,
    cursor: Option<&str>,
    limit: i64,
) -> Result<Vec<LeaseProfileRow>, AssetsError> {
    let mut sql = format!("SELECT {PROFILE_COLS} FROM fa_lease_profiles WHERE true");
    let mut params: Vec<sea_orm::Value> = Vec::new();
    let mut i = 1;
    if let Some(s) = status {
        sql += &format!(" AND status = ${i}");
        params.push(s.to_string().into());
        i += 1;
    }
    if let Some(c) = cursor {
        sql += &format!(" AND profile_id::text > ${i}");
        params.push(c.to_string().into());
        i += 1;
    }
    sql += &format!(" ORDER BY profile_id LIMIT ${i}");
    params.push(limit.clamp(1, 200).into());
    tx.query_all(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        sql,
        params,
    ))
    .await
    .map_err(AssetsError::storage)?
    .iter()
    .map(row_to_profile)
    .collect()
}

/// Fetch a lease profile (shared read).
pub async fn get_profile(
    tx: &DatabaseTransaction,
    profile_id: Uuid,
) -> Result<Option<LeaseProfileRow>, AssetsError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            format!("SELECT {PROFILE_COLS} FROM fa_lease_profiles WHERE profile_id = $1::uuid"),
            [uuid_param(&profile_id)],
        ))
        .await
        .map_err(AssetsError::storage)?;
    row.map(|r| row_to_profile(&r)).transpose()
}

/// Insert a DISABLED profile — the only state a profile may be born in.
pub async fn insert_profile(
    tx: &DatabaseTransaction,
    profile_id: Uuid,
    entity_id: Uuid,
    spec: &super::types::LeaseProfileSpec,
    command_id: Uuid,
    principal: &str,
) -> Result<(), AssetsError> {
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO fa_lease_profiles \
         (profile_id, entity_id, code, version, adapter, status, capabilities, \
          created_command_id, created_by_kind, created_by_id) \
         VALUES ($1::uuid,$2::uuid,$3,1,$4,'DISABLED',$5::jsonb,$6::uuid,'USER',$7::uuid)",
        vec![
            uuid_param(&profile_id),
            uuid_param(&entity_id),
            spec.code.clone().into(),
            spec.adapter.clone().into(),
            spec.capabilities.to_string().into(),
            uuid_param(&command_id),
            Uuid::parse_str(principal)
                .unwrap_or_else(|_| Uuid::nil())
                .to_string()
                .into(),
        ],
    ))
    .await
    .map_err(AssetsError::storage)?;
    Ok(())
}

/// Flip DISABLED → ENABLED with the review binding attached.
pub async fn enable_profile(
    tx: &DatabaseTransaction,
    profile_id: Uuid,
    expected_version: i64,
    review_evidence_ref: &str,
    review_digest: &str,
    approval_id: Uuid,
    command_id: Uuid,
) -> Result<(), AssetsError> {
    let row = tx
        .execute(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "UPDATE fa_lease_profiles SET status = 'ENABLED', \
             review_evidence_ref = $3, review_digest = $4, approval_id = $5::uuid, \
             enabled_command_id = $6::uuid, updated_at = NOW(), \
             row_version = row_version + 1 \
             WHERE profile_id = $1::uuid AND row_version = $2::bigint \
             AND status = 'DISABLED'",
            vec![
                uuid_param(&profile_id),
                expected_version.into(),
                review_evidence_ref.into(),
                review_digest.into(),
                uuid_param(&approval_id),
                uuid_param(&command_id),
            ],
        ))
        .await
        .map_err(AssetsError::storage)?;
    if row.rows_affected() == 0 {
        return Err(AssetsError::version_conflict(
            "fa_lease_profiles",
            profile_id,
        ));
    }
    Ok(())
}

const LEASE_COLS: &str = "lease_id::text, entity_id::text, code, status, \
    commencement_date::text, term_months::text, payment_amount::text, \
    payment_frequency_months::text, currency, features::text, profile_id::text, \
    expense_account, liability_account, schedule_id::text, row_version::text";

fn row_to_lease(row: &sea_orm::QueryResult) -> Result<LeaseRow, AssetsError> {
    let status: String = row
        .try_get("", "status")
        .map_err(|e| AssetsError::retryable(format!("decode:status:{e}")))?;
    let features: String = row
        .try_get("", "features")
        .map_err(|e| AssetsError::retryable(format!("decode:features:{e}")))?;
    Ok(LeaseRow {
        lease_id: get_uuid(row, "lease_id")?,
        entity_id: get_uuid(row, "entity_id")?,
        code: row
            .try_get("", "code")
            .map_err(|e| AssetsError::retryable(format!("decode:code:{e}")))?,
        status: LeaseStatus::parse(&status)
            .ok_or_else(|| AssetsError::retryable("lease_status_decode"))?,
        commencement_date: get_date(row, "commencement_date")?,
        term_months: get_i64(row, "term_months")? as i32,
        payment_amount: row
            .try_get("", "payment_amount")
            .map_err(|e| AssetsError::retryable(format!("decode:payment:{e}")))?,
        payment_frequency_months: get_i64(row, "payment_frequency_months")? as i32,
        currency: row
            .try_get("", "currency")
            .map_err(|e| AssetsError::retryable(format!("decode:currency:{e}")))?,
        features: serde_json::from_str(&features)
            .map_err(|_| AssetsError::retryable("features_decode"))?,
        profile_id: opt_uuid(row, "profile_id")?,
        expense_account: row
            .try_get("", "expense_account")
            .map_err(|e| AssetsError::retryable(format!("decode:expense_account:{e}")))?,
        liability_account: row
            .try_get("", "liability_account")
            .map_err(|e| AssetsError::retryable(format!("decode:liability_account:{e}")))?,
        schedule_id: opt_uuid(row, "schedule_id")?,
        row_version: get_i64(row, "row_version")?,
    })
}

/// Fetch a lease `FOR UPDATE`.
pub async fn lock_lease(
    tx: &DatabaseTransaction,
    lease_id: Uuid,
) -> Result<Option<LeaseRow>, AssetsError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            format!("SELECT {LEASE_COLS} FROM fa_leases WHERE lease_id = $1::uuid FOR UPDATE"),
            [uuid_param(&lease_id)],
        ))
        .await
        .map_err(AssetsError::storage)?;
    row.map(|r| row_to_lease(&r)).transpose()
}

/// Insert the lease row (REGISTERED; schedule bound at activation).
pub async fn insert_lease(
    tx: &DatabaseTransaction,
    lease_id: Uuid,
    entity_id: Uuid,
    spec: &super::types::LeaseSpec,
    command_id: Uuid,
    principal: &str,
) -> Result<(), AssetsError> {
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO fa_leases \
         (lease_id, entity_id, code, description, lessor, contract_ref, \
          commencement_date, term_months, payment_amount, payment_frequency_months, \
          discount_rate, currency, features, profile_id, status, expense_account, \
          liability_account, created_command_id, created_by_kind, created_by_id) \
         VALUES ($1::uuid,$2::uuid,$3,$4,$5,$6,$7::date,$8,$9::numeric,$10,\
         $11::numeric,$12,$13::jsonb,$14::uuid,'REGISTERED',$15,$16,$17::uuid,'USER',$18::uuid)",
        vec![
            uuid_param(&lease_id),
            uuid_param(&entity_id),
            spec.code.clone().into(),
            spec.description.clone().into(),
            spec.lessor.clone().into(),
            spec.contract_ref.clone().into(),
            spec.commencement_date.to_db_string().into(),
            spec.term_months.into(),
            spec.payment_amount.clone().into(),
            spec.payment_frequency_months.into(),
            spec.discount_rate.clone().into(),
            spec.currency.clone().into(),
            spec.features.to_string().into(),
            spec.profile_id.map(|u| u.to_string()).into(),
            spec.expense_account.clone().into(),
            spec.liability_account.clone().into(),
            uuid_param(&command_id),
            Uuid::parse_str(principal)
                .unwrap_or_else(|_| Uuid::nil())
                .to_string()
                .into(),
        ],
    ))
    .await
    .map_err(AssetsError::storage)?;
    Ok(())
}

/// Flip REGISTERED → ACTIVE with the materialized schedule bound.
pub async fn activate_lease(
    tx: &DatabaseTransaction,
    lease_id: Uuid,
    schedule_id: Uuid,
    expected_version: i64,
) -> Result<(), AssetsError> {
    let row = tx
        .execute(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "UPDATE fa_leases SET status = 'ACTIVE', schedule_id = $2::uuid, \
             updated_at = NOW(), row_version = row_version + 1 \
             WHERE lease_id = $1::uuid AND row_version = $3::bigint \
             AND status = 'REGISTERED'",
            vec![
                uuid_param(&lease_id),
                uuid_param(&schedule_id),
                expected_version.into(),
            ],
        ))
        .await
        .map_err(AssetsError::storage)?;
    if row.rows_affected() == 0 {
        return Err(AssetsError::version_conflict("fa_leases", lease_id));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Journal links + events
// ---------------------------------------------------------------------------

/// Insert one journal-link row — append-only provenance.
#[allow(clippy::too_many_arguments)]
pub async fn insert_journal_link(
    tx: &DatabaseTransaction,
    journal_id: Uuid,
    book_id: Uuid,
    entity_id: Uuid,
    subject_kind: SubjectKind,
    subject_id: Uuid,
    link_kind: LinkKind,
    occurrence_id: Option<Uuid>,
    schedule_id: Option<Uuid>,
    amount: Option<rust_decimal::Decimal>,
    reverses_journal_id: Option<Uuid>,
    command_id: Uuid,
) -> Result<(), AssetsError> {
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO fa_journal_links \
         (journal_id, book_id, entity_id, subject_kind, subject_id, link_kind, \
          occurrence_id, schedule_id, amount, reverses_journal_id, command_id) \
         VALUES ($1::uuid,$2::uuid,$3::uuid,$4,$5::uuid,$6,$7::uuid,$8::uuid,\
         $9::numeric,$10::uuid,$11::uuid)",
        vec![
            uuid_param(&journal_id),
            uuid_param(&book_id),
            uuid_param(&entity_id),
            subject_kind.as_str().into(),
            uuid_param(&subject_id),
            link_kind.as_str().into(),
            occurrence_id.map(|u| u.to_string()).into(),
            schedule_id.map(|u| u.to_string()).into(),
            amount.into(),
            reverses_journal_id.map(|u| u.to_string()).into(),
            uuid_param(&command_id),
        ],
    ))
    .await
    .map_err(AssetsError::storage)?;
    Ok(())
}

/// Append one event row — `event_seq` is per-subject monotone; the event id
/// derives from the command identity + sequence (`command_slot`-style).
#[allow(clippy::too_many_arguments)]
pub async fn insert_event(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    subject_kind: SubjectKind,
    subject_id: Uuid,
    schedule_id: Option<Uuid>,
    kind: EventKind,
    command_id: Uuid,
    payload: serde_json::Value,
) -> Result<Uuid, AssetsError> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT COALESCE(MAX(event_seq),0)::text AS s FROM fa_events \
             WHERE subject_kind = $1 AND subject_id = $2::uuid",
            [subject_kind.as_str().into(), uuid_param(&subject_id)],
        ))
        .await
        .map_err(AssetsError::storage)?
        .ok_or_else(|| AssetsError::dependency("event_seq_missing"))?;
    let seq: String = row.try_get("", "s").map_err(AssetsError::storage)?;
    let seq: i64 = seq
        .parse()
        .map_err(|_| AssetsError::retryable("event_seq_decode"))?;
    let event_seq = seq + 1;
    let event_id = {
        let d = digest::sha256(
            format!("ledgermind/finance/fa-event/v1\0{command_id}:{event_seq}").as_bytes(),
        );
        let mut b = [0u8; 16];
        b.copy_from_slice(&d[..16]);
        Uuid::from_bytes(b)
    };
    tx.execute(Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "INSERT INTO fa_events \
         (event_id, entity_id, subject_kind, subject_id, schedule_id, event_kind, \
          event_seq, command_id, payload) \
         VALUES ($1::uuid,$2::uuid,$3,$4::uuid,$5::uuid,$6,$7::bigint,$8::uuid,$9::jsonb)",
        vec![
            uuid_param(&event_id),
            uuid_param(&entity_id),
            subject_kind.as_str().into(),
            uuid_param(&subject_id),
            schedule_id.map(|u| u.to_string()).into(),
            kind.as_str().into(),
            event_seq.into(),
            uuid_param(&command_id),
            payload.to_string().into(),
        ],
    ))
    .await
    .map_err(AssetsError::storage)?;
    Ok(event_id)
}
