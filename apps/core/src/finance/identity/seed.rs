//! Tenant-local context seed — the CONTEXT_SEEDED step of the provisioning
//! protocol. Runs inside the tenant's own schema via `with_tenant_connection`
//! (tenant pool transaction only; never commits catalog state).
//!
//! `workspace_preferences` + the chart seeds mirror `workspaces::seed_tenant`
//! so a company provisioned through the directory is indistinguishable to the
//! existing tenant-scoped API surface. `legal_entity_profile` (§5.2) is the
//! new row: the tenant's own identity context.

use chrono::{DateTime, Datelike, Months, NaiveDate, Utc};
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use crate::finance::context::{self, BookKind, BookLifecycle};
use crate::workspaces::{sql, Preferences};

use super::types::IdentityError;

pub struct EntityProfileSeed<'a> {
    pub entity_id: Uuid,
    pub organization_id: Uuid,
    pub display_name: &'a str,
    pub accounting_timezone: &'a str,
    /// 'SEEDED' for new companies; 'MAPPED' when backfilling a legacy tenant.
    pub migration_state: &'a str,
}

/// Idempotent: every statement tolerates a prior partial run (ON CONFLICT /
/// IF NOT EXISTS), which is what makes a failed operation replayable.
/// `tenant_id` is the catalog tenant whose account streams the chart seeds
/// join — kept separate from `entity_id` since the binding is 1:1 but the
/// identities are distinct columns.
pub async fn seed_tenant_context(
    tx: &DatabaseTransaction,
    profile: &EntityProfileSeed<'_>,
    preferences: &Preferences,
    tenant_id: Uuid,
    provisioned_at: DateTime<Utc>,
) -> Result<(), IdentityError> {
    tx.execute(sql(
        "INSERT INTO legal_entity_profile \
         (entity_id,organization_id,display_name,legal_name,functional_currency,accounting_timezone,migration_state) \
         VALUES ($1,$2,$3,$3,$4,$5,$6) ON CONFLICT (entity_id) DO NOTHING",
        vec![
            profile.entity_id.into(),
            profile.organization_id.into(),
            profile.display_name.into(),
            preferences.base_currency.clone().into(),
            profile.accounting_timezone.into(),
            profile.migration_state.into(),
        ],
    ))
    .await?;
    tx.execute(sql("INSERT INTO workspace_preferences (base_currency,country,fiscal_year_start_month,business_type) VALUES ($1,$2,$3,$4) ON CONFLICT (singleton) DO NOTHING", vec![preferences.base_currency.clone().into(), preferences.country.clone().into(), preferences.fiscal_year_start_month.into(), preferences.business_type.clone().into()])).await?;
    // Seed the country's starter chart as direct `chart_of_accounts` inserts — the
    // deterministic account identity is unchanged, and a re-provision is
    // idempotent on `account_number` (canonical `core.accounts.upsert`
    // owns every subsequent account write).
    crate::accounting::seed_starter_chart(
        tx,
        &tenant_id.to_string(),
        &preferences.country,
        &preferences.business_type,
    )
    .await?;
    seed_primary_calendar(tx, profile, preferences, provisioned_at).await?;
    Ok(())
}

