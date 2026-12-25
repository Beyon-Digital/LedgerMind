//! Withholding: income tax a payer deducts (TDS) or a seller collects (TCS)
//! under a named section (`india-tax-depth` requirement 7).
//!
//! The sections are data in a tax pack of type `withholding`: rates by the kind
//! of payee, thresholds, base and rounding, each with the dates it is in force
//! and its source. They never become tax codes. [`determine`] turns one section
//! and the facts of one document into an exact amount; it reads nothing and
//! decides nothing about posting.
//!
//! No rates are bundled with the binary. A section's rate and thresholds are
//! law that changes yearly, and nobody has reviewed a list yet, so the bundled
//! family `in-tds` waits for one ([`bundled_packs`]).

pub mod party;

use std::collections::HashSet;
use std::str::FromStr;

use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};

use super::pack::{parse_pack, AccountRole, PackDescriptor, PackError};

/// The family of India's withholding pack.
pub const INDIA_FAMILY: &str = "in-tds";

/// The withholding packs compiled into the binary, seeded for every workspace
/// like the tax packs. To ship one, add its reviewed descriptor under
/// `tax/packs/` and name it here; `tests/fixtures/withholding-sample.json`
/// shows the format.
pub fn bundled_packs() -> Vec<PackDescriptor> {
    const PACKS: &[&str] = &[];
    PACKS
        .iter()
        .map(|raw| parse_pack(raw).unwrap_or_else(|e| panic!("bundled withholding pack: {e}")))
        .collect()
}

/// Who acts under a section: the payer deducts, or the seller collects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Direction {
    Deduct,
    Collect,
}

impl Direction {
    pub fn as_str(&self) -> &'static str {
        match self {
            Direction::Deduct => "DEDUCT",
            Direction::Collect => "COLLECT",
        }
    }
}

/// The document or money event a section applies on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Event {
    Bill,
    VendorPayment,
    Invoice,
    CustomerReceipt,
}

/// The kind of payee a rate is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DeducteeKind {
    IndividualHuf,
    Other,
}

impl DeducteeKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            DeducteeKind::IndividualHuf => "INDIVIDUAL_HUF",
            DeducteeKind::Other => "OTHER",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "INDIVIDUAL_HUF" => Some(DeducteeKind::IndividualHuf),
            "OTHER" => Some(DeducteeKind::Other),
            _ => None,
        }
    }

    /// The kind a valid PAN states: its fourth character is `P` for a person
    /// and `H` for a Hindu undivided family.
    pub fn of_pan(pan: &str) -> Self {
        match pan.as_bytes().get(3) {
            Some(b'P' | b'H') => DeducteeKind::IndividualHuf,
            _ => DeducteeKind::Other,
        }
    }
}

/// The payees a rate row covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RateFor {
    IndividualHuf,
    Other,
    Any,
}

impl RateFor {
    fn covers(&self, kind: DeducteeKind) -> bool {
        matches!(
            (self, kind),
            (RateFor::Any, _)
                | (RateFor::IndividualHuf, DeducteeKind::IndividualHuf)
                | (RateFor::Other, DeducteeKind::Other)
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SectionRate {
    pub deductee_kind: RateFor,
    /// Percent as decimal text.
    pub rate: String,
}

/// What the rate applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Base {
    /// The document's net, without GST.
    TaxableValue,
    /// The document's total, GST included.
    DocumentTotal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RoundingMode {
    HalfUp,
    HalfEven,
    Up,
}

/// How the amount is rounded: to a multiple of `increment`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Rounding {
    /// `0.01`, `0.1`, `1`, `10` or `100` (of the rupee).
    pub increment: String,
    pub mode: RoundingMode,
}

/// One withholding rule over one window.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Section {
    /// The section as the return names it.
    pub section: String,
    pub name: String,
    pub direction: Direction,
    pub events: Vec<Event>,
    pub rates: Vec<SectionRate>,
    /// Percent when the payee has no valid PAN.
    pub no_pan_rate: String,
    /// Nothing is withheld on a document below this, unless the year's total
    /// has reached the other threshold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold_single: Option<String>,
    /// The year's total for one payee and section from which every document is
    /// withheld on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold_aggregate: Option<String>,
    pub base: Base,
    pub rounding: Rounding,
    /// The pack's account role the withheld amount posts to.
    pub account_role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_to: Option<String>,
    pub source_ref: String,
}

impl Section {
    pub fn in_force_on(&self, date: &str) -> bool {
        self.effective_from
            .as_deref()
            .is_none_or(|from| from <= date)
            && self.effective_to.as_deref().is_none_or(|to| date <= to)
    }
}

/// The section of a pack in force on a date.
pub fn find<'p>(pack: &'p PackDescriptor, section: &str, date: &str) -> Option<&'p Section> {
    pack.withholding_sections
        .iter()
        .find(|s| s.section == section && s.in_force_on(date))
}

