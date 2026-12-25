//! India GST returns from the books (`india-gst-returns`): the filing
//! calendar, returns prepared from issued documents, the reconciliation with
//! GSTR-2B, the liability, the files a person uploads, and the record of what
//! was filed and paid.
//!
//! Everything here belongs to one registration. A company with several GSTINs
//! has one set of returns per registration, and no figure of one ever enters
//! another's. Nothing is sent anywhere: a file is prepared, a person uploads
//! it, and a person records that it was filed.

pub mod books;
pub mod calendar;
pub mod classify;
pub mod copilot;
pub mod export;
pub mod filing;
pub mod gstr2b;
pub mod late_credit;
pub mod liability;
pub mod operator;
pub mod preferences;
pub mod prepare;
#[cfg(test)]
mod props;
pub mod reads;
pub mod reconcile;
pub mod review;
pub mod rules;
pub mod settle;
pub mod statement;
#[cfg(test)]
mod testkit;
pub mod tieout;
pub mod values;

use chrono::{Datelike, Months, NaiveDate};
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend, QueryResult, Statement, Value};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::finance::authorization::{Principal, RequestChannel, ResolvedExecutionContext};
use crate::finance::commands::CommandError;
use crate::finance::commercial::master_data::validate::normalize_identity_value;
use crate::tax::profile::types::invalid;

/// The tables of this module that are never updated or deleted. One test
/// proves each refuses a change.
pub const APPEND_ONLY_TABLES: &[&str] = &[
    "tax_filing_preferences",
    "tax_return_versions",
    "tax_return_reviews",
    "gstr2b_statements",
    "tax_return_filings",
    "tax_return_settlements",
];

/// A return form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum ReturnForm {
    Gstr1,
    Gstr3b,
}

impl ReturnForm {
    pub const ALL: [ReturnForm; 2] = [ReturnForm::Gstr1, ReturnForm::Gstr3b];

    pub fn as_str(&self) -> &'static str {
        match self {
            ReturnForm::Gstr1 => "GSTR1",
            ReturnForm::Gstr3b => "GSTR3B",
        }
    }

    pub fn parse(s: &str) -> Result<Self, CommandError> {
        Self::ALL
            .into_iter()
            .find(|f| f.as_str() == s)
            .ok_or_else(|| invalid("form", "expected GSTR1 or GSTR3B"))
    }
}

/// How often a registration files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Frequency {
    Monthly,
    Quarterly,
}

impl Frequency {
    pub fn as_str(&self) -> &'static str {
        match self {
            Frequency::Monthly => "MONTHLY",
            Frequency::Quarterly => "QUARTERLY",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "MONTHLY" => Some(Frequency::Monthly),
            "QUARTERLY" => Some(Frequency::Quarterly),
            _ => None,
        }
    }

    pub fn months(&self) -> u32 {
        match self {
            Frequency::Monthly => 1,
            Frequency::Quarterly => 3,
        }
    }
}

/// Read `YYYY-MM` as the first day of that month.
pub fn parse_month(field: &str, s: &str) -> Result<NaiveDate, CommandError> {
    let bad = || invalid(field, "use YYYY-MM");
    if s.len() != 7 {
        return Err(bad());
    }
    NaiveDate::parse_from_str(&format!("{s}-01"), "%Y-%m-%d")
        .ok()
        .filter(|d| month_text(*d) == s && (2017..=2100).contains(&d.year()))
        .ok_or_else(bad)
}

pub fn month_text(d: NaiveDate) -> String {
    d.format("%Y-%m").to_string()
}

/// Whether a month begins a quarter of the Indian financial year, which are
/// also calendar quarters.
pub fn starts_quarter(month: NaiveDate) -> bool {
    month.month() % 3 == 1
}

/// A month, or a quarter of the Indian financial year (April to June is Q1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TaxPeriod {
    /// The first day.
    start: NaiveDate,
    /// 1 or 3.
    months: u32,
}

