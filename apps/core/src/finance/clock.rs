//! The workspace's clock: what day it is where the business is.
//!
//! A business date (a document's tax date, the day a price is in force, an "as
//! of") is a day in the entity's own zone, the profile's `accounting_timezone`.
//! Taken from UTC it is yesterday in India until 05:30. This module is the one
//! place that works it out; `NOW()` keeps it the same for a whole transaction.
//!
//! What stays UTC: stored instants, leases and expiries, the platform's own
//! months and days (credits, metering, admin metrics), and schedules a person
//! sets as an hour in UTC, with the daily budgets counted beside them. Statutory
//! GST dates are days in India whatever the workspace's zone
//! ([`crate::tax::returns::calendar::today_ist`]).

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend, DbErr, Statement};
use uuid::Uuid;

use crate::auth::TenantContext;
use crate::db::{self, DbRegistry};
use crate::errors::PersistenceError;
use crate::finance::authorization::{open_routing_target, ResolvedExecutionContext};
use crate::finance::commands::error::CommandError;
use crate::finance::context::DEFAULT_ACCOUNTING_TIMEZONE;

/// The workspace's clock: its time zone and what that makes today.
#[derive(Debug, Clone)]
pub struct Clock {
    pub timezone: String,
    pub today: NaiveDate,
    pub now: DateTime<Utc>,
}

/// India's zone by the name every Postgres knows. Browsers still report the old
/// one, `Asia/Calcutta`, which some Postgres images leave out.
pub fn current_zone_name(zone: &str) -> &str {
    match zone {
        "Asia/Calcutta" => "Asia/Kolkata",
        other => other,
    }
}

/// [`current_zone_name`] of a stored zone, as SQL: `zone_sql!("e.accounting_timezone")`.
/// The zone was resolved by Postgres when the workspace was made, so nothing else
/// about it is checked.
macro_rules! zone_sql {
    ($column:literal) => {
        concat!(
            "(CASE ",
            $column,
            " WHEN 'Asia/Calcutta' THEN 'Asia/Kolkata' ELSE ",
            $column,
            " END)"
        )
    };
}
pub(crate) use zone_sql;

/// A SQL expression for the workspace's today, for a statement that has the
/// entity id as a parameter: `today_sql!("$1::uuid")`.
macro_rules! today_sql {
    ($entity:literal) => {
        concat!(
            "COALESCE((SELECT (NOW() AT TIME ZONE ",
            $crate::finance::clock::zone_sql!("z.accounting_timezone"),
            ")::date FROM legal_entity_profile z WHERE z.entity_id = ",
            $entity,
            "), CURRENT_DATE)"
        )
    };
}
pub(crate) use today_sql;

/// `$1` the entity (null: the workspace's only one), `$2` the moment (null: the
/// transaction's). Reading `pg_timezone_names` walks the zone files, so the
/// zones nearly every workspace has are answered without it.
const CLOCK_SQL: &str = "WITH z AS ( \
       SELECT CASE \
         WHEN p.accounting_timezone IN ('Asia/Kolkata', 'Asia/Calcutta') THEN 'Asia/Kolkata' \
         WHEN p.accounting_timezone = 'UTC' THEN 'UTC' \
         WHEN EXISTS (SELECT 1 FROM pg_timezone_names n WHERE n.name = p.accounting_timezone) \
           THEN p.accounting_timezone \
         ELSE 'UTC' END AS tz \
       FROM legal_entity_profile p \
       WHERE $1::uuid IS NULL OR p.entity_id = $1::uuid \
       ORDER BY p.created_at, p.entity_id LIMIT 1) \
     SELECT tz, COALESCE($2::timestamptz, NOW()) AT TIME ZONE tz AS local FROM z";

/// The clock and the wall time it shows. UTC when there is no profile, or when
/// the profile names no zone Postgres knows.
async fn read(
    tx: &DatabaseTransaction,
    entity_id: Option<Uuid>,
    at: Option<DateTime<Utc>>,
) -> Result<(Clock, NaiveDateTime), DbErr> {
    let row = tx
        .query_one(Statement::from_sql_and_values(
            DbBackend::Postgres,
            CLOCK_SQL,
            [entity_id.into(), at.into()],
        ))
        .await?;
    let now = at.unwrap_or_else(Utc::now);
    let (timezone, local) = match row {
        Some(row) => (row.try_get("", "tz")?, row.try_get("", "local")?),
        None => (DEFAULT_ACCOUNTING_TIMEZONE.to_string(), now.naive_utc()),
    };
    let clock = Clock {
        timezone,
        today: local.date(),
        now,
    };
    Ok((clock, local))
}

/// The entity's clock now.
pub async fn clock(tx: &DatabaseTransaction, entity_id: &Uuid) -> Result<Clock, DbErr> {
    Ok(read(tx, Some(*entity_id), None).await?.0)
}

/// The entity's clock at a given moment.
pub async fn clock_at(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    at: DateTime<Utc>,
) -> Result<Clock, DbErr> {
    Ok(read(tx, Some(*entity_id), Some(at)).await?.0)
}

/// The day it is for the entity.
pub async fn today(tx: &DatabaseTransaction, entity_id: &Uuid) -> Result<NaiveDate, DbErr> {
    Ok(clock(tx, entity_id).await?.today)
}

/// The day it is for the workspace whose schema `tx` is in, where the caller
/// may have no entity: a workspace has one, or none before it is mapped.
pub async fn tenant_today(tx: &DatabaseTransaction) -> Result<NaiveDate, DbErr> {
    Ok(read(tx, None, None).await?.0.today)
}

/// [`today`] for a caller with no transaction open.
pub async fn today_of(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
) -> Result<NaiveDate, CommandError> {
    let target = open_routing_target(registry, ctx.route()).await?;
    let entity_id = ctx.entity_id();
    db::with_tenant_connection(registry, target, move |tx| {
        Box::pin(async move { today(tx, &entity_id).await.map_err(CommandError::from) })
    })
    .await
}

/// The clock and wall time of a signed-in workspace, for a caller with no
/// transaction open.
pub async fn of_tenant(
    registry: &DbRegistry,
    ctx: &TenantContext,
) -> Result<(Clock, NaiveDateTime), PersistenceError> {
    let target = db::routing::resolve_target(registry, ctx).await?;
    db::with_tenant_connection(registry, target, |tx| {
        Box::pin(async move { read(tx, None, None).await.map_err(PersistenceError::from) })
    })
    .await
}

/// The zone for books opened with nobody's zone to go by: a country with one
/// zone has that one.
pub fn zone_of_country(country: &str) -> &'static str {
    match country {
        "IN" => "Asia/Kolkata",
        _ => DEFAULT_ACCOUNTING_TIMEZONE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sql_expression_names_the_entity_it_was_given() {
        let sql = today_sql!("$1::uuid");
        assert!(sql.contains("z.entity_id = $1::uuid)"), "{sql}");
        assert!(sql.starts_with(
            "COALESCE((SELECT (NOW() AT TIME ZONE (CASE z.accounting_timezone WHEN 'Asia/Calcutta'"
        ));
    }

    #[test]
    fn indias_old_zone_name_reads_as_its_current_one() {
        assert_eq!(current_zone_name("Asia/Calcutta"), "Asia/Kolkata");
        assert_eq!(current_zone_name("Europe/Paris"), "Europe/Paris");
    }

    #[test]
    fn india_has_its_own_zone_and_others_keep_utc() {
        assert_eq!(zone_of_country("IN"), "Asia/Kolkata");
        assert_eq!(zone_of_country("US"), "UTC");
    }
}
