//! The scheme a GST registration is taxed under (`india-tax-depth`
//! requirement 6): the regular scheme, or the composition scheme of section 10
//! of the CGST Act, where the workspace charges its customers no GST, claims no
//! credit and owes a flat rate on its turnover.
//!
//! Changes are append-only events with a first day. [`scheme_on`] answers for
//! any date; determination, input credit and the issue guards all ask it, so a
//! document is judged by the scheme of its own date. A change can never reach
//! back over an issued document: [`set_scheme`] locks the registration row, an
//! issue takes the same row `FOR SHARE` ([`lock_for_issue`]), and whichever
//! comes second sees what the first one committed.

use std::collections::BTreeMap;
use std::str::FromStr;

use rust_decimal::{Decimal, RoundingStrategy};
use sea_orm::{ConnectionTrait, DatabaseTransaction, DbBackend, Statement, Value};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commands::digest::effect_identity;
use crate::finance::commands::uow::{self, Invocation};
use crate::finance::commands::{CommandError, Execution};
use crate::finance::context::AccountingDate;
use crate::render::format_money;
use crate::tax::commands::{envelope, recorded, require_configure};
use crate::tax::pack::{CompositionRate, PackDescriptor};
use crate::tax::store;

pub const SET_SCHEME_OPERATION: &str = "tax.registration.set_scheme";

/// The sale code a composition taxpayer issues under.
const BILL_OF_SUPPLY_CODE: &str = "BOS0";

/// The composition categories of section 10, as stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CompositionCategory {
    Manufacturer,
    Trader,
    Restaurant,
    Services,
}

impl CompositionCategory {
    pub const ALL: [CompositionCategory; 4] = [
        CompositionCategory::Manufacturer,
        CompositionCategory::Trader,
        CompositionCategory::Restaurant,
        CompositionCategory::Services,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            CompositionCategory::Manufacturer => "MANUFACTURER",
            CompositionCategory::Trader => "TRADER",
            CompositionCategory::Restaurant => "RESTAURANT",
            CompositionCategory::Services => "SERVICES",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.as_str() == s)
    }

    /// The category as a pack's rate rows name it.
    fn pack_name(&self) -> String {
        self.as_str().to_ascii_lowercase()
    }
}

/// The scheme in force on a date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    Regular,
    Composition(CompositionCategory),
}

impl Scheme {
    pub fn is_composition(&self) -> bool {
        matches!(self, Scheme::Composition(_))
    }

    /// The value determination passes as the supplier's `home_scheme`.
    pub fn home_scheme(&self) -> &'static str {
        match self {
            Scheme::Regular => "regular",
            Scheme::Composition(_) => "composition",
        }
    }
}

fn stmt(sql: &str, values: Vec<Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, sql, values)
}

/// The scheme of a registration on a date (`YYYY-MM-DD`): the event with the
/// latest first day on or before it, the later-recorded one when two share a
/// day. A registration with no event is regular.
pub async fn scheme_on(
    tx: &DatabaseTransaction,
    registration_id: &str,
    date: &str,
) -> Result<Scheme, CommandError> {
    let row = tx
        .query_one(stmt(
            "SELECT composition_category FROM tax_registration_schemes \
             WHERE registration_id = $1::uuid AND effective_from <= $2::date \
             ORDER BY effective_from DESC, seq DESC LIMIT 1",
            vec![registration_id.into(), date.into()],
        ))
        .await
        .map_err(CommandError::storage)?;
    let Some(row) = row else {
        return Ok(Scheme::Regular);
    };
    match row
        .try_get::<Option<String>>("", "composition_category")
        .map_err(CommandError::storage)?
    {
        None => Ok(Scheme::Regular),
        Some(category) => CompositionCategory::parse(&category)
            .map(Scheme::Composition)
            .ok_or_else(|| CommandError::dependency("composition_category_decode")),
    }
}

