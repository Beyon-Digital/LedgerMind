//! The filing calendar (`india-gst-returns` requirement 1): which returns a
//! registration files, when each is due, and where each one stands.
//!
//! Everything but the readers is a pure function of the pack's rules, the
//! filing preferences and a date, so the same inputs always give the same
//! calendar. Dates are days in India, never instants.

use std::collections::BTreeMap;

use chrono::{DateTime, Datelike, FixedOffset, Months, NaiveDate, Utc};
use sea_orm::{ConnectionTrait, DatabaseTransaction, QueryResult};
use serde_json::{json, Value};
use uuid::Uuid;

use super::rules::{due_date, DueRule};
use super::{
    col, month_text, registrations, starts_quarter, stmt, Frequency, Registration, ReturnForm,
    TaxPeriod,
};
use crate::finance::commands::CommandError;
use crate::tax::profile::types::invalid;
use crate::tax::{scheme, store};

/// How many days before the due date a return counts as due soon.
pub const DUE_SOON_DAYS: i64 = 7;
/// The most months one calendar read covers.
pub const MAX_MONTHS: usize = 36;

/// The day it is in India (UTC+05:30, no daylight saving).
pub fn india_day(at: DateTime<Utc>) -> NaiveDate {
    let offset = FixedOffset::east_opt(5 * 3600 + 30 * 60);
    offset.map_or_else(|| at.date_naive(), |o| at.with_timezone(&o).date_naive())
}

pub fn today_ist() -> NaiveDate {
    india_day(Utc::now())
}

/// The months a calendar shows when none are asked for: the last three and the
/// next one, so a quarter that has just ended is there.
pub fn default_range(today: NaiveDate) -> (NaiveDate, NaiveDate) {
    let month = today.with_day(1).unwrap_or(today);
    (
        month.checked_sub_months(Months::new(3)).unwrap_or(month),
        month.checked_add_months(Months::new(1)).unwrap_or(month),
    )
}

/// One saved filing preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preference {
    pub version: i32,
    pub frequency: Frequency,
    /// First day of the month it applies from.
    pub effective_from: NaiveDate,
}

/// The filing frequency of a month: the latest saved preference that had
/// started by then, or monthly.
pub fn frequency_on(preferences: &[Preference], month: NaiveDate) -> Frequency {
    preferences
        .iter()
        .filter(|p| p.effective_from <= month)
        .max_by_key(|p| p.version)
        .map_or(Frequency::Monthly, |p| p.frequency)
}

/// The period a month is filed in.
pub fn period_of(preferences: &[Preference], month: NaiveDate) -> Result<TaxPeriod, CommandError> {
    let mut start = month;
    if frequency_on(preferences, month) == Frequency::Quarterly {
        while !starts_quarter(start) {
            start = start
                .checked_sub_months(Months::new(1))
                .ok_or_else(|| invalid("period", "out of range"))?;
        }
        return TaxPeriod::new(start, 3);
    }
    TaxPeriod::new(start, 1)
}

/// Every tax period that overlaps `from..=to`, in order.
pub fn periods(
    preferences: &[Preference],
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<TaxPeriod>, CommandError> {
    let first = super::parse_month("from", &month_text(from))?;
    let mut out: Vec<TaxPeriod> = Vec::new();
    let mut month = first;
    let mut seen = 0;
    while month <= to {
        seen += 1;
        if seen > MAX_MONTHS {
            return Err(invalid("to", "ask for at most 36 months"));
        }
        let period = period_of(preferences, month)?;
        if out.last() != Some(&period) {
            out.push(period);
        }
        month = month
            .checked_add_months(Months::new(1))
            .ok_or_else(|| invalid("to", "out of range"))?;
    }
    Ok(out)
}

/// What is already known of one return.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Standing {
    pub prepared: bool,
    pub filed: bool,
    pub settled: bool,
}