fn amount(s: &str) -> Option<Decimal> {
    Decimal::from_str(s)
        .ok()
        .filter(|d| *d >= Decimal::ZERO && d.normalize().scale() <= 4)
}

fn percent(s: &str) -> Option<Decimal> {
    amount(s).filter(|r| *r <= Decimal::ONE_HUNDRED)
}

const INCREMENTS: &[&str] = &["0.01", "0.1", "1", "10", "100"];

/// Structural validation of a pack's sections (requirement 7.1). The closed
/// vocabularies are the enums above; this checks the numbers, the windows and
/// the roles.
pub fn validate_sections(
    pack: &str,
    roles: &[AccountRole],
    sections: &[Section],
) -> Result<(), PackError> {
    for (i, s) in sections.iter().enumerate() {
        let bad = |what: &str| {
            Err(PackError(format!(
                "pack {pack}: withholding section '{}': {what}",
                s.section
            )))
        };
        if s.section.is_empty()
            || s.section.len() > 31
            || !s
                .section
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'))
            || !s.section.starts_with(|c: char| c.is_ascii_alphanumeric())
        {
            return bad("must be 1 to 31 letters, digits, '-', '.' or '_'");
        }
        if s.name.trim().is_empty() || s.source_ref.trim().is_empty() {
            return bad("needs a name and a source_ref");
        }
        let events: HashSet<Event> = s.events.iter().copied().collect();
        if events.is_empty() || events.len() != s.events.len() {
            return bad("events must be a non-empty list with no repeats");
        }
        let allowed = |e: &Event| match s.direction {
            Direction::Deduct => *e != Event::Invoice,
            Direction::Collect => *e == Event::Invoice,
        };
        if !s.events.iter().all(allowed) {
            return bad("names an event its direction cannot act on");
        }
        let covered: HashSet<RateFor> = s.rates.iter().map(|r| r.deductee_kind).collect();
        if covered.len() != s.rates.len()
            || ![DeducteeKind::IndividualHuf, DeducteeKind::Other]
                .iter()
                .all(|k| s.rates.iter().any(|r| r.deductee_kind.covers(*k)))
        {
            return bad("rates must cover every deductee kind once");
        }
        if s.rates.iter().any(|r| percent(&r.rate).is_none()) || percent(&s.no_pan_rate).is_none() {
            return bad("a rate is not a decimal percent from 0 to 100");
        }
        if [&s.threshold_single, &s.threshold_aggregate]
            .into_iter()
            .flatten()
            .any(|t| amount(t).is_none())
        {
            return bad("a threshold is not an amount of zero or more");
        }
        if !INCREMENTS.contains(&s.rounding.increment.as_str()) {
            return bad("the rounding increment must be 0.01, 0.1, 1, 10 or 100");
        }
        let role_ok = roles.iter().any(|r| r.role == s.account_role);
        if !role_ok {
            return bad("names an undeclared account role");
        }
        for d in [&s.effective_from, &s.effective_to].into_iter().flatten() {
            let ok = chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d")
                .is_ok_and(|p| p.format("%Y-%m-%d").to_string() == *d);
            if !ok {
                return bad("a window date is not YYYY-MM-DD");
            }
        }
        if let (Some(from), Some(to)) = (&s.effective_from, &s.effective_to) {
            if from > to {
                return bad("has an inverted effective window");
            }
        }
        let start = |s: &Section| s.effective_from.clone().unwrap_or_default();
        let end = |s: &Section| {
            s.effective_to
                .clone()
                .unwrap_or_else(|| "9999-12-31".into())
        };
        // Two rows of one section (whatever the case it is written in) never
        // apply on the same day.
        if sections[..i].iter().any(|o| {
            o.section.eq_ignore_ascii_case(&s.section) && start(o) <= end(s) && start(s) <= end(o)
        }) {
            return bad("has two rows in force on one date");
        }
    }
    Ok(())
}