/// Hold the entity's active India registrations as they are until the caller's
/// transaction ends. Issues do not block each other; a scheme change waits for
/// them, and they for it.
pub async fn lock_for_issue(tx: &DatabaseTransaction) -> Result<(), CommandError> {
    tx.query_all(stmt(
        "SELECT id FROM tenant_tax_registrations \
         WHERE jurisdiction = 'IN' AND is_active ORDER BY id FOR SHARE",
        vec![],
    ))
    .await
    .map_err(CommandError::storage)?;
    Ok(())
}

// ----------------------------------------------------------------------
// tax.registration.set_scheme
// ----------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SetScheme {
    pub registration_id: Uuid,
    /// `REGULAR` or `COMPOSITION`.
    pub scheme: String,
    #[serde(default)]
    pub composition_category: Option<CompositionCategory>,
    /// The first day the scheme applies, `YYYY-MM-DD`.
    pub effective_from: String,
}

fn rate_on<'p>(
    rates: &'p [CompositionRate],
    category: CompositionCategory,
    date: &str,
) -> Option<&'p CompositionRate> {
    let name = category.pack_name();
    rates.iter().find(|r| {
        r.category == name
            && r.effective_from.as_deref().is_none_or(|from| from <= date)
            && r.effective_to.as_deref().is_none_or(|to| date <= to)
    })
}

/// Whether a pinned pack version can serve a composition taxpayer from `date`:
/// it has the bill-of-supply code and a rate for the category.
pub fn supports_composition(
    pack: &PackDescriptor,
    category: CompositionCategory,
    date: &str,
) -> bool {
    let code = pack
        .jurisdictions
        .iter()
        .flat_map(|j| &j.codes)
        .any(|c| c.code == BILL_OF_SUPPLY_CODE);
    code && rate_on(&pack.composition_rates, category, date).is_some()
}

struct RegistrationRow {
    pack_id: String,
    pack_version: String,
    jurisdiction: String,
}

/// An active India registration, locked `FOR UPDATE`.
async fn lock_registration(
    tx: &DatabaseTransaction,
    registration_id: &Uuid,
) -> Result<RegistrationRow, CommandError> {
    let row = tx
        .query_one(stmt(
            "SELECT pack_id, pack_version, jurisdiction, is_active \
             FROM tenant_tax_registrations WHERE id = $1::uuid FOR UPDATE",
            vec![registration_id.to_string().into()],
        ))
        .await
        .map_err(CommandError::storage)?
        .ok_or_else(|| CommandError::not_found("tax_registration", registration_id))?;
    let text = |col: &str| {
        row.try_get::<String>("", col)
            .map_err(CommandError::storage)
    };
    if !row
        .try_get::<bool>("", "is_active")
        .map_err(CommandError::storage)?
    {
        return Err(CommandError::forbidden("registration_not_active"));
    }
    let found = RegistrationRow {
        pack_id: text("pack_id")?,
        pack_version: text("pack_version")?,
        jurisdiction: text("jurisdiction")?,
    };
    if found.pack_id != "in-gst" || found.jurisdiction != "IN" {
        return Err(CommandError::forbidden("registration_not_india_gst"));
    }
    Ok(found)
}

/// Whether a document issued on or after `from` would be judged by another
/// scheme than the one it was issued under: one that names the registration on
/// its tax rows or facts, or one that names no registration at all (issued
/// before documents recorded theirs).
async fn issued_on_or_after(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    registration_id: &Uuid,
    from: &str,
) -> Result<bool, CommandError> {
    let row = tx
        .query_one(stmt(
            "SELECT 1 AS present FROM commercial_headers_v2 h \
             WHERE h.entity_id = $1::uuid AND h.status = 'ISSUED' \
               AND h.document_kind IN ('INVOICE', 'BILL', 'CREDIT_NOTE', 'DEBIT_NOTE') \
               AND h.accounting_date >= $3::date \
               AND (EXISTS (SELECT 1 FROM commercial_line_taxes x \
                            WHERE x.header_id = h.header_id \
                              AND x.registration_id = $2::uuid) \
                 OR EXISTS (SELECT 1 FROM commercial_document_gst_facts f \
                            WHERE f.header_id = h.header_id \
                              AND f.registration_id = $2::uuid) \
                 OR (NOT EXISTS (SELECT 1 FROM commercial_line_taxes x \
                                 WHERE x.header_id = h.header_id \
                                   AND x.registration_id IS NOT NULL) \
                     AND NOT EXISTS (SELECT 1 FROM commercial_document_gst_facts f \
                                     WHERE f.header_id = h.header_id))) \
             LIMIT 1",
            vec![
                entity_id.to_string().into(),
                registration_id.to_string().into(),
                from.into(),
            ],
        ))
        .await
        .map_err(CommandError::storage)?;
    Ok(row.is_some())
}