/// Where a return stands today. A return that is late says so whether or not
/// it was prepared.
pub fn status(today: NaiveDate, due: Option<NaiveDate>, standing: Standing) -> &'static str {
    if standing.settled {
        return "SETTLED";
    }
    if standing.filed {
        return "FILED";
    }
    let days = due.map(|d| (d - today).num_days());
    match days {
        Some(n) if n < 0 => "OVERDUE",
        Some(0) => "DUE_TODAY",
        _ if standing.prepared => "PREPARED",
        Some(n) if n <= DUE_SOON_DAYS => "DUE_SOON",
        _ => "NOT_DUE",
    }
}

/// The key that keeps one reminder per return and stage (requirement 11.1).
pub fn reminder_key(
    registration: &Uuid,
    form: ReturnForm,
    period: &TaxPeriod,
    stage: &str,
) -> String {
    format!(
        "tax-due:{registration}:{}:{}:{}:{stage}",
        form.as_str(),
        period.start_text(),
        period.months()
    )
}

/// The id of one return, as work items name their source.
pub fn return_ref(registration: &Uuid, form: ReturnForm, period: &TaxPeriod) -> String {
    format!(
        "{registration}:{}:{}:{}",
        form.as_str(),
        period.start_text(),
        period.months()
    )
}

/// The saved preferences of a registration.
pub async fn load_preferences(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    registration_id: &Uuid,
) -> Result<Vec<Preference>, CommandError> {
    let rows = tx
        .query_all(stmt(
            "SELECT version, frequency, effective_from FROM tax_filing_preferences \
             WHERE entity_id = $1::uuid AND registration_id = $2::uuid ORDER BY version",
            vec![
                entity_id.to_string().into(),
                registration_id.to_string().into(),
            ],
        ))
        .await
        .map_err(CommandError::storage)?;
    rows.iter()
        .map(|r| {
            Ok(Preference {
                version: col(r, "version")?,
                frequency: Frequency::parse(&col::<String>(r, "frequency")?)
                    .ok_or_else(|| CommandError::dependency("filing_frequency_decode"))?,
                effective_from: super::parse_month(
                    "effective_from",
                    &col::<String>(r, "effective_from")?,
                )?,
            })
        })
        .collect()
}

/// The due rules of the India pack version that is active now. Due dates are
/// not copied into a registration, so a new calendar needs no upgrade.
pub async fn active_rules(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
) -> Result<Vec<DueRule>, CommandError> {
    let catalog = store::load_catalog_tx(tx, Some(*entity_id)).await?;
    Ok(catalog
        .descriptor("in-gst", "IN")
        .map(|d| d.return_due_rules.clone())
        .unwrap_or_default())
}

/// Where each return of a registration stands, by form and period.
type Standings = BTreeMap<(ReturnForm, TaxPeriod), (Standing, Value)>;