/// Fresh companies enter the canonical lane immediately. Keep book/calendar
/// creation in the context-seed transaction so the catalog cannot activate an
/// entity whose books are unusable. The operation's recorded timestamp pins
/// the first fiscal year across retries, including a lost catalog step marker.
async fn seed_primary_calendar(
    tx: &DatabaseTransaction,
    profile: &EntityProfileSeed<'_>,
    preferences: &Preferences,
    provisioned_at: DateTime<Utc>,
) -> Result<(), IdentityError> {
    let date = tx
        .query_one(sql(
            "SELECT ($1::timestamptz AT TIME ZONE $2)::date::text AS accounting_date",
            vec![
                provisioned_at.to_rfc3339().into(),
                profile.accounting_timezone.into(),
            ],
        ))
        .await
        .map_err(|_| IdentityError::dependency("accounting date resolution failed"))?
        .ok_or_else(|| IdentityError::dependency("accounting date unavailable"))?;
    let date: String = date.try_get("", "accounting_date")?;
    let date = NaiveDate::parse_from_str(&date, "%Y-%m-%d")
        .map_err(|_| IdentityError::dependency("accounting date invalid"))?;
    let (start, end) = fiscal_year_bounds(date, preferences.fiscal_year_start_month)?;

    let book = context::provision_primary_book(tx, profile.entity_id, "GL", "General Ledger")
        .await
        .map_err(|_| IdentityError::dependency("primary book provisioning failed"))?;
    if book.entity_id != profile.entity_id
        || book.kind != BookKind::Primary
        || book.lifecycle != BookLifecycle::Active
    {
        return Err(IdentityError::dependency("primary book is not active"));
    }
    // Hold the guard before lookup as well as insertion. The canonical
    // services also take this lock, preserving their overlap guarantees.
    context::lock_calendar_guard(tx, book.id)
        .await
        .map_err(|_| IdentityError::dependency("calendar guard unavailable"))?;
    let code = format!("FY{}", start.year());
    let existing = tx
        .query_one(sql(
            "SELECT id, start_date::text AS start_date, end_date::text AS end_date \
             FROM fiscal_years WHERE book_id=$1 AND code=$2",
            vec![book.id.into(), code.clone().into()],
        ))
        .await?;
    let year_id: Uuid = if let Some(row) = existing {
        let stored_start: String = row.try_get("", "start_date")?;
        let stored_end: String = row.try_get("", "end_date")?;
        if stored_start != start.to_string() || stored_end != end.to_string() {
            return Err(IdentityError::dependency(
                "initial fiscal year differs from its seed",
            ));
        }
        row.try_get("", "id")?
    } else {
        context::create_fiscal_year(
            tx,
            &context::NewFiscalYear {
                book_id: book.id,
                code,
                start_date: accounting_date(start)?,
                end_date: accounting_date(end)?,
            },
        )
        .await
        .map_err(|_| IdentityError::dependency("initial fiscal year provisioning failed"))?
        .id
    };

    for offset in 0..12 {
        let period_start = start
            .checked_add_months(Months::new(offset))
            .ok_or_else(|| IdentityError::dependency("fiscal month overflow"))?;
        let period_end = start
            .checked_add_months(Months::new(offset + 1))
            .ok_or_else(|| IdentityError::dependency("fiscal month overflow"))?;
        // Sequence uniqueness is per book, not per fiscal year. A calendar
        // month ordinal remains stable when another fiscal year is added.
        let seq = period_start
            .year()
            .checked_mul(12)
            .and_then(|year| year.checked_add(period_start.month() as i32))
            .ok_or_else(|| IdentityError::dependency("fiscal sequence overflow"))?;
        let existing = tx
            .query_one(sql(
                "SELECT fiscal_year_id, start_date::text AS start_date, end_date::text AS end_date \
                 FROM fiscal_periods WHERE book_id=$1 AND seq=$2",
                vec![book.id.into(), seq.into()],
            ))
            .await?;
        if let Some(row) = existing {
            let stored_year: Uuid = row.try_get("", "fiscal_year_id")?;
            let stored_start: String = row.try_get("", "start_date")?;
            let stored_end: String = row.try_get("", "end_date")?;
            if stored_year != year_id
                || stored_start != period_start.to_string()
                || stored_end != period_end.to_string()
            {
                return Err(IdentityError::dependency(
                    "initial fiscal period differs from its seed",
                ));
            }
            // Never reopen, resize, rename or replace a period on retry.
            continue;
        }
        context::create_fiscal_period(
            tx,
            &context::NewFiscalPeriod {
                fiscal_year_id: year_id,
                book_id: book.id,
                seq,
                name: period_start.format("%Y-%m").to_string(),
                start_date: accounting_date(period_start)?,
                end_date: accounting_date(period_end)?,
            },
        )
        .await
        .map_err(|_| IdentityError::dependency("initial fiscal period provisioning failed"))?;
    }
    Ok(())
}

fn accounting_date(date: NaiveDate) -> Result<context::AccountingDate, IdentityError> {
    context::AccountingDate::parse(&date.to_string())
        .map_err(|_| IdentityError::dependency("fiscal date invalid"))
}

fn fiscal_year_bounds(
    date: NaiveDate,
    start_month: i32,
) -> Result<(NaiveDate, NaiveDate), IdentityError> {
    if !(1..=12).contains(&start_month) {
        return Err(IdentityError::invalid("fiscal year start month invalid"));
    }
    let year = if date.month() < start_month as u32 {
        date.year()
            .checked_sub(1)
            .ok_or_else(|| IdentityError::dependency("fiscal year overflow"))?
    } else {
        date.year()
    };
    let start = NaiveDate::from_ymd_opt(year, start_month as u32, 1)
        .ok_or_else(|| IdentityError::dependency("fiscal year start invalid"))?;
    let end = start
        .checked_add_months(Months::new(12))
        .ok_or_else(|| IdentityError::dependency("fiscal year end invalid"))?;
    Ok((start, end))
}

#[cfg(test)]
mod tests {
    use super::fiscal_year_bounds;
    use chrono::{Months, NaiveDate};

    fn date(raw: &str) -> NaiveDate {
        NaiveDate::parse_from_str(raw, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn fiscal_year_contains_its_anchor_and_respects_boundaries() {
        for (anchor, month, start, end) in [
            ("2026-10-26", 1, "2026-01-01", "2027-01-01"),
            ("2026-03-31", 4, "2025-04-01", "2026-04-01"),
            ("2026-04-01", 4, "2026-04-01", "2027-04-01"),
            ("2026-01-01", 12, "2025-12-01", "2026-12-01"),
            ("2026-12-01", 12, "2026-12-01", "2027-12-01"),
        ] {
            let anchor = date(anchor);
            let bounds = fiscal_year_bounds(anchor, month).unwrap();
            assert_eq!(bounds, (date(start), date(end)));
            assert!(bounds.0 <= anchor && anchor < bounds.1);
        }
    }

    #[test]
    fn monthly_periods_cover_leap_february_without_gaps() {
        let (start, end) = fiscal_year_bounds(date("2024-02-29"), 4).unwrap();
        let months: Vec<_> = (0..=12)
            .map(|offset| start.checked_add_months(Months::new(offset)).unwrap())
            .collect();
        assert_eq!(months.first().copied(), Some(start));
        assert_eq!(months.last().copied(), Some(end));
        assert!(months.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(months[10], date("2024-02-01"));
        assert_eq!(months[11], date("2024-03-01"));
    }

    #[test]
    fn invalid_fiscal_month_is_rejected() {
        for month in [0, 13] {
            assert!(fiscal_year_bounds(date("2026-10-26"), month).is_err());
        }
    }
}