async fn record_scheme(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    input: &SetScheme,
    from: &str,
) -> Result<serde_json::Value, CommandError> {
    let registration = lock_registration(tx, &input.registration_id).await?;
    let entity_id = inv.context.entity_id();
    if issued_on_or_after(tx, &entity_id, &input.registration_id, from).await? {
        return Err(CommandError::forbidden("scheme_backdated"));
    }
    if let Some(category) = input.composition_category {
        let pinned = store::load_pinned_tx(
            tx,
            Some(entity_id),
            &registration.pack_id,
            &registration.jurisdiction,
            &registration.pack_version,
        )
        .await?;
        if !pinned.is_some_and(|p| supports_composition(&p, category, from)) {
            return Err(CommandError::forbidden("scheme_requires_pack_upgrade"));
        }
    }
    let registration_id = input.registration_id.to_string();
    let seq = tx
        .query_one(stmt(
            "SELECT COALESCE(MAX(seq), 0) + 1 AS seq FROM tax_registration_schemes \
             WHERE registration_id = $1::uuid",
            vec![registration_id.clone().into()],
        ))
        .await
        .map_err(CommandError::storage)?
        .ok_or_else(|| CommandError::dependency("scheme_seq"))?
        .try_get::<i32>("", "seq")
        .map_err(CommandError::storage)?;
    let event_id = effect_identity(&inv.command_id, "tax-registration-scheme");
    let category = input.composition_category.map(|c| c.as_str());
    tx.execute(stmt(
        "INSERT INTO tax_registration_schemes \
         (event_id, registration_id, seq, scheme, composition_category, effective_from, \
          command_id, recorded_by_kind, recorded_by_id) \
         VALUES ($1::uuid, $2::uuid, $3, $4, $5, $6::date, $7::uuid, $8, $9::uuid)",
        vec![
            event_id.to_string().into(),
            registration_id.clone().into(),
            seq.into(),
            input.scheme.clone().into(),
            category.into(),
            from.into(),
            inv.command_id.to_string().into(),
            inv.context.principal().kind_str().into(),
            inv.context.principal().id().to_string().into(),
        ],
    ))
    .await
    .map_err(CommandError::storage)?;
    Ok(json!({
        "registration_id": registration_id,
        "event_id": event_id.to_string(),
        "seq": seq,
        "scheme": input.scheme,
        "composition_category": category,
        "effective_from": from,
    }))
}

/// `tax.registration.set_scheme` (requirement 6.1).
pub async fn set_scheme(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
    input: SetScheme,
) -> Result<Execution, CommandError> {
    require_configure(ctx)?;
    match (input.scheme.as_str(), input.composition_category) {
        ("REGULAR", None) | ("COMPOSITION", Some(_)) => {}
        ("REGULAR", Some(_)) => {
            return Err(CommandError::forbidden("composition_category_not_expected"))
        }
        ("COMPOSITION", None) => {
            return Err(CommandError::forbidden("composition_category_required"))
        }
        _ => return Err(CommandError::forbidden("scheme_unknown")),
    }
    let from = AccountingDate::parse(&input.effective_from)
        .map_err(|_| CommandError::forbidden("effective_from_invalid"))?
        .to_db_string();
    let payload = json!({
        "registration_id": input.registration_id.to_string(),
        "scheme": input.scheme,
        "composition_category": input.composition_category,
        "effective_from": from,
    });
    let env = envelope(
        ctx,
        SET_SCHEME_OPERATION,
        key,
        input.registration_id.to_string(),
        payload,
    );
    uow::execute(registry, ctx, env, move |tx, inv| {
        Box::pin(async move {
            let result = record_scheme(tx, &inv, &input, &from).await?;
            Ok(recorded(
                "TAX_REGISTRATION",
                "tax-registration-scheme",
                result["event_id"].as_str().unwrap_or_default(),
                result.clone(),
            ))
        })
    })
    .await
}