async fn standings(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    registration_id: &Uuid,
) -> Result<Standings, CommandError> {
    let mut out = Standings::new();
    for row in tx
        .query_all(stmt(
            "SELECT DISTINCT ON (form, period_start, period_months) \
                    form, period_start, period_months::int AS period_months, version, created_at, \
                    (SELECT COUNT(*) FROM jsonb_array_elements(payload->'exceptions') e \
                     WHERE e->>'severity' = 'BLOCKING')::bigint AS blocking, \
                    jsonb_array_length(payload->'exceptions')::bigint AS exceptions \
             FROM tax_return_versions \
             WHERE entity_id = $1::uuid AND registration_id = $2::uuid \
             ORDER BY form, period_start, period_months, version DESC",
            vec![
                entity_id.to_string().into(),
                registration_id.to_string().into(),
            ],
        ))
        .await
        .map_err(CommandError::storage)?
    {
        let blocking: i64 = col(&row, "blocking")?;
        let exceptions: i64 = col(&row, "exceptions")?;
        let (standing, detail) = out.entry(return_key(&row)?).or_default();
        standing.prepared = true;
        detail["latest_version"] = json!({
            "version": col::<i32>(&row, "version")?,
            "prepared_at": crate::render::format_utc_isoformat(col(&row, "created_at")?),
            "blocking": blocking,
            "warnings": exceptions - blocking,
        });
    }
    for row in tx
        .query_all(stmt(
            "SELECT form, period_start, period_months::int AS period_months, version, arn, \
                    filed_on, created_at \
             FROM tax_return_filings \
             WHERE entity_id = $1::uuid AND registration_id = $2::uuid",
            vec![
                entity_id.to_string().into(),
                registration_id.to_string().into(),
            ],
        ))
        .await
        .map_err(CommandError::storage)?
    {
        let (standing, detail) = out.entry(return_key(&row)?).or_default();
        standing.filed = true;
        detail["filing"] = json!({
            "version": col::<i32>(&row, "version")?,
            "arn": col::<String>(&row, "arn")?,
            "filed_on": col::<NaiveDate>(&row, "filed_on")?.to_string(),
            "recorded_at": crate::render::format_utc_isoformat(col(&row, "created_at")?),
        });
    }
    for row in tx
        .query_all(stmt(
            "SELECT s.form, s.period_start, s.period_months::int AS period_months, \
                    s.settlement_id::text AS settlement_id, s.payment_date \
             FROM tax_return_settlements s \
             WHERE s.entity_id = $1::uuid AND s.registration_id = $2::uuid \
               AND s.kind = 'SETTLEMENT' \
               AND NOT EXISTS (SELECT 1 FROM tax_return_settlements r \
                               WHERE r.reverses_settlement_id = s.settlement_id)",
            vec![
                entity_id.to_string().into(),
                registration_id.to_string().into(),
            ],
        ))
        .await
        .map_err(CommandError::storage)?
    {
        let (standing, detail) = out.entry(return_key(&row)?).or_default();
        standing.settled = true;
        detail["settlement"] = json!({
            "settlement_id": col::<String>(&row, "settlement_id")?,
            "payment_date": col::<NaiveDate>(&row, "payment_date")?.to_string(),
        });
    }
    Ok(out)
}

/// The form and period a stored row is about.
fn return_key(row: &QueryResult) -> Result<(ReturnForm, TaxPeriod), CommandError> {
    Ok((
        ReturnForm::parse(&col::<String>(row, "form")?)?,
        TaxPeriod::parse(
            &col::<String>(row, "period_start")?,
            i64::from(col::<i32>(row, "period_months")?),
        )?,
    ))
}

async fn registration_calendar(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    registration: &Registration,
    rules: &[DueRule],
    range: (NaiveDate, NaiveDate),
    today: NaiveDate,
) -> Result<Value, CommandError> {
    let preferences = load_preferences(tx, entity_id, &registration.id).await?;
    let known = standings(tx, entity_id, &registration.id).await?;
    let mut returns = Vec::new();
    for period in periods(&preferences, range.0, range.1)? {
        let on = period.start().format("%Y-%m-%d").to_string();
        let composition = scheme::scheme_on(tx, &registration.id.to_string(), &on)
            .await?
            .is_composition();
        let frequency = if period.months() == 1 {
            Frequency::Monthly
        } else {
            Frequency::Quarterly
        };
        for form in ReturnForm::ALL {
            let (standing, detail) = known.get(&(form, period)).cloned().unwrap_or_default();
            let due = if composition {
                None
            } else {
                due_date(
                    rules,
                    form.as_str(),
                    frequency.as_str(),
                    period.end(),
                    registration.state(),
                )
            };
            // A composition taxpayer files other forms, which are not
            // prepared here.
            let reason = match (composition, due) {
                (true, _) => Some("composition_scheme"),
                (false, None) => Some("due_rule_missing"),
                _ => None,
            };
            returns.push(json!({
                "form": form.as_str(),
                "period": period.label(),
                "period_start": period.start_text(),
                "period_months": period.months(),
                "starts_on": period.start().to_string(),
                "ends_on": period.end().to_string(),
                "due_on": due.map(|d| d.to_string()),
                "status": status(today, due, standing),
                "reason": reason,
                "latest_version": detail.get("latest_version"),
                "filing": detail.get("filing"),
                "settlement": detail.get("settlement"),
            }));
        }
    }
    let latest = preferences.last();
    Ok(json!({
        "registration_id": registration.id.to_string(),
        "gstin": registration.gstin,
        "preferences": {
            "version": latest.map_or(0, |p| p.version),
            "frequency": latest.map_or(Frequency::Monthly, |p| p.frequency).as_str(),
            "effective_from": latest.map(|p| month_text(p.effective_from)),
            // Nobody has chosen: monthly is an assumption, and says so.
            "is_default": latest.is_none(),
        },
        "returns": returns,
    }))
}