// ----------------------------------------------------------------------
// Determination (requirements 7.2, 8.2, 8.3)
// ----------------------------------------------------------------------

/// A lower-deduction certificate held for one party and section.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Certificate {
    pub number: String,
    pub section: String,
    /// Percent as decimal text.
    pub rate: String,
    pub valid_from: String,
    pub valid_to: String,
    /// The most base the certificate covers, as decimal text.
    pub amount_limit: String,
}

/// What has already happened this financial year for one party and section.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct YearToDate {
    /// The base of every document and payment that named the section, withheld
    /// on or not.
    pub base: Decimal,
    /// The part of `base` nothing was withheld on.
    pub not_withheld: Decimal,
}

/// The facts of one document or payment.
#[derive(Debug, Clone)]
pub struct Facts<'a> {
    /// `YYYY-MM-DD`.
    pub date: &'a str,
    /// The payee's valid PAN.
    pub pan: Option<&'a str>,
    pub kind_override: Option<DeducteeKind>,
    /// The certificate that covers this party and section on the date, with
    /// how much base it has already covered.
    pub certificate: Option<(&'a Certificate, Decimal)>,
    pub base: Decimal,
    /// Earlier base the person confirmed withholding on now.
    pub catch_up_base: Decimal,
    pub year: &'a YearToDate,
}

/// Where the rate came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RateSource {
    Certificate,
    NoPan,
    DeducteeKind,
}

impl RateSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            RateSource::Certificate => "CERTIFICATE",
            RateSource::NoPan => "NO_PAN",
            RateSource::DeducteeKind => "DEDUCTEE_KIND",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Determination {
    pub section: String,
    pub rate: String,
    pub rate_source: RateSource,
    pub certificate_number: Option<String>,
    /// Unknown when the party has no valid PAN and nobody stated it.
    pub deductee_kind: Option<DeducteeKind>,
    pub has_pan: bool,
    pub base: Decimal,
    pub catch_up_base: Decimal,
    pub amount: Decimal,
    /// Nothing was withheld because neither threshold was reached.
    pub below_threshold: bool,
    /// The document takes the year over its threshold: the earlier base nothing
    /// was withheld on, for a person to confirm.
    pub catch_up_suggestion: Option<Decimal>,
}

/// Why a determination could not be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// More earlier base than was left without withholding.
    CatchUpExceedsNotWithheld,
    /// The pack holds a value its own validation refuses.
    SectionUnreadable,
}

impl Refusal {
    pub fn reason(&self) -> &'static str {
        match self {
            Refusal::CatchUpExceedsNotWithheld => "catch_up_exceeds_not_withheld",
            Refusal::SectionUnreadable => "withholding_section_unreadable",
        }
    }
}

fn round_to(value: Decimal, rounding: &Rounding) -> Option<Decimal> {
    let increment = Decimal::from_str(&rounding.increment).ok()?;
    let strategy = match rounding.mode {
        RoundingMode::HalfUp => RoundingStrategy::MidpointAwayFromZero,
        RoundingMode::HalfEven => RoundingStrategy::MidpointNearestEven,
        RoundingMode::Up => RoundingStrategy::AwayFromZero,
    };
    Some(
        value
            .checked_div(increment)?
            .round_dp_with_strategy(0, strategy)
            * increment,
    )
}