/// The scheme events of a registration, newest first day first, and the scheme
/// in force on `date`.
pub async fn history(
    tx: &DatabaseTransaction,
    registration_id: &Uuid,
    date: &str,
) -> Result<serde_json::Value, CommandError> {
    let id = registration_id.to_string();
    let rows = tx
        .query_all(stmt(
            "SELECT seq, scheme, composition_category, effective_from::text AS effective_from, \
                    recorded_by_kind, recorded_by_id::text AS recorded_by_id, created_at \
             FROM tax_registration_schemes WHERE registration_id = $1::uuid \
             ORDER BY effective_from DESC, seq DESC",
            vec![id.clone().into()],
        ))
        .await
        .map_err(CommandError::storage)?;
    let events = rows
        .iter()
        .map(|r| {
            let text = |col: &str| {
                r.try_get::<Option<String>>("", col)
                    .map_err(CommandError::storage)
            };
            Ok(json!({
                "seq": r.try_get::<i32>("", "seq").map_err(CommandError::storage)?,
                "scheme": text("scheme")?,
                "composition_category": text("composition_category")?,
                "effective_from": text("effective_from")?,
                "recorded_by_kind": text("recorded_by_kind")?,
                "recorded_by_id": text("recorded_by_id")?,
                "created_at": r
                    .try_get::<chrono::DateTime<chrono::Utc>>("", "created_at")
                    .map(crate::render::format_utc_isoformat)
                    .map_err(CommandError::storage)?,
            }))
        })
        .collect::<Result<Vec<_>, CommandError>>()?;
    let now = scheme_on(tx, &id, date).await?;
    Ok(json!({
        "registration_id": id,
        "as_of": date,
        "scheme": if now.is_composition() { "COMPOSITION" } else { "REGULAR" },
        "composition_category": match now {
            Scheme::Composition(category) => Some(category.as_str()),
            Scheme::Regular => None,
        },
        "events": events,
    }))
}

// ----------------------------------------------------------------------
// Composition liability (requirement 6.5)
// ----------------------------------------------------------------------

/// The turnover of one issued document: positive for an invoice, negative for a
/// credit note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turnover {
    pub category: CompositionCategory,
    /// Percent text from the pack.
    pub rate: String,
    pub net: Decimal,
}

/// The tax a category owes on its turnover.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Liability {
    pub category: CompositionCategory,
    pub rate: String,
    pub turnover: Decimal,
    pub tax: Decimal,
    pub sgst: Decimal,
    pub cgst: Decimal,
}

/// The composition tax per category and rate: the exact turnover times the
/// rate, rounded once to four places half to even; the SGST half is truncated
/// to four places and CGST is the rest, so the halves always add up. The order
/// of the documents changes nothing.
pub fn liability(documents: &[Turnover]) -> Result<Vec<Liability>, CommandError> {
    let mut totals: BTreeMap<(CompositionCategory, String), Decimal> = BTreeMap::new();
    for d in documents {
        *totals
            .entry((d.category, d.rate.clone()))
            .or_insert(Decimal::ZERO) += d.net;
    }
    totals
        .into_iter()
        .map(|((category, rate), turnover)| {
            let percent = Decimal::from_str(&rate)
                .map_err(|_| CommandError::dependency("composition_rate_decode"))?;
            let tax = (turnover * percent / Decimal::ONE_HUNDRED)
                .round_dp_with_strategy(4, RoundingStrategy::MidpointNearestEven);
            let sgst = (tax / Decimal::TWO).round_dp_with_strategy(4, RoundingStrategy::ToZero);
            Ok(Liability {
                category,
                rate,
                turnover,
                tax,
                sgst,
                cgst: tax - sgst,
            })
        })
        .collect()
}