impl TaxPeriod {
    pub fn new(start: NaiveDate, months: u32) -> Result<Self, CommandError> {
        if start.day() != 1 || !matches!(months, 1 | 3) {
            return Err(invalid("period", "a period is one month or one quarter"));
        }
        if months == 3 && !starts_quarter(start) {
            return Err(invalid(
                "period",
                "a quarter starts in April, July, October or January",
            ));
        }
        Ok(TaxPeriod { start, months })
    }

    pub fn parse(start: &str, months: i64) -> Result<Self, CommandError> {
        let months = u32::try_from(months).unwrap_or_default();
        Self::new(parse_month("period_start", start)?, months)
    }

    pub fn start(&self) -> NaiveDate {
        self.start
    }

    pub fn months(&self) -> u32 {
        self.months
    }

    /// The day after the last day. The bounds of `parse_month` keep it in range.
    pub fn next_start(&self) -> NaiveDate {
        self.start
            .checked_add_months(Months::new(self.months))
            .unwrap_or(NaiveDate::MAX)
    }

    /// The last day.
    pub fn end(&self) -> NaiveDate {
        self.next_start().pred_opt().unwrap_or(self.start)
    }

    pub fn contains(&self, d: NaiveDate) -> bool {
        self.start <= d && d <= self.end()
    }

    pub fn start_text(&self) -> String {
        month_text(self.start)
    }

    /// Every month of the period, `YYYY-MM`.
    pub fn month_list(&self) -> Vec<String> {
        (0..self.months)
            .filter_map(|n| self.start.checked_add_months(Months::new(n)))
            .map(month_text)
            .collect()
    }

    /// `2026-10`, or `2026-Q3` for October to December 2026.
    pub fn label(&self) -> String {
        if self.months == 1 {
            return self.start_text();
        }
        let (year, quarter) = match self.start.month() {
            1 => (self.start.year() - 1, 4),
            m => (self.start.year(), (m - 1) / 3),
        };
        format!("{year}-Q{quarter}")
    }

    /// The period as the portal names it: `MMYYYY` of its last month.
    pub fn portal_text(&self) -> String {
        self.end().format("%m%Y").to_string()
    }
}

/// The India GST registration a return belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registration {
    pub id: Uuid,
    /// Upper case, without spaces. It may still be an invalid GSTIN.
    pub gstin: String,
    pub pack_version: String,
    pub account_map: std::collections::HashMap<String, String>,
    pub is_active: bool,
    /// Whether this is the only India registration the workspace has. A
    /// document that names no registration can then only be its own.
    pub sole: bool,
}

impl Registration {
    /// The two-digit state the GSTIN begins with, or nothing.
    pub fn state(&self) -> &str {
        self.gstin.get(..2).unwrap_or_default()
    }
}

pub(crate) fn stmt(sql: &str, values: Vec<Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, values)
}

/// A column that must be there.
pub(crate) fn col<T: sea_orm::TryGetable>(
    row: &QueryResult,
    name: &str,
) -> Result<T, CommandError> {
    row.try_get::<T>("", name).map_err(CommandError::storage)
}

pub(crate) fn uuid_of(text: &str, what: &str) -> Result<Uuid, CommandError> {
    text.parse()
        .map_err(|_| CommandError::dependency(format!("{what}_decode")))
}

const REGISTRATION_SELECT: &str = "SELECT r.id::text AS id, r.registration_number, \
     r.pack_version, r.account_map::text AS account_map, r.is_active, \
     (SELECT COUNT(*) FROM tenant_tax_registrations o \
      WHERE o.pack_id = 'in-gst' AND o.jurisdiction = 'IN')::bigint AS registrations \
     FROM tenant_tax_registrations r WHERE r.pack_id = 'in-gst' AND r.jurisdiction = 'IN'";

fn registration_from(row: &QueryResult) -> Result<Registration, CommandError> {
    let map: String = col(row, "account_map")?;
    Ok(Registration {
        id: uuid_of(&col::<String>(row, "id")?, "registration_id")?,
        gstin: normalize_identity_value(&col::<String>(row, "registration_number")?),
        pack_version: col(row, "pack_version")?,
        account_map: serde_json::from_str(&map)
            .map_err(|_| CommandError::dependency("account_map_decode"))?,
        is_active: col(row, "is_active")?,
        sole: col::<i64>(row, "registrations")? == 1,
    })
}