/// The calendar of every active registration, or of one (requirement 1.3).
pub async fn read(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    only: Option<Uuid>,
    from: NaiveDate,
    to: NaiveDate,
    today: NaiveDate,
) -> Result<Value, CommandError> {
    if to < from {
        return Err(invalid("to", "must be on or after from"));
    }
    let list = match only {
        Some(id) => vec![super::registration(tx, &id).await?],
        None => registrations(tx).await?,
    };
    let rules = active_rules(tx, entity_id).await?;
    let mut out = Vec::with_capacity(list.len());
    for registration in &list {
        out.push(
            registration_calendar(tx, entity_id, registration, &rules, (from, to), today).await?,
        );
    }
    Ok(json!({ "today": today.to_string(), "registrations": out }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn rules() -> Vec<DueRule> {
        crate::tax::pack::builtin_packs()
            .into_iter()
            .find(|p| p.pack_id == "in-gst")
            .expect("India pack")
            .return_due_rules
    }

    fn day(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").expect("a day")
    }

    #[test]
    fn a_day_in_india_starts_before_the_utc_day() {
        let at = |s: &str| s.parse::<DateTime<Utc>>().expect("an instant");
        assert_eq!(india_day(at("2026-10-19T18:29:59Z")), day("2026-10-19"));
        assert_eq!(india_day(at("2026-10-19T18:30:00Z")), day("2026-10-20"));
    }

    #[test]
    fn the_published_due_dates() {
        let rules = rules();
        for (form, frequency, end, state, due) in [
            ("GSTR1", "MONTHLY", "2026-10-31", "27", "2026-11-11"),
            ("GSTR3B", "MONTHLY", "2026-12-31", "27", "2027-01-20"),
            ("GSTR1", "QUARTERLY", "2026-12-31", "24", "2027-01-13"),
            // Gujarat is in the first group of states and Delhi in the second.
            ("GSTR3B", "QUARTERLY", "2027-03-31", "24", "2027-04-22"),
            ("GSTR3B", "QUARTERLY", "2027-03-31", "07", "2027-04-24"),
        ] {
            assert_eq!(
                due_date(&rules, form, frequency, day(end), state),
                Some(day(due)),
                "{form} {frequency} {state}"
            );
        }
        // The advisory names no day for these, so neither does the calendar.
        for state in ["97", "99", "28", ""] {
            assert_eq!(
                due_date(&rules, "GSTR3B", "QUARTERLY", day("2026-12-31"), state),
                None
            );
        }
    }

    #[test]
    fn status_puts_lateness_before_preparation() {
        let due = Some(day("2026-11-20"));
        let prepared = Standing {
            prepared: true,
            ..Standing::default()
        };
        let none = Standing::default();
        for (today, standing, want) in [
            ("2026-11-12", none, "NOT_DUE"),
            ("2026-11-13", none, "DUE_SOON"),
            ("2026-11-13", prepared, "PREPARED"),
            ("2026-11-20", prepared, "DUE_TODAY"),
            ("2026-11-21", prepared, "OVERDUE"),
        ] {
            assert_eq!(status(day(today), due, standing), want, "{today}");
        }
        let filed = Standing {
            filed: true,
            ..prepared
        };
        assert_eq!(status(day("2027-01-01"), due, filed), "FILED");
        let settled = Standing {
            settled: true,
            ..filed
        };
        assert_eq!(status(day("2027-01-01"), due, settled), "SETTLED");
        assert_eq!(status(day("2027-01-01"), None, none), "NOT_DUE");
    }

    #[test]
    fn a_later_preference_decides_from_its_month_on() {
        let preference = |version, frequency, from: &str| Preference {
            version,
            frequency,
            effective_from: day(from),
        };
        let saved = [
            preference(1, Frequency::Quarterly, "2026-04-01"),
            preference(2, Frequency::Monthly, "2026-10-01"),
        ];
        let labels: Vec<String> = periods(&saved, day("2026-03-15"), day("2026-11-30"))
            .expect("periods")
            .iter()
            .map(TaxPeriod::label)
            .collect();
        assert_eq!(
            labels,
            ["2026-03", "2026-Q1", "2026-Q2", "2026-10", "2026-11"]
        );
        assert!(periods(&saved, day("2026-01-01"), day("2030-01-01")).is_err());
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        /// Property 10: Calendar determinism. For every frequency, period and
        /// state code the due date depends only on the pack's rules, falls
        /// after the period ends, and is absent rather than guessed when no
        /// rule covers it; periods never overlap or leave a gap; and reminder
        /// keys differ for every registration, form, period and stage.
        /// Validates: Requirements 1.3, 1.4, 1.5, 1.6, 11.1.
        #[test]
        fn p10_calendar_determinism(
            year in 2018i32..2040,
            month in 1u32..13,
            span in 0u32..30,
            state in 0u32..100,
            changes in prop::collection::vec((any::<bool>(), 2018i32..2040, 0u32..4), 0..4),
        ) {
            let rules = rules();
            let from = NaiveDate::from_ymd_opt(year, month, 1).unwrap();
            let to = from.checked_add_months(Months::new(span)).unwrap();
            // Every change starts with a quarter, as the command requires.
            let saved: Vec<Preference> = changes
                .iter()
                .enumerate()
                .map(|(i, (quarterly, y, q))| Preference {
                    version: i as i32 + 1,
                    frequency: if *quarterly { Frequency::Quarterly } else { Frequency::Monthly },
                    effective_from: NaiveDate::from_ymd_opt(*y, q * 3 + 1, 1).unwrap(),
                })
                .collect();
            let list = periods(&saved, from, to).unwrap();
            prop_assert_eq!(&list, &periods(&saved, from, to).unwrap());
            prop_assert!(list[0].contains(from) && list[list.len() - 1].contains(to));
            for pair in list.windows(2) {
                prop_assert_eq!(pair[0].next_start(), pair[1].start());
            }
            let state = format!("{state:02}");
            let mut keys = std::collections::BTreeSet::new();
            let mut wanted = 0;
            for period in &list {
                let frequency = if period.months() == 1 { "MONTHLY" } else { "QUARTERLY" };
                for form in ReturnForm::ALL {
                    let due = due_date(&rules, form.as_str(), frequency, period.end(), &state);
                    prop_assert_eq!(
                        due,
                        due_date(&rules, form.as_str(), frequency, period.end(), &state)
                    );
                    match due {
                        Some(due) => {
                            prop_assert!(due > period.end());
                            prop_assert!((due - period.end()).num_days() <= 28);
                        }
                        None => {
                            let before_the_rules = period.end() < day("2021-01-01");
                            let no_state = form == ReturnForm::Gstr3b
                                && period.months() == 3
                                && !rules
                                    .iter()
                                    .flat_map(|r| &r.state_groups)
                                    .any(|g| g.states.contains(&state));
                            prop_assert!(before_the_rules || no_state);
                        }
                    }
                    prop_assert!(due_date(&[], form.as_str(), frequency, period.end(), &state).is_none());
                    for registration in [Uuid::nil(), Uuid::max()] {
                        for stage in ["7", "3", "1", "overdue"] {
                            keys.insert(reminder_key(&registration, form, period, stage));
                            wanted += 1;
                        }
                    }
                }
            }
            prop_assert_eq!(keys.len(), wanted);
        }
    }
}