/// The withholding on one document under one section.
///
/// The rate is the certificate's when one is valid on the date and has room for
/// the whole base; else the section's rate for a payee with no PAN; else the
/// rate of the payee's kind. Nothing is withheld while the document is below
/// the single threshold and the year's total with it is below the aggregate
/// one (a section with only one of them asks only that one). The amount is the
/// base, with any confirmed catch-up, times the rate, rounded as the section
/// says.
pub fn determine(section: &Section, facts: &Facts<'_>) -> Result<Determination, Refusal> {
    let unreadable = Refusal::SectionUnreadable;
    if facts.catch_up_base > facts.year.not_withheld || facts.catch_up_base < Decimal::ZERO {
        return Err(Refusal::CatchUpExceedsNotWithheld);
    }
    let withheld_on = facts.base + facts.catch_up_base;

    let kind = facts
        .kind_override
        .or_else(|| facts.pan.map(DeducteeKind::of_pan));
    let certificate = match &facts.certificate {
        Some((c, used)) => {
            let limit = amount(&c.amount_limit).ok_or(unreadable)?;
            let covers = c.valid_from.as_str() <= facts.date
                && facts.date <= c.valid_to.as_str()
                && used + withheld_on <= limit;
            covers.then_some(*c)
        }
        None => None,
    };
    let (rate, rate_source) = match (certificate, facts.pan, kind) {
        (Some(c), _, _) => (c.rate.as_str(), RateSource::Certificate),
        (None, Some(_), Some(kind)) => (
            section
                .rates
                .iter()
                .find(|r| r.deductee_kind.covers(kind) && r.deductee_kind != RateFor::Any)
                .or_else(|| section.rates.iter().find(|r| r.deductee_kind.covers(kind)))
                .map(|r| r.rate.as_str())
                .ok_or(unreadable)?,
            RateSource::DeducteeKind,
        ),
        _ => (section.no_pan_rate.as_str(), RateSource::NoPan),
    };

    let threshold = |t: &Option<String>| -> Result<Option<Decimal>, Refusal> {
        t.as_deref()
            .map(|t| amount(t).ok_or(unreadable))
            .transpose()
    };
    let single = threshold(&section.threshold_single)?;
    let aggregate = threshold(&section.threshold_aggregate)?;
    let year_with_this = facts.year.base + facts.base;
    let below_threshold = (single.is_some() || aggregate.is_some())
        && single.is_none_or(|t| facts.base < t)
        && aggregate.is_none_or(|t| year_with_this < t);
    let crosses = aggregate.is_some_and(|t| facts.year.base < t && year_with_this >= t);

    let percent = percent(rate).ok_or(unreadable)?;
    let amount = if below_threshold {
        Decimal::ZERO
    } else {
        round_to(
            withheld_on * percent / Decimal::ONE_HUNDRED,
            &section.rounding,
        )
        .ok_or(unreadable)?
    };
    Ok(Determination {
        section: section.section.clone(),
        rate: rate.to_string(),
        rate_source,
        certificate_number: certificate.map(|c| c.number.clone()),
        deductee_kind: kind,
        has_pan: facts.pan.is_some(),
        base: facts.base,
        catch_up_base: facts.catch_up_base,
        amount,
        below_threshold,
        catch_up_suggestion: (crosses && facts.year.not_withheld > Decimal::ZERO)
            .then_some(facts.year.not_withheld),
    })
}

/// The Indian financial year a date falls in: its name (`2026-27`) and its
/// first and last day.
pub fn financial_year(date: chrono::NaiveDate) -> (String, String, String) {
    use chrono::Datelike;
    let start = if date.month() >= 4 {
        date.year()
    } else {
        date.year() - 1
    };
    (
        format!("{start}-{:02}", (start + 1).rem_euclid(100)),
        format!("{start}-04-01"),
        format!("{}-03-31", start + 1),
    )
}