/// One India GST registration of the workspace.
pub async fn registration(
    tx: &DatabaseTransaction,
    id: &Uuid,
) -> Result<Registration, CommandError> {
    let row = tx
        .query_one(stmt(
            &format!("{REGISTRATION_SELECT} AND r.id = $1::uuid"),
            vec![id.to_string().into()],
        ))
        .await
        .map_err(CommandError::storage)?
        .ok_or_else(|| CommandError::not_found("gst_registration", id))?;
    registration_from(&row)
}

/// The workspace's active India GST registrations, by GSTIN.
pub async fn registrations(tx: &DatabaseTransaction) -> Result<Vec<Registration>, CommandError> {
    tx.query_all(stmt(
        &format!("{REGISTRATION_SELECT} AND r.is_active ORDER BY r.registration_number, r.id"),
        vec![],
    ))
    .await
    .map_err(CommandError::storage)?
    .iter()
    .map(registration_from)
    .collect()
}

/// Whether a request is a person acting directly (requirement 12.5): signed in,
/// on the app's own interface or the local one. Everything an AI does on a
/// person's behalf arrives on another channel, a worker has its own, and an
/// API key is never a person.
pub fn is_persons_direct_call(
    principal: &Principal,
    channel: RequestChannel,
    api_key: bool,
) -> bool {
    !api_key
        && matches!(principal, Principal::User(_))
        && matches!(channel, RequestChannel::Rest | RequestChannel::Local)
}

pub fn require_person(ctx: &ResolvedExecutionContext) -> Result<(), CommandError> {
    if is_persons_direct_call(&ctx.principal(), ctx.channel(), ctx.is_api_key()) {
        Ok(())
    } else {
        Err(CommandError::forbidden("person_required"))
    }
}

/// Serialize the entity's return commands: whichever comes second sees what
/// the first committed.
pub(crate) async fn lock_entity(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
) -> Result<(), CommandError> {
    tx.query_one(stmt(
        "SELECT entity_id FROM legal_entity_profile WHERE entity_id = $1::uuid FOR UPDATE",
        vec![entity_id.to_string().into()],
    ))
    .await
    .map_err(CommandError::storage)?
    .map(|_| ())
    .ok_or_else(|| CommandError::not_found("legal_entity_profile", entity_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn period(start: &str, months: i64) -> TaxPeriod {
        TaxPeriod::parse(start, months).expect("a period")
    }

    #[test]
    fn a_quarter_belongs_to_its_financial_year() {
        for (start, label, portal) in [
            ("2026-04", "2026-Q1", "062026"),
            ("2026-07", "2026-Q2", "092026"),
            ("2026-10", "2026-Q3", "122026"),
            ("2027-01", "2026-Q4", "032027"),
        ] {
            let p = period(start, 3);
            assert_eq!(
                (p.label().as_str(), p.portal_text().as_str()),
                (label, portal)
            );
        }
        assert_eq!(period("2026-02", 1).end().to_string(), "2026-02-28");
        assert_eq!(
            period("2026-10", 3).month_list(),
            ["2026-10", "2026-11", "2026-12"]
        );
        for (start, months) in [("2026-05", 3), ("2026-05", 2), ("2026-13", 1), ("26-05", 1)] {
            assert!(TaxPeriod::parse(start, months).is_err(), "{start} {months}");
        }
    }

    #[test]
    fn only_a_person_on_the_app_itself_acts_directly() {
        let user = Principal::User(Uuid::nil());
        let service = Principal::ServicePrincipal(Uuid::nil());
        for channel in [
            RequestChannel::Rest,
            RequestChannel::Local,
            RequestChannel::Graphql,
            RequestChannel::Mcp,
            RequestChannel::Worker,
        ] {
            let direct = matches!(channel, RequestChannel::Rest | RequestChannel::Local);
            assert_eq!(is_persons_direct_call(&user, channel, false), direct);
            assert!(!is_persons_direct_call(&user, channel, true));
            assert!(!is_persons_direct_call(&service, channel, false));
        }
    }
}