/// The first and last day of a calendar quarter written `YYYY-Q1` to `YYYY-Q4`
/// (Q1 is January to March).
pub fn quarter_window(quarter: &str) -> Option<(String, String)> {
    let (year, q) = quarter.split_once("-Q")?;
    if year.len() != 4 || !year.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (from, to) = match q {
        "1" => ("01-01", "03-31"),
        "2" => ("04-01", "06-30"),
        "3" => ("07-01", "09-30"),
        "4" => ("10-01", "12-31"),
        _ => return None,
    };
    Some((format!("{year}-{from}"), format!("{year}-{to}")))
}

/// The composition tax of a registration for a quarter. Only documents issued
/// while the registration was under composition count, each at the rate of its
/// own date. Posting the liability is not done here.
pub async fn quarter_liability(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    registration_id: &Uuid,
    quarter: &str,
) -> Result<serde_json::Value, CommandError> {
    let (from, to) =
        quarter_window(quarter).ok_or_else(|| CommandError::forbidden("quarter_invalid"))?;
    let registration = tx
        .query_one(stmt(
            "SELECT pack_id, pack_version, jurisdiction FROM tenant_tax_registrations \
             WHERE id = $1::uuid",
            vec![registration_id.to_string().into()],
        ))
        .await
        .map_err(CommandError::storage)?
        .ok_or_else(|| CommandError::not_found("tax_registration", registration_id))?;
    let column = |col: &str| {
        registration
            .try_get::<String>("", col)
            .map_err(CommandError::storage)
    };
    let pack = store::load_pinned_tx(
        tx,
        Some(*entity_id),
        &column("pack_id")?,
        &column("jurisdiction")?,
        &column("pack_version")?,
    )
    .await?
    .ok_or_else(|| CommandError::dependency("pinned_pack_missing"))?;
    let rows = tx
        .query_all(stmt(
            "SELECT h.accounting_date::text AS on_date, h.document_kind, \
                    h.net_total::text AS net, h.currency = p.functional_currency AS own_currency \
             FROM commercial_headers_v2 h \
             JOIN commercial_document_gst_facts f ON f.header_id = h.header_id \
             JOIN legal_entity_profile p ON p.entity_id = h.entity_id \
             WHERE h.entity_id = $1::uuid AND f.registration_id = $2::uuid \
               AND h.status = 'ISSUED' AND h.document_kind IN ('INVOICE', 'CREDIT_NOTE') \
               AND h.accounting_date BETWEEN $3::date AND $4::date \
             ORDER BY h.accounting_date, h.header_id",
            vec![
                entity_id.to_string().into(),
                registration_id.to_string().into(),
                from.clone().into(),
                to.clone().into(),
            ],
        ))
        .await
        .map_err(CommandError::storage)?;
    let mut schemes: BTreeMap<String, Scheme> = BTreeMap::new();
    let mut documents = Vec::new();
    let mut foreign_currency = 0u32;
    for row in &rows {
        let text = |col: &str| {
            row.try_get::<String>("", col)
                .map_err(CommandError::storage)
        };
        let date = text("on_date")?;
        if !schemes.contains_key(&date) {
            let scheme = scheme_on(tx, &registration_id.to_string(), &date).await?;
            schemes.insert(date.clone(), scheme);
        }
        let Some(Scheme::Composition(category)) = schemes.get(&date).copied() else {
            continue;
        };
        if !row
            .try_get::<bool>("", "own_currency")
            .map_err(CommandError::storage)?
        {
            foreign_currency += 1;
            continue;
        }
        let net = Decimal::from_str(&text("net")?)
            .map_err(|_| CommandError::dependency("net_total_decode"))?;
        let rate = rate_on(&pack.composition_rates, category, &date)
            .ok_or_else(|| CommandError::dependency("composition_rate_missing"))?;
        documents.push(Turnover {
            category,
            rate: rate.rate.clone(),
            net: if text("document_kind")? == "CREDIT_NOTE" {
                -net
            } else {
                net
            },
        });
    }
    let owed = liability(&documents)?;
    let total: Decimal = owed.iter().map(|l| l.tax).sum();
    Ok(json!({
        "registration_id": registration_id.to_string(),
        "quarter": quarter,
        "from": from,
        "to": to,
        "documents": documents.len(),
        // Turnover in another currency is counted here, never converted.
        "foreign_currency_documents": foreign_currency,
        "approximate": pack.approximate,
        "categories": owed.iter().map(|l| json!({
            "category": l.category.as_str(),
            "rate": l.rate,
            "turnover": format_money(&l.turnover),
            "tax": format_money(&l.tax),
            "cgst": format_money(&l.cgst),
            "sgst": format_money(&l.sgst),
        })).collect::<Vec<_>>(),
        "total_tax": format_money(&total),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn bundled() -> PackDescriptor {
        crate::tax::pack::builtin_packs()
            .into_iter()
            .find(|p| p.pack_id == "in-gst")
            .expect("India pack")
    }

    #[test]
    fn a_quarter_is_three_calendar_months() {
        assert_eq!(
            quarter_window("2026-Q2"),
            Some(("2026-04-01".into(), "2026-06-30".into()))
        );
        assert_eq!(
            quarter_window("2026-Q4"),
            Some(("2026-10-01".into(), "2026-12-31".into()))
        );
        for bad in ["2026-Q5", "2026-Q", "26-Q1", "2026Q1", "", "2026-Q01"] {
            assert_eq!(quarter_window(bad), None, "{bad}");
        }
    }

    #[test]
    fn composition_needs_its_code_and_a_rate_on_the_day() {
        let pack = bundled();
        for category in CompositionCategory::ALL {
            assert!(supports_composition(&pack, category, "2026-06-15"));
        }
        // Service providers joined the scheme in 2019.
        assert!(!supports_composition(
            &pack,
            CompositionCategory::Services,
            "2019-03-31"
        ));
        let mut older = pack.clone();
        for j in &mut older.jurisdictions {
            j.codes.retain(|c| c.code != BILL_OF_SUPPLY_CODE);
        }
        assert!(!supports_composition(
            &older,
            CompositionCategory::Trader,
            "2026-06-15"
        ));
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        /// Property 12: Composition liability is exact and order-free. The
        /// liability is the exact turnover times the rate rounded once half to
        /// even, the CGST and SGST halves sum to it, every value renders
        /// unchanged, and the order of the documents changes nothing.
        /// Validates: Requirements 6.5.
        #[test]
        fn p12_composition_liability_is_exact_and_order_free(
            nets in prop::collection::vec((-9_000_000_000i64..9_000_000_000, 0usize..4), 0..20),
            rotate in 0usize..20,
        ) {
            let rates = ["1", "1", "5", "6"];
            let documents: Vec<Turnover> = nets
                .iter()
                .map(|(net, c)| Turnover {
                    category: CompositionCategory::ALL[*c],
                    rate: rates[*c].to_string(),
                    net: Decimal::new(*net, 4),
                })
                .collect();
            let owed = liability(&documents).expect("liability");
            for l in &owed {
                let turnover: Decimal = documents
                    .iter()
                    .filter(|d| d.category == l.category)
                    .map(|d| d.net)
                    .sum();
                let rate = Decimal::from_str(&l.rate).expect("rate");
                let want = (turnover * rate / Decimal::ONE_HUNDRED)
                    .round_dp_with_strategy(4, RoundingStrategy::MidpointNearestEven);
                prop_assert_eq!(l.turnover, turnover);
                prop_assert_eq!(l.tax, want);
                prop_assert_eq!(l.cgst + l.sgst, l.tax);
                for v in [l.turnover, l.tax, l.cgst, l.sgst] {
                    prop_assert_eq!(Decimal::from_str(&format_money(&v)).expect("money"), v);
                }
            }
            let mut moved = documents.clone();
            if !moved.is_empty() {
                let by = rotate % moved.len();
                moved.rotate_left(by);
                moved.reverse();
            }
            prop_assert_eq!(liability(&moved).expect("liability"), owed);
        }
    }
}