/// The first and last day of a financial year named `2026-27`.
pub fn financial_year_window(name: &str) -> Option<(String, String)> {
    let start: i32 = name.get(..4)?.parse().ok()?;
    let (label, from, to) = financial_year(chrono::NaiveDate::from_ymd_opt(start, 4, 1)?);
    (label == name).then_some((from, to))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    pub(crate) fn sample() -> PackDescriptor {
        parse_pack(include_str!(
            "../../../tests/fixtures/withholding-sample.json"
        ))
        .expect("the sample withholding pack")
    }

    fn section(single: Option<&str>, aggregate: Option<&str>) -> Section {
        let mut s = sample().withholding_sections[0].clone();
        s.threshold_single = single.map(str::to_string);
        s.threshold_aggregate = aggregate.map(str::to_string);
        s
    }

    #[test]
    fn the_sample_pack_is_valid_and_names_its_windows() {
        let pack = sample();
        assert!(find(&pack, "S1", "2026-06-15").is_some());
        assert!(find(&pack, "s1", "2026-06-15").is_none());
        assert!(find(&pack, "S9", "2026-06-15").is_none());
        assert!(bundled_packs().is_empty(), "no reviewed rates are bundled");
    }

    #[test]
    fn each_malformed_section_is_refused() {
        type Break = fn(&mut Section);
        let cases: [(Break, &str); 11] = [
            (|s| s.section = "1 94".into(), "1 to 31"),
            (|s| s.events.clear(), "events"),
            (|s| s.events = vec![Event::Invoice], "direction"),
            (
                |s| {
                    s.rates.pop();
                },
                "every deductee kind",
            ),
            (|s| s.rates[0].rate = "101".into(), "percent"),
            (|s| s.rates[0].rate = "ten".into(), "percent"),
            (|s| s.no_pan_rate = "-1".into(), "percent"),
            (|s| s.threshold_single = Some("-5".into()), "threshold"),
            (|s| s.rounding.increment = "0.3".into(), "increment"),
            (|s| s.account_role = "NOWHERE".into(), "undeclared"),
            (
                |s| {
                    s.effective_from = Some("2026-04-02".into());
                    s.effective_to = Some("2026-04-01".into());
                },
                "inverted",
            ),
        ];
        let pack = sample();
        for (break_it, why) in cases {
            let mut s = pack.withholding_sections[0].clone();
            break_it(&mut s);
            let err = validate_sections("p", &pack.account_roles, &[s]).unwrap_err();
            assert!(err.0.contains(why), "{err} should mention {why}");
        }
        let s = pack.withholding_sections[0].clone();
        let err = validate_sections("p", &pack.account_roles, &[s.clone(), s]).unwrap_err();
        assert!(err.0.contains("two rows"), "{err}");
        for (field, value) in [
            ("direction", "SIDEWAYS"),
            ("base", "HALF"),
            ("events", "BILLS"),
        ] {
            let mut raw = serde_json::to_value(&pack.withholding_sections[0]).unwrap();
            raw[field] = if field == "events" {
                serde_json::json!([value])
            } else {
                serde_json::json!(value)
            };
            assert!(serde_json::from_value::<Section>(raw).is_err(), "{field}");
        }
    }

    #[test]
    fn a_financial_year_starts_in_april() {
        let on = |d: &str| financial_year(d.parse().unwrap()).0;
        assert_eq!(on("2026-03-31"), "2025-26");
        assert_eq!(on("2026-04-01"), "2026-27");
        assert_eq!(on("2099-12-31"), "2099-00");
        assert_eq!(
            financial_year_window("2026-27"),
            Some(("2026-04-01".into(), "2027-03-31".into()))
        );
        assert_eq!(financial_year_window("2026-28"), None);
        assert_eq!(financial_year_window("2026"), None);
    }

    #[test]
    fn a_pan_says_who_the_payee_is() {
        assert_eq!(
            DeducteeKind::of_pan("ABCPD1234E"),
            DeducteeKind::IndividualHuf
        );
        assert_eq!(
            DeducteeKind::of_pan("ABCHD1234E"),
            DeducteeKind::IndividualHuf
        );
        assert_eq!(DeducteeKind::of_pan("ABCCD1234E"), DeducteeKind::Other);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(512))]

        /// Property 14: Withholding determination is deterministic. The rate is
        /// the certificate's (valid and within its limit), then the no-PAN
        /// rate, then the payee kind's; the amount is the base times the rate,
        /// rounded as the section says; it is zero below both thresholds; and a
        /// document that crosses the year's threshold yields a suggestion, never
        /// a deduction nobody confirmed.
        /// Validates: Requirements 7.2, 8.2, 8.3.
        #[test]
        fn p14_determination_is_deterministic(
            base in 0i64..1_000_000_000,
            year in 0i64..1_000_000_000,
            open_share in 0u32..=100,
            confirm in any::<bool>(),
            single in prop::option::of(0u32..100_000),
            aggregate in prop::option::of(0u32..100_000),
            pan in prop::option::of(prop::sample::select(vec!["ABCPD1234E", "ABCCD1234E"])),
            kind in prop::option::of(prop::sample::select(vec![
                DeducteeKind::IndividualHuf, DeducteeKind::Other,
            ])),
            certificate in prop::option::of((0i64..2_000_000_000, 0i64..1_000_000_000, any::<bool>())),
            mode in prop::sample::select(vec![
                RoundingMode::HalfUp, RoundingMode::HalfEven, RoundingMode::Up,
            ]),
        ) {
            let text = |v: u32| v.to_string();
            let mut s = section(
                single.map(text).as_deref(),
                aggregate.map(text).as_deref(),
            );
            s.rounding = Rounding { increment: "1".into(), mode };
            let base = Decimal::new(base, 4);
            let year_base = Decimal::new(year, 4);
            let not_withheld = (year_base * Decimal::from(open_share) / Decimal::ONE_HUNDRED)
                .round_dp(4);
            let year = YearToDate { base: year_base, not_withheld };
            let held = certificate.map(|(limit, used, valid)| (
                Certificate {
                    number: "C-1".into(),
                    section: s.section.clone(),
                    rate: "0.5".into(),
                    valid_from: "2026-04-01".into(),
                    valid_to: if valid { "2027-03-31".into() } else { "2026-05-31".into() },
                    amount_limit: Decimal::new(limit, 4).to_string(),
                },
                Decimal::new(used, 4),
            ));
            let facts = |catch_up_base| Facts {
                date: "2026-06-15",
                pan,
                kind_override: kind,
                certificate: held.as_ref().map(|(c, used)| (c, *used)),
                base,
                catch_up_base,
                year: &year,
            };
            let first = determine(&s, &facts(Decimal::ZERO)).expect("determined");
            prop_assert_eq!(&first, &determine(&s, &facts(Decimal::ZERO)).expect("again"));

            // Thresholds: at one means reached.
            let with_this = year_base + base;
            let under_single = single.is_none_or(|t| base < Decimal::from(t));
            let under_year = aggregate.is_none_or(|t| with_this < Decimal::from(t));
            let below = (single.is_some() || aggregate.is_some()) && under_single && under_year;
            prop_assert_eq!(first.below_threshold, below);
            let crosses = aggregate
                .is_some_and(|t| year_base < Decimal::from(t) && with_this >= Decimal::from(t));
            prop_assert_eq!(
                first.catch_up_suggestion,
                (crosses && not_withheld > Decimal::ZERO).then_some(not_withheld)
            );

            let catch_up = match first.catch_up_suggestion {
                Some(suggested) if confirm => suggested,
                _ => Decimal::ZERO,
            };
            let d = determine(&s, &facts(catch_up)).expect("determined");
            let on = base + catch_up;
            let certified = held.as_ref().is_some_and(|(c, used)| {
                c.valid_to == "2027-03-31"
                    && *used + on <= Decimal::from_str(&c.amount_limit).unwrap()
            });
            let individual = kind
                .or(pan.map(DeducteeKind::of_pan))
                == Some(DeducteeKind::IndividualHuf);
            let (rate, source) = if certified {
                ("0.5", RateSource::Certificate)
            } else if pan.is_none() {
                (s.no_pan_rate.as_str(), RateSource::NoPan)
            } else if individual {
                (s.rates[0].rate.as_str(), RateSource::DeducteeKind)
            } else {
                (s.rates[1].rate.as_str(), RateSource::DeducteeKind)
            };
            prop_assert_eq!((d.rate.as_str(), d.rate_source), (rate, source));
            prop_assert_eq!(d.certificate_number.is_some(), certified);

            let exact = on * Decimal::from_str(rate).unwrap() / Decimal::ONE_HUNDRED;
            if below {
                prop_assert_eq!(d.amount, Decimal::ZERO);
            } else {
                prop_assert_eq!(d.amount, d.amount.trunc(), "a whole rupee");
                let off = d.amount - exact;
                match mode {
                    RoundingMode::Up => {
                        prop_assert!(off >= Decimal::ZERO && off < Decimal::ONE)
                    }
                    _ => prop_assert!(off.abs() <= Decimal::new(5, 1)),
                }
            }
            // More catch-up than was left open is refused.
            prop_assert_eq!(
                determine(&s, &facts(not_withheld + Decimal::ONE)),
                Err(Refusal::CatchUpExceedsNotWithheld)
            );
        }
    }
}
