//! Tax determination on documents: the pure core (roadmap Phase 5c, spec
//! `india-tax-determination`, requirements 1.3 to 1.7 and 2.1 to 2.8).
//!
//! Determination chooses a tax code (or "no tax") for one document line from
//! facts about the line's item, the counterparty, the place of supply, the
//! document's direction and tax date, and the tenant's determining
//! registration. It never calls a model and never reads the clock: the same
//! facts, registrations, pack versions and tax date always give the same
//! outcome, whatever the order of the document's lines.
//!
//! * [`place_of_supply`] decides where a supply is taxed (requirement 1.6);
//! * [`determine`] resolves the ONE determining registration with its own
//!   regions (requirement 1.7) through [`Resolver::resolve_for`] and narrows
//!   the answer with [`narrow`] (requirements 2.1 to 2.6);
//! * [`settle`] applies the person's or caller's choice to that outcome
//!   (requirements 3.2 to 3.4 and 2.11).
//!
//! The place-of-supply rules are India's (the only pack with category rules
//! in this phase): regions are two-digit GST state codes, the representation
//! the party master stores. Every other registration is non-determining, so
//! its documents never reach this module's decisions.
//!
//! Loading the facts, writing the line columns and the issue-time re-check
//! are the callers' work; nothing here touches the database.

use serde::Serialize;
use serde_json::{json, Value};

use crate::finance::commercial::master_data::types::{AddressKind, CatalogItemKind};
use crate::finance::commercial::master_data::validate::{
    gstin_parts, normalize_identity_value, state_code_for_region, state_name,
};
use crate::tax::rcm::{self, RcmFacts};
use crate::tax::registrations::{ResolveRequest, ResolveRow, Resolver, TaxRegistration};
use crate::tax::types::TaxDirection;
use crate::tax::TaxError;

use super::error::DocumentError;
use super::types::{TaxSource, NO_DETERMINING_REGISTRATION};

/// The longest reason a person or a derived draft may give for a tax choice
/// (requirement 3.1).
pub const REASON_MAX_CHARS: usize = 500;

/// The country recorded for a place of supply that was overridden to
/// `export`: ISO 3166's "unknown or unspecified". Any country other than the
/// registration's own makes an Indian supply an export.
pub const OUTSIDE_INDIA: &str = "ZZ";

const INDIA: &str = "IN";

// ----------------------------------------------------------------------
// Facts
// ----------------------------------------------------------------------

/// One of the party's addresses: the primary address of its kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressFacts {
    pub kind: AddressKind,
    /// ISO 3166 alpha-2 country code as stored.
    pub country: String,
    /// Region text as stored (a state name, alias, abbreviation or free text).
    pub region: Option<String>,
}

/// What determination reads about the counterparty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PartyFacts {
    /// Lower-case treatment in the determination vocabulary (`registered`,
    /// `unregistered`, `composition`, `sez`, `overseas`), when known.
    pub treatment: Option<String>,
    /// The two-digit GST state code of the party's valid GSTIN.
    pub gstin_state: Option<String>,
    /// The party's primary address of each kind, in a stable order (the
    /// first of a kind wins).
    pub addresses: Vec<AddressFacts>,
}

impl PartyFacts {
    /// The facts of a party from what is stored (requirement 1.5): the
    /// stored `tax_treatment` lower-cased; when it is not set and the party
    /// holds a valid GSTIN, `registered`; otherwise unknown. A missing GSTIN
    /// never makes a party `unregistered`.
    pub fn from_stored(
        stored_treatment: Option<&str>,
        gstin: Option<&str>,
        addresses: Vec<AddressFacts>,
    ) -> Self {
        let gstin_state = gstin
            .map(normalize_identity_value)
            .and_then(|g| gstin_parts(&g).map(|(state, _)| state.to_string()));
        let stored = stored_treatment
            .map(|t| t.trim().to_ascii_lowercase())
            .filter(|t| !t.is_empty());
        let treatment = stored.or_else(|| gstin_state.is_some().then(|| "registered".to_string()));
        Self {
            treatment,
            gstin_state,
            addresses,
        }
    }
}

/// What determination reads about the line's item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemFacts {
    pub category: Option<String>,
    pub hsn_sac: Option<String>,
    pub kind: CatalogItemKind,
}

/// The tenant's own location for one registration. India: the state embedded
/// in the registration's GSTIN, as a two-digit GST state code.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Home {
    pub region: Option<String>,
}

impl Home {
    /// The home of a registration. A GSTIN that does not validate leaves the
    /// home state unknown (it is never guessed); registrations outside India
    /// have no home region in this phase.
    pub fn of_registration(registration: &TaxRegistration) -> Self {
        let region = (registration.jurisdiction == INDIA)
            .then(|| normalize_identity_value(&registration.registration_number))
            .and_then(|number| gstin_parts(&number).map(|(state, _)| state.to_string()));
        Self { region }
    }
}

/// A draft's place-of-supply override (requirement 3.7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PosOverride {
    /// The supply is an export.
    Export,
    /// A two-digit GST state code.
    State(String),
}

impl PosOverride {
    /// `export`, or a two-digit GST state code; anything else is not an
    /// override.
    pub fn parse(value: &str) -> Option<Self> {
        let value = value.trim();
        if value.eq_ignore_ascii_case("export") {
            return Some(PosOverride::Export);
        }
        state_name(value).map(|_| PosOverride::State(value.to_string()))
    }
}

/// Which fact a place of supply was taken from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PosSource {
    Override,
    ShippingAddress,
    BillingAddress,
    RegisteredAddress,
    Gstin,
    HomeState,
    Unknown,
}

impl PosSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            PosSource::Override => "override",
            PosSource::ShippingAddress => "shipping_address",
            PosSource::BillingAddress => "billing_address",
            PosSource::RegisteredAddress => "registered_address",
            PosSource::Gstin => "gstin",
            PosSource::HomeState => "home_state",
            PosSource::Unknown => "unknown",
        }
    }
}

/// The two sides a registration compares to classify a supply, in the
/// registration's own representation: the counterparty side (`country`,
/// `region`) and the home side (`home_region`).
///
/// For a sale the counterparty side is where the supply is taxed. For a
/// purchase it is the supplier's location, compared with the home state where
/// the supply is taxed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaceOfSupply {
    pub country: Option<String>,
    pub region: Option<String>,
    pub home_region: Option<String>,
    /// Where the counterparty side came from.
    pub source: PosSource,
}

impl PlaceOfSupply {
    fn is_known(&self) -> bool {
        self.country.is_some() || self.region.is_some()
    }
}

#[derive(Debug, Clone, Copy)]
enum Place {
    Address(AddressKind),
    Gstin,
}

impl Place {
    fn source(self) -> PosSource {
        match self {
            Place::Address(AddressKind::Shipping) => PosSource::ShippingAddress,
            Place::Address(AddressKind::Billing) => PosSource::BillingAddress,
            Place::Address(_) => PosSource::RegisteredAddress,
            Place::Gstin => PosSource::Gstin,
        }
    }
}

/// A sale of goods is taxed where the goods go.
const GOODS_SOURCES: [Place; 4] = [
    Place::Address(AddressKind::Shipping),
    Place::Address(AddressKind::Billing),
    Place::Address(AddressKind::Registered),
    Place::Gstin,
];
/// A sale of services is taxed where the recipient is.
const SERVICE_SOURCES: [Place; 3] = [
    Place::Gstin,
    Place::Address(AddressKind::Billing),
    Place::Address(AddressKind::Registered),
];
/// A purchase is compared with where the supplier is.
const SUPPLIER_SOURCES: [Place; 3] = [
    Place::Gstin,
    Place::Address(AddressKind::Registered),
    Place::Address(AddressKind::Billing),
];

enum Located {
    State(String),
    Foreign(String),
}

fn locate(party: &PartyFacts, place: Place) -> Option<Located> {
    // A party stated to be overseas has no Indian location, whatever its
    // records say.
    let overseas = party.treatment.as_deref() == Some("overseas");
    match place {
        Place::Gstin => (!overseas)
            .then(|| party.gstin_state.clone().map(Located::State))
            .flatten(),
        Place::Address(kind) => {
            let address = party.addresses.iter().find(|a| a.kind == kind)?;
            let country = address.country.trim().to_ascii_uppercase();
            if country.is_empty() {
                None
            } else if country != INDIA {
                Some(Located::Foreign(country))
            } else if overseas {
                None
            } else {
                address
                    .region
                    .as_deref()
                    .and_then(state_code_for_region)
                    .map(|code| Located::State(code.to_string()))
            }
        }
    }
}

fn first_located(party: &PartyFacts, sources: &[Place]) -> Option<(Located, PosSource)> {
    sources
        .iter()
        .find_map(|p| locate(party, *p).map(|l| (l, p.source())))
}

fn sides(found: Option<(Located, PosSource)>) -> (Option<String>, Option<String>, PosSource) {
    match found {
        Some((Located::State(code), source)) => (Some(INDIA.to_string()), Some(code), source),
        Some((Located::Foreign(country), source)) => (Some(country), None, source),
        None => (None, None, PosSource::Unknown),
    }
}

/// The place of supply of one line (requirement 1.6), the first that is
/// known:
/// 1. the draft's override;
/// 2. a sale of goods: the party's primary `SHIPPING` address, then
///    `BILLING`, then `REGISTERED`, then the GSTIN's state;
/// 3. a sale of services, or of no item: the GSTIN's state, then the
///    `BILLING` address, then `REGISTERED`; for an unregistered party with
///    none of these, the home state (the supplier's location);
/// 4. a purchase: the home state, compared with the supplier's location (the
///    GSTIN's state, then the `REGISTERED` address, then `BILLING`).
///
/// An address outside India makes the counterparty country that country; a
/// region text that names no state stays unknown and is never guessed. An
/// override on a purchase states the place of supply itself, which then
/// replaces the home state in the comparison.
pub fn place_of_supply(
    direction: TaxDirection,
    party: &PartyFacts,
    item: Option<&ItemFacts>,
    home: &Home,
    override_: Option<&PosOverride>,
) -> PlaceOfSupply {
    match (direction, override_) {
        (_, Some(PosOverride::Export)) => PlaceOfSupply {
            country: Some(OUTSIDE_INDIA.to_string()),
            region: None,
            home_region: home.region.clone(),
            source: PosSource::Override,
        },
        (TaxDirection::Output, Some(PosOverride::State(state))) => PlaceOfSupply {
            country: Some(INDIA.to_string()),
            region: Some(state.clone()),
            home_region: home.region.clone(),
            source: PosSource::Override,
        },
        (TaxDirection::Input, Some(PosOverride::State(state))) => {
            let (country, region, _) = sides(first_located(party, &SUPPLIER_SOURCES));
            PlaceOfSupply {
                country,
                region,
                home_region: Some(state.clone()),
                source: PosSource::Override,
            }
        }
        (TaxDirection::Input, None) => {
            let (country, region, source) = sides(first_located(party, &SUPPLIER_SOURCES));
            PlaceOfSupply {
                country,
                region,
                home_region: home.region.clone(),
                source,
            }
        }
        (TaxDirection::Output, None) => {
            let goods = item.is_some_and(|i| i.kind == CatalogItemKind::Good);
            let sources: &[Place] = if goods {
                &GOODS_SOURCES
            } else {
                &SERVICE_SOURCES
            };
            let mut found = first_located(party, sources);
            if found.is_none() && !goods && party.treatment.as_deref() == Some("unregistered") {
                found = home
                    .region
                    .clone()
                    .map(|state| (Located::State(state), PosSource::HomeState));
            }
            let (country, region, source) = sides(found);
            PlaceOfSupply {
                country,
                region,
                home_region: home.region.clone(),
                source,
            }
        }
    }
}

// ----------------------------------------------------------------------
// Determination
// ----------------------------------------------------------------------

/// One suggestion of the determining registration that can be used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Candidate {
    pub registration_id: String,
    pub code: String,
    pub name: String,
    pub jurisdiction: String,
    pub supply: String,
}

impl From<ResolveRow> for Candidate {
    fn from(row: ResolveRow) -> Self {
        Self {
            registration_id: row.registration_id,
            code: row.code.code,
            name: row.code.name,
            jurisdiction: row.code.jurisdiction,
            supply: row.code.supply,
        }
    }
}

/// What determination says about one line, before any choice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Determined {
    /// The entity has no determining registration (requirement 1.2).
    NotEngaged,
    /// Exactly one candidate remains (requirement 2.2).
    One {
        code: String,
        registration_id: String,
        jurisdiction: String,
        supply: String,
    },
    /// The provider states the supply is outside the document tax
    /// (requirement 2.5).
    NotTaxable { reason: String },
    /// No single answer (requirements 2.3 and 2.6): `reason` is
    /// `ambiguous_registration`, `no_candidate`, `missing_fact:<fact>` or
    /// `ambiguous:<codes>`.
    Unresolved {
        reason: String,
        candidates: Vec<Candidate>,
    },
}

impl Determined {
    /// The one determined code, if there is one.
    pub fn code(&self) -> Option<&str> {
        match self {
            Determined::One { code, .. } => Some(code),
            _ => None,
        }
    }

    /// The outcome as a token for refusals and audit notes: the determined
    /// code, else `not_taxable`, `unresolved` or `not_engaged`.
    pub fn token(&self) -> String {
        match self {
            Determined::One { code, .. } => code.clone(),
            Determined::NotTaxable { .. } => "not_taxable".to_string(),
            Determined::Unresolved { .. } => "unresolved".to_string(),
            Determined::NotEngaged => "not_engaged".to_string(),
        }
    }

    /// The codes this outcome leaves open: the determined code, or the
    /// candidates of an unresolved line.
    pub fn candidate_codes(&self) -> Vec<&str> {
        match self {
            Determined::One { code, .. } => vec![code.as_str()],
            Determined::Unresolved { candidates, .. } => {
                candidates.iter().map(|c| c.code.as_str()).collect()
            }
            _ => Vec::new(),
        }
    }
}

/// Narrow the answer of the determining registration to an outcome
/// (requirements 2.1 to 2.6).
///
/// `rows` are the resolver's rows for that one registration, `outside` its
/// provider's out-of-scope reason, `determining` how many determining
/// registrations the entity has, and `missing` the facts that were not known,
/// most useful first. Only `available` rows count. A provider's out-of-scope
/// reason comes before the candidates: a purchase from a supplier that does
/// not charge the tax is not taxed whatever codes would fit.
pub fn narrow(
    rows: Vec<ResolveRow>,
    outside: Option<&'static str>,
    determining: usize,
    missing: &[&str],
) -> Determined {
    match determining {
        0 => return Determined::NotEngaged,
        1 => {}
        _ => {
            return Determined::Unresolved {
                reason: "ambiguous_registration".to_string(),
                candidates: Vec::new(),
            }
        }
    }
    if let Some(reason) = outside {
        return Determined::NotTaxable {
            reason: reason.to_string(),
        };
    }
    let mut candidates: Vec<Candidate> = rows
        .into_iter()
        .filter(|r| r.code.available)
        .map(Candidate::from)
        .collect();
    match candidates.len() {
        0 => Determined::Unresolved {
            reason: "no_candidate".to_string(),
            candidates,
        },
        1 => {
            let only = candidates.remove(0);
            Determined::One {
                code: only.code,
                registration_id: only.registration_id,
                jurisdiction: only.jurisdiction,
                supply: only.supply,
            }
        }
        _ => {
            let reason = match missing.first() {
                Some(fact) => format!("missing_fact:{fact}"),
                None => {
                    let codes: Vec<&str> = candidates.iter().map(|c| c.code.as_str()).collect();
                    format!("ambiguous:{}", codes.join(","))
                }
            };
            Determined::Unresolved { reason, candidates }
        }
    }
}

/// The facts of one line that determination reads.
#[derive(Debug, Clone)]
pub struct LineFacts<'a> {
    pub direction: TaxDirection,
    pub party: &'a PartyFacts,
    pub item: Option<&'a ItemFacts>,
    pub place_override: Option<&'a PosOverride>,
    /// A person's answer to whether reverse charge applies (requirement 4.7 of
    /// `india-tax-depth`). It replaces the pack rules' answer, and only for a
    /// version that lists such rules.
    pub reverse_charge: Option<bool>,
    /// The scheme the workspace is taxed under on the date, as a supplier:
    /// `regular` or `composition`. Read on sales only.
    pub home_scheme: &'a str,
    /// The date determination runs for, `YYYY-MM-DD` (requirement 1.8).
    pub tax_date: &'a str,
}

/// An outcome with the record of how it was reached (requirement 1.9).
#[derive(Debug, Clone, PartialEq)]
pub struct Determination {
    pub outcome: Determined,
    /// Every fact used, the facts that were unknown, the candidates, the
    /// registration with its pack version, the tax date and the outcome's
    /// reason: the line's `tax_determination` record.
    pub record: Value,
}

fn missing_facts(place: &PlaceOfSupply, item: Option<&ItemFacts>) -> Vec<&'static str> {
    let mut missing = Vec::new();
    if !place.is_known() {
        missing.push("place_of_supply");
    }
    if place.home_region.is_none() {
        missing.push("home_state");
    }
    if item.and_then(|i| i.category.as_deref()).is_none() {
        missing.push("item_category");
    }
    missing
}

fn outcome_record(outcome: &Determined) -> Value {
    match outcome {
        Determined::NotEngaged => json!({ "reason": NO_DETERMINING_REGISTRATION }),
        Determined::One {
            code,
            jurisdiction,
            supply,
            ..
        } => json!({
            "outcome": "determined",
            "code": code,
            "jurisdiction": jurisdiction,
            "supply": supply,
        }),
        Determined::NotTaxable { reason } => json!({
            "outcome": "not_taxable",
            "reason": reason,
        }),
        Determined::Unresolved { reason, candidates } => json!({
            "outcome": "unresolved",
            "reason": reason,
            "candidates": candidates,
        }),
    }
}

/// Determine one line against the entity's registrations (requirements 1.3,
/// 1.7, 2.1 to 2.6). The direction comes from the document kind, never from
/// the caller. The ONE determining registration is resolved with its own
/// home state and the counterparty regions computed for it; no region is
/// shared with another registration.
pub fn determine(resolver: &Resolver, facts: &LineFacts<'_>) -> Result<Determination, TaxError> {
    let determining = resolver.determining();
    let count = determining.len();
    let Some(registration) = determining.first().filter(|_| count == 1).copied() else {
        let outcome = narrow(Vec::new(), None, count, &[]);
        let record = outcome_record(&outcome);
        return Ok(Determination { outcome, record });
    };

    let home = Home::of_registration(registration);
    let place = place_of_supply(
        facts.direction,
        facts.party,
        facts.item,
        &home,
        facts.place_override,
    );
    // A version that lists reverse-charge rules says whether the supply is on
    // reverse charge (requirement 4.7 of `india-tax-depth`), and its outward
    // codes are limited by the workspace's scheme on the date. A version that
    // lists none is asked neither, so it resolves as it always did.
    let depth = resolver
        .descriptor_for(&registration.id)
        .is_some_and(|d| d.declared_rcm_rules().is_some());
    let stated = facts.reverse_charge.filter(|_| depth);
    let by_rule = resolver.descriptor_for(&registration.id).and_then(|d| {
        rcm::reverse_charge(
            d.declared_rcm_rules(),
            &RcmFacts {
                direction: Some(facts.direction.as_str()),
                item_category: facts.item.and_then(|i| i.category.as_deref()),
                sac: facts
                    .item
                    .and_then(|i| i.hsn_sac.as_deref())
                    .filter(|code| !code.is_empty()),
                party_treatment: facts.party.treatment.as_deref(),
            },
        )
    });
    let reverse_charge = stated.or(by_rule);
    let home_scheme =
        (depth && facts.direction == TaxDirection::Output).then(|| facts.home_scheme.to_string());
    let request = ResolveRequest {
        registration_id: None,
        jurisdiction: None,
        counterparty_country: place.country.clone(),
        counterparty_region: place.region.clone(),
        home_region: place.home_region.clone(),
        document_date: Some(facts.tax_date.to_string()),
        direction: Some(facts.direction.as_str().to_string()),
        item_category: facts.item.and_then(|i| i.category.clone()),
        party_treatment: facts.party.treatment.clone(),
        reverse_charge,
        home_scheme: home_scheme.clone(),
    };
    let rows = resolver.resolve_for(&registration.id, &request)?;
    let outside = resolver.outside_scope_for(&registration.id, &request);
    let missing = missing_facts(&place, facts.item);
    let outcome = narrow(rows, outside, count, &missing);

    let mut record = outcome_record(&outcome);
    if let Value::Object(map) = &mut record {
        map.insert("registration_id".into(), json!(registration.id));
        map.insert("pack_id".into(), json!(registration.pack_id));
        map.insert("pack_version".into(), json!(registration.pack_version));
        map.insert("tax_date".into(), json!(facts.tax_date));
        map.insert("direction".into(), json!(facts.direction.as_str()));
        map.insert("party_treatment".into(), json!(facts.party.treatment));
        map.insert(
            "item_category".into(),
            json!(facts.item.and_then(|i| i.category.as_deref())),
        );
        map.insert(
            "hsn_sac".into(),
            json!(facts.item.and_then(|i| i.hsn_sac.as_deref())),
        );
        map.insert(
            "item_kind".into(),
            json!(facts.item.map(|i| i.kind.as_str())),
        );
        map.insert("home_region".into(), json!(place.home_region));
        if depth {
            map.insert("reverse_charge".into(), json!(reverse_charge));
            map.insert("home_scheme".into(), json!(home_scheme));
        }
        if stated.is_some() {
            // The rule's own answer stays readable beside the person's.
            map.insert("reverse_charge_source".into(), json!("person"));
            map.insert("reverse_charge_by_rule".into(), json!(by_rule));
        }
        map.insert(
            "place_of_supply".into(),
            json!({
                "country": place.country,
                "region": place.region,
                "source": place.source.as_str(),
            }),
        );
        map.insert("unknown".into(), json!(missing));
    }
    Ok(Determination { outcome, record })
}

// ----------------------------------------------------------------------
// Settlement
// ----------------------------------------------------------------------

/// What a caller asked for on one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaxChoice {
    /// Let determination decide.
    Auto,
    /// An explicit tax code.
    Code(String),
    /// An explicit "no tax".
    NoTax,
}

impl TaxChoice {
    fn code(&self) -> Option<String> {
        match self {
            TaxChoice::Code(code) => Some(code.clone()),
            _ => None,
        }
    }
}

/// Where a derived draft's choice comes from (requirement 2.11). Internal
/// only: never decoded from a payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaxCarry {
    /// A choice kept from a source document or template; its label stands in
    /// as the reason when one is needed and none was given.
    Source { label: String },
    /// A source-attested choice (an expense claim's): never determined, never
    /// refused, kept as `MANUAL` with the label as its reason.
    Attested { label: String },
}

/// How one line's tax was settled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settled {
    pub source: TaxSource,
    /// The tax code the line uses; none is "no tax" (or still unresolved).
    pub code: Option<String>,
    /// The code determination chose, when it chose one
    /// (`determined_tax_code`).
    pub determined_code: Option<String>,
    /// What determination said, as [`Determined::token`] says it.
    pub determined: String,
    /// The reason kept on the line (`tax_reason`): the one given for an
    /// override or manual choice, or the carried label.
    pub reason: Option<String>,
    /// Determination's own reason: the provider's out-of-scope reason, why
    /// the line is unresolved, or `no_determining_registration`.
    pub note: Option<String>,
}

impl Settled {
    /// A source-attested line (requirement 2.11.4): `MANUAL`, never refused,
    /// the label as its reason. `determined` says why determination did not
    /// run.
    pub fn attested(code: Option<String>, label: String) -> Self {
        Settled {
            source: TaxSource::Manual,
            code,
            determined_code: None,
            determined: "attested".to_string(),
            reason: Some(label),
            note: None,
        }
    }
}

/// A reason is valid when, trimmed, it is 1 to 500 characters.
pub fn valid_reason(reason: Option<&str>) -> Option<String> {
    reason
        .map(str::trim)
        .filter(|r| !r.is_empty() && r.chars().count() <= REASON_MAX_CHARS)
        .map(str::to_string)
}

/// Apply a choice to what determination said (requirements 3.2 to 3.4 and
/// 2.11). The table, by outcome and choice:
///
/// | Determined | Choice | Result |
/// |---|---|---|
/// | `NotEngaged` | any | `NOT_DETERMINED`, the caller's code or none |
/// | any | any, carry `Attested` | `MANUAL`, the carried code or none, the label as reason |
/// | `One(c)` | `Auto`, or `Code(c)` | `DETERMINED` c |
/// | `One(c)` | `Code(d)`, d not c | `OVERRIDE` d, reason required |
/// | `One(c)` | `NoTax` | `OVERRIDE` none, reason required |
/// | `NotTaxable` | `Auto`, `NoTax` | `NOT_TAXABLE` |
/// | `NotTaxable` | `Code(d)` | `OVERRIDE` d, reason required |
/// | `Unresolved` | `Auto` | `UNRESOLVED` |
/// | `Unresolved` | `Code(d)`, allowed | `MANUAL` d |
/// | `Unresolved` | `Code(d)`, not allowed | refused |
/// | `Unresolved` | `NoTax` | `MANUAL` none |
///
/// A reason that is blank or longer than 500 characters counts as absent. A
/// carry `Source` supplies its label as the reason when an override needs one
/// and none was given. `ordinal` names the line in refusals:
/// `tax_override_reason_required:<ordinal>:<determined>` and
/// `tax_code_not_applicable:<ordinal>:<code>`, both `FORBIDDEN`.
pub fn settle(
    ordinal: usize,
    determined: &Determined,
    choice: &TaxChoice,
    reason: Option<&str>,
    carry: Option<&TaxCarry>,
    code_is_allowed: impl Fn(&str) -> bool,
) -> Result<Settled, DocumentError> {
    let token = determined.token();
    let determined_code = determined.code().map(str::to_string);
    let settled = |source: TaxSource,
                   code: Option<String>,
                   reason: Option<String>,
                   note: Option<String>| Settled {
        source,
        code,
        determined_code: determined_code.clone(),
        determined: token.clone(),
        reason,
        note,
    };

    if let (Some(TaxCarry::Attested { label }), false) =
        (carry, matches!(determined, Determined::NotEngaged))
    {
        return Ok(settled(
            TaxSource::Manual,
            choice.code(),
            Some(label.clone()),
            None,
        ));
    }

    let given = valid_reason(reason);
    let carried = match carry {
        Some(TaxCarry::Source { label }) => valid_reason(Some(label)),
        _ => None,
    };
    let given_or_carried = given.or(carried);
    let overridden = |code: Option<String>| -> Result<Settled, DocumentError> {
        match &given_or_carried {
            Some(reason) => Ok(settled(
                TaxSource::Override,
                code,
                Some(reason.clone()),
                None,
            )),
            None => Err(DocumentError::forbidden(format!(
                "tax_override_reason_required:{ordinal}:{token}"
            ))),
        }
    };

    match (determined, choice) {
        (Determined::NotEngaged, _) => Ok(settled(
            TaxSource::NotDetermined,
            choice.code(),
            None,
            Some(NO_DETERMINING_REGISTRATION.to_string()),
        )),
        (Determined::One { code, .. }, TaxChoice::Auto) => Ok(settled(
            TaxSource::Determined,
            Some(code.clone()),
            None,
            None,
        )),
        (Determined::One { code, .. }, TaxChoice::Code(chosen)) if chosen == code => Ok(settled(
            TaxSource::Determined,
            Some(code.clone()),
            None,
            None,
        )),
        (Determined::One { .. } | Determined::NotTaxable { .. }, TaxChoice::Code(chosen)) => {
            overridden(Some(chosen.clone()))
        }
        (Determined::One { .. }, TaxChoice::NoTax) => overridden(None),
        (Determined::NotTaxable { reason }, TaxChoice::Auto | TaxChoice::NoTax) => Ok(settled(
            TaxSource::NotTaxable,
            None,
            None,
            Some(reason.clone()),
        )),
        (Determined::Unresolved { reason, .. }, TaxChoice::Auto) => Ok(settled(
            TaxSource::Unresolved,
            None,
            None,
            Some(reason.clone()),
        )),
        (Determined::Unresolved { .. }, TaxChoice::Code(chosen)) => {
            if code_is_allowed(chosen) {
                Ok(settled(
                    TaxSource::Manual,
                    Some(chosen.clone()),
                    given_or_carried.clone(),
                    None,
                ))
            } else {
                Err(DocumentError::forbidden(format!(
                    "tax_code_not_applicable:{ordinal}:{chosen}"
                )))
            }
        }
        (Determined::Unresolved { .. }, TaxChoice::NoTax) => Ok(settled(
            TaxSource::Manual,
            None,
            given_or_carried.clone(),
            None,
        )),
    }
}

/// The audit note of one drafted document (requirement 3.6): its key,
/// unique to the document (`tax_determination:<header_id>`), and one entry
/// per `OVERRIDE` or `MANUAL` line with the line ordinal, the determined
/// outcome, the chosen outcome, the reason and the principal kind. `None`
/// when no line was overridden or chosen by hand, so a command that drafts
/// several documents keeps each document's record under its own key.
pub fn audit_note(
    header_id: &str,
    lines: &[(usize, &Settled)],
    principal_kind: &str,
) -> Option<(String, Value)> {
    let entries: Vec<Value> = lines
        .iter()
        .filter(|(_, s)| matches!(s.source, TaxSource::Override | TaxSource::Manual))
        .map(|(ordinal, s)| {
            json!({
                "ordinal": ordinal,
                "source": s.source.as_str(),
                "determined": s.determined,
                "chosen": s.code.clone().unwrap_or_else(|| "no_tax".to_string()),
                "reason": s.reason,
                "principal_kind": principal_kind,
            })
        })
        .collect();
    (!entries.is_empty()).then(|| {
        (
            format!("tax_determination:{header_id}"),
            Value::Array(entries),
        )
    })
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeSet, HashMap};
    use std::str::FromStr;

    use proptest::prelude::*;
    use rust_decimal::Decimal;

    use super::*;
    use crate::finance::commercial::master_data::validate::GST_STATES;
    use crate::tax::pack::{validate_pack, PackDescriptor};
    use crate::tax::registrations::CodeOwner;

    const REG_ID: &str = "11111111-1111-1111-1111-111111111111";
    const OTHER_REG_ID: &str = "22222222-2222-2222-2222-222222222222";

    /// The bundled `in-gst 2026.4.0` descriptor (input roles, slab category
    /// rules and the reverse-charge and composition data).
    fn bundled_india() -> PackDescriptor {
        crate::tax::pack::builtin_packs()
            .into_iter()
            .find(|p| p.pack_id == "in-gst")
            .expect("in-gst is bundled")
    }

    /// A GSTIN for `state` with a correct check digit.
    fn gstin_for(state: &str) -> String {
        let body = format!("{state}AAACM5586C1Z");
        let digits = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
        let value = |c: char| digits.find(c).expect("base 36") as u32;
        let sum: u32 = body
            .chars()
            .enumerate()
            .map(|(i, c)| {
                let n = value(c) * if i % 2 == 0 { 1 } else { 2 };
                n / 36 + n % 36
            })
            .sum();
        let check = digits.chars().nth(((36 - sum % 36) % 36) as usize).unwrap();
        format!("{body}{check}")
    }

    fn registration(id: &str, pack: &PackDescriptor, number: &str) -> TaxRegistration {
        TaxRegistration {
            id: id.to_string(),
            pack_id: pack.pack_id.clone(),
            pack_version: pack.version.clone(),
            jurisdiction: "IN".to_string(),
            registration_number: number.to_string(),
            code_suffix: String::new(),
            is_default: true,
            account_map: HashMap::new(),
            is_active: true,
            display_name: None,
            registration_label: None,
            pack_type: None,
            active_code_count: 0,
            enabled_at: "2026-11-19T00:00:00+00:00".to_string(),
            disabled_at: None,
            upgraded_from_version: None,
            update_available: false,
        }
    }

    fn owners(pack: &PackDescriptor, registration_id: &str) -> HashMap<String, CodeOwner> {
        pack.jurisdictions
            .iter()
            .flat_map(|j| &j.codes)
            .map(|c| {
                (
                    c.code.clone(),
                    CodeOwner {
                        pack_id: Some(pack.pack_id.clone()),
                        registration_id: Some(registration_id.to_string()),
                    },
                )
            })
            .collect()
    }

    fn resolver_with(pack: PackDescriptor, number: &str) -> Resolver {
        let owners = owners(&pack, REG_ID);
        Resolver::new(vec![(registration(REG_ID, &pack, number), pack)], owners)
    }

    fn resolver_in(state: &str) -> Resolver {
        resolver_with(bundled_india(), &gstin_for(state))
    }

    fn address(kind: AddressKind, country: &str, region: Option<&str>) -> AddressFacts {
        AddressFacts {
            kind,
            country: country.to_string(),
            region: region.map(str::to_string),
        }
    }

    fn item(kind: CatalogItemKind, category: Option<&str>) -> ItemFacts {
        ItemFacts {
            category: category.map(str::to_string),
            hsn_sac: None,
            kind,
        }
    }

    fn party(
        treatment: Option<&str>,
        gstin_state: Option<&str>,
        a: Vec<AddressFacts>,
    ) -> PartyFacts {
        PartyFacts {
            treatment: treatment.map(str::to_string),
            gstin_state: gstin_state.map(str::to_string),
            addresses: a,
        }
    }

    fn run(
        resolver: &Resolver,
        direction: TaxDirection,
        party: &PartyFacts,
        item: Option<&ItemFacts>,
        place_override: Option<&PosOverride>,
        tax_date: &str,
    ) -> Determination {
        determine(
            resolver,
            &LineFacts {
                direction,
                party,
                item,
                place_override,
                reverse_charge: None,
                home_scheme: "regular",
                tax_date,
            },
        )
        .expect("determination runs")
    }

    fn state_codes() -> Vec<&'static str> {
        GST_STATES.iter().map(|(code, _)| *code).collect()
    }

    // ------------------------------------------------------------------
    // Generators
    // ------------------------------------------------------------------

    fn arb_state() -> impl Strategy<Value = &'static str> {
        prop::sample::select(state_codes())
    }

    fn arb_direction() -> impl Strategy<Value = TaxDirection> {
        prop::sample::select(vec![TaxDirection::Output, TaxDirection::Input])
    }

    fn arb_address(kind: AddressKind) -> impl Strategy<Value = Option<AddressFacts>> {
        prop::option::of((
            prop::sample::select(vec!["IN", "IN", "IN", "DE", "US"]),
            prop::option::of(prop::sample::select(vec![
                "Maharashtra",
                "karnataka",
                "27",
                "29",
                "KA",
                "Somewhere",
                "",
                "Plot 4, Main Road",
            ])),
        ))
        .prop_map(move |a| a.map(|(country, region)| address(kind, country, region)))
    }

    fn arb_party() -> impl Strategy<Value = PartyFacts> {
        (
            prop::option::of(prop::sample::select(vec![
                "registered",
                "unregistered",
                "composition",
                "sez",
                "overseas",
            ])),
            prop::option::of(arb_state()),
            arb_address(AddressKind::Shipping),
            arb_address(AddressKind::Billing),
            arb_address(AddressKind::Registered),
        )
            .prop_map(
                |(treatment, gstin, shipping, billing, registered)| PartyFacts {
                    treatment: treatment.map(str::to_string),
                    gstin_state: gstin.map(str::to_string),
                    addresses: [shipping, billing, registered]
                        .into_iter()
                        .flatten()
                        .collect(),
                },
            )
    }

    const CATEGORIES: [&str; 10] = [
        "gst-0",
        "gst-5",
        "gst-12",
        "gst-18",
        "gst-28",
        "gst-40",
        "nil-rated",
        "exempt",
        "services",
        "generic",
    ];

    fn arb_kind() -> impl Strategy<Value = CatalogItemKind> {
        prop::sample::select(vec![CatalogItemKind::Good, CatalogItemKind::Service])
    }

    fn arb_item() -> impl Strategy<Value = Option<ItemFacts>> {
        prop::option::of((
            arb_kind(),
            prop::option::of(prop::sample::select(CATEGORIES.to_vec())),
        ))
        .prop_map(|i| i.map(|(kind, category)| item(kind, category)))
    }

    fn arb_override() -> impl Strategy<Value = Option<PosOverride>> {
        prop::option::of(prop_oneof![
            Just(PosOverride::Export),
            arb_state().prop_map(|s| PosOverride::State(s.to_string())),
        ])
    }

    /// A date from January 2024 to the end of 2027, so both sides of the
    /// 22 September 2025 slab change are covered.
    fn arb_date() -> impl Strategy<Value = String> {
        (0i64..1460).prop_map(|days| {
            (chrono::NaiveDate::from_ymd_opt(2024, 1, 1).unwrap() + chrono::Duration::days(days))
                .format("%Y-%m-%d")
                .to_string()
        })
    }

    // ------------------------------------------------------------------
    // Property 7
    // ------------------------------------------------------------------

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(160))]

        /// Property 7: Determination is a function. For any document facts,
        /// each line's outcome is independent of line order and of the other
        /// lines, and two runs over the same facts, registrations and tax
        /// date give identical outcomes and `tax_determination` records.
        /// Validates: Requirements 2.7, 1.9.
        #[test]
        fn p7_determination_is_a_function(
            party in arb_party(),
            items in prop::collection::vec(arb_item(), 1..6),
            direction in arb_direction(),
            date in arb_date(),
            home in arb_state(),
            place_override in arb_override(),
            rotate in 0usize..6,
        ) {
            let resolver = resolver_in(home);
            let line = |item: &Option<ItemFacts>| {
                run(&resolver, direction, &party, item.as_ref(), place_override.as_ref(), &date)
            };
            let first: Vec<Determination> = items.iter().map(line).collect();
            let again: Vec<Determination> = items.iter().map(line).collect();
            prop_assert_eq!(&first, &again);

            let mut order: Vec<usize> = (0..items.len()).collect();
            order.rotate_left(rotate % items.len());
            order.reverse();
            for i in order {
                prop_assert_eq!(&line(&items[i]), &first[i]);
            }
        }
    }

    // ------------------------------------------------------------------
    // Property 8
    // ------------------------------------------------------------------

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(160))]

        /// Property 8: Item category only narrows. For any facts with
        /// direction, party treatment and place of supply held fixed,
        /// learning a line's item category never adds a candidate: the
        /// candidate set after is a subset of the set before, so a
        /// `DETERMINED` line stays the same code and an `UNRESOLVED` line may
        /// become `DETERMINED`.
        /// Validates: Requirements 1.4, 2.1.
        #[test]
        fn p8_item_category_only_narrows(
            party in arb_party(),
            kind in arb_kind(),
            category in prop::sample::select(CATEGORIES.to_vec()),
            direction in arb_direction(),
            date in arb_date(),
            home in arb_state(),
            place_override in arb_override(),
        ) {
            let resolver = resolver_in(home);
            let before_item = item(kind, None);
            let after_item = item(kind, Some(category));
            let before = run(&resolver, direction, &party, Some(&before_item), place_override.as_ref(), &date).outcome;
            let after = run(&resolver, direction, &party, Some(&after_item), place_override.as_ref(), &date).outcome;

            let before_codes: BTreeSet<&str> = before.candidate_codes().into_iter().collect();
            let after_codes: BTreeSet<&str> = after.candidate_codes().into_iter().collect();
            prop_assert!(after_codes.is_subset(&before_codes), "{:?} is not within {:?}", after_codes, before_codes);
            match &before {
                Determined::One { code, .. } => prop_assert_eq!(after.code(), Some(code.as_str())),
                Determined::NotTaxable { .. } => prop_assert_eq!(&after, &before),
                _ => {}
            }
        }
    }

    // ------------------------------------------------------------------
    // Property 9
    // ------------------------------------------------------------------

    /// `(category, slab rate)` of every India slab category.
    const SLABS: [(&str, &str); 8] = [
        ("gst-0", "0"),
        ("nil-rated", "0"),
        ("exempt", "0"),
        ("gst-5", "5"),
        ("gst-12", "12"),
        ("gst-18", "18"),
        ("gst-28", "28"),
        ("gst-40", "40"),
    ];

    /// Whether the slab is in force on `date`: the 12% and 28% slabs end on
    /// 2025-09-21 and the 40% slab starts on 2025-09-22.
    fn slab_in_force(rate: &str, date: &str) -> bool {
        match rate {
            "12" | "28" => date <= "2025-09-21",
            "40" => date >= "2025-09-22",
            _ => true,
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        /// Property 9: India slab completeness. Under a determining
        /// `in-gst 2026.2.0` registration with a valid home GSTIN: for every
        /// slab category, intra- and inter-state supply and every date on
        /// which that slab is in force, determination gives exactly one code
        /// whose components are CGST + SGST at half the slab each (intra) or
        /// IGST at the slab (inter); on a date outside the slab's window it
        /// gives `UNRESOLVED` with `no_candidate`; for every category
        /// (including unknown) and every date, an `OUTPUT` export or SEZ
        /// supply gives `EXP0`.
        /// Validates: Requirements 2.2, 2.6, 2.8.
        #[test]
        fn p9_india_slab_completeness(
            home in arb_state(),
            other in arb_state(),
            date in arb_date(),
            category in prop::option::of(prop::sample::select(CATEGORIES.to_vec())),
        ) {
            let pack = bundled_india();
            let templates = &pack.jurisdictions[0].codes;
            let resolver = resolver_in(home);

            for (slab, rate) in SLABS {
                let slab_rate = Decimal::from_str(rate).unwrap();
                for (state, intra) in [(home, true), (other, other == home)] {
                    let customer = party(Some("registered"), Some(state), vec![]);
                    let service = item(CatalogItemKind::Service, Some(slab));
                    let outcome = run(&resolver, TaxDirection::Output, &customer, Some(&service), None, &date).outcome;
                    if !slab_in_force(rate, &date) {
                        prop_assert!(
                            matches!(&outcome, Determined::Unresolved { reason, .. } if reason == "no_candidate"),
                            "{slab} on {date}: {outcome:?}"
                        );
                        continue;
                    }
                    let (want_code, want_supply) = if intra {
                        (format!("GST{rate}"), "intra_state")
                    } else {
                        (format!("IGST{rate}"), "inter_state")
                    };
                    match &outcome {
                        Determined::One { code, supply, .. } => {
                            prop_assert_eq!(code, &want_code);
                            prop_assert_eq!(supply, want_supply);
                            let template = templates.iter().find(|t| &t.code == code).unwrap();
                            let rates: Vec<Decimal> = template
                                .components
                                .iter()
                                .map(|c| Decimal::from_str(&c.rate).unwrap())
                                .collect();
                            let names: Vec<&str> = template.components.iter().map(|c| c.name.as_str()).collect();
                            if intra {
                                prop_assert_eq!(names, vec!["CGST", "SGST"]);
                                prop_assert_eq!(rates, vec![slab_rate / Decimal::TWO; 2]);
                            } else {
                                prop_assert_eq!(names, vec!["IGST"]);
                                prop_assert_eq!(rates, vec![slab_rate]);
                            }
                        }
                        other => prop_assert!(false, "{slab} on {date}: {other:?}"),
                    }
                }
            }

            // An export, or a sale to an SEZ unit, is zero-rated for any
            // category, known or not, on any date.
            let exported = category.map(|c| item(CatalogItemKind::Service, Some(c)));
            let abroad = party(Some("overseas"), None, vec![address(AddressKind::Billing, "DE", None)]);
            let zone = party(Some("sez"), Some(other), vec![]);
            for customer in [&abroad, &zone] {
                let outcome = run(&resolver, TaxDirection::Output, customer, exported.as_ref(), None, &date).outcome;
                match &outcome {
                    Determined::One { code, supply, .. } => {
                        prop_assert_eq!(code, "EXP0");
                        prop_assert_eq!(supply, "export");
                    }
                    other => prop_assert!(false, "export on {date}: {other:?}"),
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // Property 10
    // ------------------------------------------------------------------

    fn region_of(address: &AddressFacts) -> Option<String> {
        address
            .region
            .as_deref()
            .and_then(state_code_for_region)
            .map(str::to_string)
    }

    fn address_of(party: &PartyFacts, kind: AddressKind) -> Option<&AddressFacts> {
        party.addresses.iter().find(|a| a.kind == kind)
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        /// Property 10: Place-of-supply and scope precedence. For any
        /// generated party (treatment, GSTIN or none, any subset of address
        /// kinds with or without recognisable regions, any country) and any
        /// line (goods, service, no item) in either direction,
        /// `place_of_supply` returns the first known source in the order of
        /// requirement 1.6, records which source it used, returns unknown
        /// rather than guessing, and an `INPUT` line from an `unregistered`,
        /// `composition`, `sez`, `overseas` or foreign party is `NOT_TAXABLE`
        /// with the matching reason.
        /// Validates: Requirements 1.6, 1.7, 2.5, 3.7.
        #[test]
        fn p10_place_of_supply_and_scope_precedence(
            party in arb_party(),
            item in arb_item(),
            direction in arb_direction(),
            home_state in prop::option::of(arb_state()),
            place_override in arb_override(),
            date in arb_date(),
        ) {
            let home = Home { region: home_state.map(str::to_string) };
            let place = place_of_supply(direction, &party, item.as_ref(), &home, place_override.as_ref());
            let overseas = party.treatment.as_deref() == Some("overseas");

            match (&place_override, direction) {
                // An override always wins and is recorded as the source.
                (Some(PosOverride::Export), _) => {
                    prop_assert_eq!(place.source, PosSource::Override);
                    prop_assert_eq!(place.country.as_deref(), Some(OUTSIDE_INDIA));
                    prop_assert_eq!(place.region.clone(), None);
                }
                (Some(PosOverride::State(state)), TaxDirection::Output) => {
                    prop_assert_eq!(place.source, PosSource::Override);
                    prop_assert_eq!(place.region.as_deref(), Some(state.as_str()));
                    prop_assert_eq!(&place.home_region, &home.region);
                }
                (Some(PosOverride::State(state)), TaxDirection::Input) => {
                    prop_assert_eq!(place.source, PosSource::Override);
                    prop_assert_eq!(place.home_region.as_deref(), Some(state.as_str()));
                }
                (None, TaxDirection::Input) => {
                    prop_assert_eq!(&place.home_region, &home.region);
                    // The supplier's location: GSTIN, REGISTERED, BILLING.
                    let by_order: Vec<(PosSource, Option<String>)> = vec![
                        (PosSource::Gstin, if overseas { None } else { party.gstin_state.clone() }),
                        (PosSource::RegisteredAddress, address_of(&party, AddressKind::Registered)
                            .filter(|a| a.country.eq_ignore_ascii_case("IN") && !overseas)
                            .and_then(region_of)),
                        (PosSource::BillingAddress, address_of(&party, AddressKind::Billing)
                            .filter(|a| a.country.eq_ignore_ascii_case("IN") && !overseas)
                            .and_then(region_of)),
                    ];
                    let foreign = |kind| address_of(&party, kind)
                        .map(|a| a.country.to_ascii_uppercase())
                        .filter(|c| c != "IN" && !c.is_empty());
                    let expected = [
                        (PosSource::Gstin, by_order[0].1.clone(), None),
                        (PosSource::RegisteredAddress, by_order[1].1.clone(), foreign(AddressKind::Registered)),
                        (PosSource::BillingAddress, by_order[2].1.clone(), foreign(AddressKind::Billing)),
                    ]
                    .into_iter()
                    .find(|(_, state, foreign)| state.is_some() || foreign.is_some());
                    match expected {
                        Some((source, state, foreign)) => {
                            prop_assert_eq!(place.source, source);
                            prop_assert_eq!(place.region.clone(), state);
                            if let Some(country) = foreign {
                                prop_assert_eq!(place.country.clone(), Some(country));
                            }
                        }
                        None => {
                            prop_assert_eq!(place.source, PosSource::Unknown);
                            prop_assert_eq!((place.country.clone(), place.region.clone()), (None, None));
                        }
                    }
                }
                (None, TaxDirection::Output) => {
                    prop_assert_eq!(&place.home_region, &home.region);
                    let goods = item.as_ref().is_some_and(|i| i.kind == CatalogItemKind::Good);
                    let indian_state = |kind| address_of(&party, kind)
                        .filter(|a| a.country.eq_ignore_ascii_case("IN") && !overseas)
                        .and_then(region_of);
                    if goods {
                        // Shipping beats billing beats registered beats the GSTIN.
                        if let Some(state) = indian_state(AddressKind::Shipping) {
                            prop_assert_eq!(place.source, PosSource::ShippingAddress);
                            prop_assert_eq!(place.region.clone(), Some(state));
                        }
                    } else if let (false, Some(gstin)) = (overseas, party.gstin_state.as_ref()) {
                        // A service follows the recipient's GSTIN before any address.
                        prop_assert_eq!(place.source, PosSource::Gstin);
                        prop_assert_eq!(place.region.as_deref(), Some(gstin.as_str()));
                    }
                    // Nothing known means unknown, never a guess; a region is
                    // only ever a state some fact names.
                    if let Some(region) = &place.region {
                        prop_assert!(state_name(region).is_some());
                        let named = party.gstin_state.as_deref() == Some(region.as_str())
                            || party.addresses.iter().any(|a| region_of(a).as_deref() == Some(region.as_str()))
                            || (place.source == PosSource::HomeState && home.region.as_deref() == Some(region.as_str()));
                        prop_assert!(named, "{region} is named by no fact");
                    }
                    if place.region.is_none() && place.country.is_none() {
                        prop_assert_eq!(place.source, PosSource::Unknown);
                    }
                }
            }

            // Scope: only purchases are ever outside the tax, with the
            // reason that matches the supplier.
            let resolver = resolver_in("27");
            let outcome = run(&resolver, direction, &party, item.as_ref(), place_override.as_ref(), &date).outcome;
            let treatment = party.treatment.as_deref();
            let foreign = place.country.as_deref().is_some_and(|c| c != "IN");
            let expected_reason = if direction == TaxDirection::Output {
                None
            } else if matches!(treatment, Some("unregistered" | "composition")) {
                Some("supplier_not_charging_gst")
            } else if foreign || matches!(treatment, Some("sez" | "overseas")) {
                Some("import_outside_document_tax")
            } else {
                None
            };
            match (expected_reason, &outcome) {
                (Some(reason), Determined::NotTaxable { reason: got }) => prop_assert_eq!(reason, got),
                (None, Determined::NotTaxable { reason }) => prop_assert!(false, "unexpected {reason}"),
                (Some(reason), other) => prop_assert!(false, "{reason} expected, got {other:?}"),
                (None, _) => {}
            }
        }
    }

    // ------------------------------------------------------------------
    // Property 11
    // ------------------------------------------------------------------

    #[derive(Debug, Clone)]
    struct Cell {
        determined: Determined,
        choice: TaxChoice,
        reason: Option<String>,
        carry: Option<TaxCarry>,
        allowed: bool,
    }

    fn arb_cell() -> impl Strategy<Value = Cell> {
        let determined = prop_oneof![
            Just(Determined::NotEngaged),
            Just(Determined::One {
                code: "GST18".to_string(),
                registration_id: REG_ID.to_string(),
                jurisdiction: "IN".to_string(),
                supply: "intra_state".to_string(),
            }),
            Just(Determined::NotTaxable {
                reason: "supplier_not_charging_gst".to_string()
            }),
            Just(Determined::Unresolved {
                reason: "no_candidate".to_string(),
                candidates: Vec::new()
            }),
        ];
        let choice = prop_oneof![
            Just(TaxChoice::Auto),
            Just(TaxChoice::Code("GST18".to_string())),
            Just(TaxChoice::Code("IGST5".to_string())),
            Just(TaxChoice::NoTax),
        ];
        let reason = prop::option::of(prop_oneof![
            Just(String::new()),
            Just("   ".to_string()),
            "[a-z]{1,40}",
            Just("r".repeat(REASON_MAX_CHARS)),
            Just("r".repeat(REASON_MAX_CHARS + 1)),
        ]);
        let carry = prop::option::of(prop_oneof![
            "[A-Za-z0-9]{1,20}( [A-Za-z0-9]{1,20}){0,2}"
                .prop_map(|label| TaxCarry::Source { label }),
            "[A-Za-z0-9]{1,20}( [A-Za-z0-9]{1,20}){0,2}"
                .prop_map(|label| TaxCarry::Attested { label }),
        ]);
        (determined, choice, reason, carry, any::<bool>()).prop_map(
            |(determined, choice, reason, carry, allowed)| Cell {
                determined,
                choice,
                reason,
                carry,
                allowed,
            },
        )
    }

    /// The table of `settle`, written out cell by cell.
    fn expected(
        ordinal: usize,
        cell: &Cell,
    ) -> Result<(TaxSource, Option<String>, Option<String>), DocumentError> {
        let chosen = cell.choice.code();
        let valid = cell
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|r| !r.is_empty() && r.chars().count() <= REASON_MAX_CHARS)
            .map(str::to_string);
        let label = match &cell.carry {
            Some(TaxCarry::Source { label }) => Some(label.clone()),
            _ => None,
        };
        let reason = valid.or(label);
        let needs_reason = |code: Option<String>| match &reason {
            Some(r) => Ok((TaxSource::Override, code, Some(r.clone()))),
            None => Err(DocumentError::forbidden(format!(
                "tax_override_reason_required:{ordinal}:{}",
                cell.determined.token()
            ))),
        };
        match (&cell.determined, &cell.choice, &cell.carry) {
            (Determined::NotEngaged, _, _) => Ok((TaxSource::NotDetermined, chosen, None)),
            (_, _, Some(TaxCarry::Attested { label })) => {
                Ok((TaxSource::Manual, chosen, Some(label.clone())))
            }
            (Determined::One { code, .. }, TaxChoice::Auto, _) => {
                Ok((TaxSource::Determined, Some(code.clone()), None))
            }
            (Determined::One { code, .. }, TaxChoice::Code(c), _) if c == code => {
                Ok((TaxSource::Determined, Some(code.clone()), None))
            }
            (Determined::One { .. } | Determined::NotTaxable { .. }, TaxChoice::Code(c), _) => {
                needs_reason(Some(c.clone()))
            }
            (Determined::One { .. }, TaxChoice::NoTax, _) => needs_reason(None),
            (Determined::NotTaxable { .. }, TaxChoice::Auto | TaxChoice::NoTax, _) => {
                Ok((TaxSource::NotTaxable, None, None))
            }
            (Determined::Unresolved { .. }, TaxChoice::Auto, _) => {
                Ok((TaxSource::Unresolved, None, None))
            }
            (Determined::Unresolved { .. }, TaxChoice::Code(c), _) => {
                if cell.allowed {
                    Ok((TaxSource::Manual, Some(c.clone()), reason))
                } else {
                    Err(DocumentError::forbidden(format!(
                        "tax_code_not_applicable:{ordinal}:{c}"
                    )))
                }
            }
            (Determined::Unresolved { .. }, TaxChoice::NoTax, _) => {
                Ok((TaxSource::Manual, None, reason))
            }
        }
    }

    fn settle_cell(ordinal: usize, cell: &Cell) -> Result<Settled, DocumentError> {
        settle(
            ordinal,
            &cell.determined,
            &cell.choice,
            cell.reason.as_deref(),
            cell.carry.as_ref(),
            |_| cell.allowed,
        )
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(160))]

        /// Property 11: Choice settlement. For every cell of the settlement
        /// table, every carry kind and any reason (absent, blank, 1 to 500
        /// characters, longer), `settle` gives the table's source, refuses an
        /// `OVERRIDE` without a valid reason and a non-allowed `MANUAL` code,
        /// and the audit notes of a command that drafts two documents list
        /// exactly the `OVERRIDE` and `MANUAL` lines of each under its own
        /// key.
        /// Validates: Requirements 3.2, 3.3, 3.4, 3.6, 2.11.
        #[test]
        fn p11_choice_settlement(
            first in prop::collection::vec(arb_cell(), 0..5),
            second in prop::collection::vec(arb_cell(), 0..5),
        ) {
            let mut documents: Vec<Vec<(usize, Settled)>> = Vec::new();
            for cells in [&first, &second] {
                let mut settled = Vec::new();
                for (index, cell) in cells.iter().enumerate() {
                    let ordinal = index + 1;
                    let got = settle_cell(ordinal, cell);
                    match (expected(ordinal, cell), got) {
                        (Ok((source, code, reason)), Ok(s)) => {
                            prop_assert_eq!(s.source, source);
                            prop_assert_eq!(s.code.clone(), code);
                            prop_assert_eq!(s.reason.clone(), reason);
                            prop_assert_eq!(s.determined_code.as_deref(), cell.determined.code());
                            prop_assert_eq!(&s.determined, &cell.determined.token());
                            settled.push((ordinal, s));
                        }
                        (Err(want), Err(have)) => {
                            prop_assert_eq!(have.code(), "FORBIDDEN");
                            prop_assert_eq!(have, want);
                        }
                        (want, have) => prop_assert!(false, "expected {want:?}, got {have:?}"),
                    }
                }
                documents.push(settled);
            }

            let mut keys = BTreeSet::new();
            for (header, settled) in [("doc-a", &documents[0]), ("doc-b", &documents[1])] {
                let lines: Vec<(usize, &Settled)> = settled.iter().map(|(o, s)| (*o, s)).collect();
                let hand: Vec<&(usize, Settled)> = settled
                    .iter()
                    .filter(|(_, s)| matches!(s.source, TaxSource::Override | TaxSource::Manual))
                    .collect();
                match audit_note(header, &lines, "person") {
                    None => prop_assert!(hand.is_empty()),
                    Some((key, Value::Array(entries))) => {
                        prop_assert_eq!(&key, &format!("tax_determination:{header}"));
                        prop_assert!(keys.insert(key));
                        prop_assert_eq!(entries.len(), hand.len());
                        for (entry, (ordinal, s)) in entries.iter().zip(&hand) {
                            prop_assert_eq!(&entry["ordinal"], &json!(ordinal));
                            prop_assert_eq!(entry["source"].as_str(), Some(s.source.as_str()));
                            prop_assert_eq!(entry["determined"].as_str(), Some(s.determined.as_str()));
                            prop_assert_eq!(
                                entry["chosen"].as_str().map(str::to_string),
                                Some(s.code.clone().unwrap_or_else(|| "no_tax".to_string()))
                            );
                            prop_assert_eq!(&entry["reason"], &json!(s.reason));
                            prop_assert_eq!(entry["principal_kind"].as_str(), Some("person"));
                        }
                    }
                    Some((key, other)) => prop_assert!(false, "{key}: {other}"),
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // Examples
    // ------------------------------------------------------------------

    #[test]
    fn the_bundled_india_pack_is_a_determining_descriptor_with_input_roles() {
        let pack = bundled_india();
        validate_pack(&pack).unwrap();
        assert!(crate::tax::pack::declares_rate_selection(&pack));
        assert_eq!(pack.version, "2026.4.0");
        let roles: Vec<&str> = pack.account_roles.iter().map(|r| r.role.as_str()).collect();
        assert!(["CGST_INPUT", "SGST_INPUT", "IGST_INPUT"]
            .iter()
            .all(|r| roles.contains(r)));
        let served = crate::tax::provider::provider("in-gst").unwrap();
        assert_eq!(served.descriptor(), &pack);
    }

    #[test]
    fn party_treatment_comes_from_the_record_or_a_valid_gstin_never_from_a_missing_one() {
        let gstin = gstin_for("27");
        let with = |stored: Option<&str>, gstin: Option<&str>| {
            PartyFacts::from_stored(stored, gstin, Vec::new())
        };
        assert_eq!(
            with(Some("SEZ"), Some(&gstin)).treatment.as_deref(),
            Some("sez")
        );
        assert_eq!(
            with(None, Some(&gstin)).treatment.as_deref(),
            Some("registered")
        );
        assert_eq!(with(None, Some(&gstin)).gstin_state.as_deref(), Some("27"));
        assert_eq!(
            with(None, Some(" 27aaacm5586c1z0 ")).treatment,
            None,
            "bad check digit"
        );
        assert_eq!(
            with(None, None).treatment,
            None,
            "no GSTIN is not 'unregistered'"
        );
        assert_eq!(with(Some(" "), None).treatment, None);
        assert_eq!(
            with(Some("UNREGISTERED"), None).treatment.as_deref(),
            Some("unregistered")
        );
    }

    #[test]
    fn home_is_the_gstin_state_of_the_registration() {
        let pack = bundled_india();
        let home = |number: &str| Home::of_registration(&registration(REG_ID, &pack, number));
        assert_eq!(home(&gstin_for("29")).region.as_deref(), Some("29"));
        assert_eq!(
            home(&gstin_for("29").to_lowercase()).region.as_deref(),
            Some("29")
        );
        assert_eq!(
            home("29AAACM5586C1ZZ").region,
            None,
            "an invalid GSTIN is not guessed"
        );
        assert_eq!(home("").region, None);
        let mut abroad = registration(REG_ID, &pack, &gstin_for("29"));
        abroad.jurisdiction = "DE".to_string();
        assert_eq!(Home::of_registration(&abroad).region, None);
    }

    #[test]
    fn override_values_are_export_or_a_state_code() {
        assert_eq!(PosOverride::parse("export"), Some(PosOverride::Export));
        assert_eq!(PosOverride::parse(" Export "), Some(PosOverride::Export));
        assert_eq!(
            PosOverride::parse("27"),
            Some(PosOverride::State("27".to_string()))
        );
        for bad in ["", "00", "40", "Maharashtra", "7", "270", "abroad"] {
            assert_eq!(PosOverride::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn places_follow_the_order_of_requirement_1_6() {
        let home = Home {
            region: Some("27".into()),
        };
        let both = party(
            Some("registered"),
            Some("29"),
            vec![
                address(AddressKind::Shipping, "IN", Some("Gujarat")),
                address(AddressKind::Billing, "IN", Some("Kerala")),
                address(AddressKind::Registered, "IN", Some("Delhi")),
            ],
        );
        let goods = item(CatalogItemKind::Good, None);
        let service = item(CatalogItemKind::Service, None);
        let at = |p: &PartyFacts, i: Option<&ItemFacts>| {
            let place = place_of_supply(TaxDirection::Output, p, i, &home, None);
            (place.region, place.source)
        };
        // Goods: shipping, then billing, then registered, then the GSTIN.
        assert_eq!(
            at(&both, Some(&goods)),
            (Some("24".into()), PosSource::ShippingAddress)
        );
        let mut no_shipping = both.clone();
        no_shipping.addresses.remove(0);
        assert_eq!(
            at(&no_shipping, Some(&goods)),
            (Some("32".into()), PosSource::BillingAddress)
        );
        no_shipping.addresses.remove(0);
        assert_eq!(
            at(&no_shipping, Some(&goods)),
            (Some("07".into()), PosSource::RegisteredAddress)
        );
        no_shipping.addresses.clear();
        assert_eq!(
            at(&no_shipping, Some(&goods)),
            (Some("29".into()), PosSource::Gstin)
        );
        // Services and no item: the GSTIN first, then billing, then registered.
        assert_eq!(
            at(&both, Some(&service)),
            (Some("29".into()), PosSource::Gstin)
        );
        assert_eq!(at(&both, None), (Some("29".into()), PosSource::Gstin));
        let mut no_gstin = both.clone();
        no_gstin.gstin_state = None;
        assert_eq!(
            at(&no_gstin, None),
            (Some("32".into()), PosSource::BillingAddress)
        );
        no_gstin.addresses.remove(1);
        assert_eq!(
            at(&no_gstin, None),
            (Some("07".into()), PosSource::RegisteredAddress)
        );
    }

    #[test]
    fn an_unregistered_recipient_of_services_with_nothing_known_is_taxed_where_the_supplier_is() {
        let home = Home {
            region: Some("27".into()),
        };
        let walk_in = party(Some("unregistered"), None, vec![]);
        let place = place_of_supply(TaxDirection::Output, &walk_in, None, &home, None);
        assert_eq!(place.region.as_deref(), Some("27"));
        assert_eq!(place.source, PosSource::HomeState);
        // Goods are not given that fallback, and nobody else is.
        let goods = item(CatalogItemKind::Good, None);
        let place = place_of_supply(TaxDirection::Output, &walk_in, Some(&goods), &home, None);
        assert_eq!((place.region, place.source), (None, PosSource::Unknown));
        let unknown = party(None, None, vec![]);
        let place = place_of_supply(TaxDirection::Output, &unknown, None, &home, None);
        assert_eq!((place.region, place.source), (None, PosSource::Unknown));
    }

    #[test]
    fn free_text_regions_stay_unknown_and_foreign_addresses_name_their_country() {
        let home = Home {
            region: Some("27".into()),
        };
        let vague = party(
            Some("registered"),
            None,
            vec![address(
                AddressKind::Billing,
                "IN",
                Some("Plot 4, Main Road"),
            )],
        );
        let place = place_of_supply(TaxDirection::Output, &vague, None, &home, None);
        assert_eq!((place.country, place.region), (None, None));
        assert_eq!(place.source, PosSource::Unknown);

        let abroad = party(
            Some("registered"),
            Some("29"),
            vec![address(AddressKind::Shipping, "de", Some("Bavaria"))],
        );
        let goods = item(CatalogItemKind::Good, None);
        let place = place_of_supply(TaxDirection::Output, &abroad, Some(&goods), &home, None);
        assert_eq!(place.country.as_deref(), Some("DE"));
        assert_eq!(place.region, None);
        assert_eq!(place.source, PosSource::ShippingAddress);

        // A party stated to be overseas has no Indian location.
        let overseas = party(
            Some("overseas"),
            Some("29"),
            vec![address(AddressKind::Billing, "IN", Some("Kerala"))],
        );
        let place = place_of_supply(TaxDirection::Output, &overseas, None, &home, None);
        assert_eq!((place.country, place.region), (None, None));
    }

    #[test]
    fn a_purchase_compares_the_home_state_with_the_suppliers_location() {
        let home = Home {
            region: Some("27".into()),
        };
        let supplier = party(
            Some("registered"),
            None,
            vec![
                address(AddressKind::Billing, "IN", Some("Karnataka")),
                address(AddressKind::Registered, "IN", Some("Kerala")),
                address(AddressKind::Shipping, "IN", Some("Delhi")),
            ],
        );
        let place = place_of_supply(TaxDirection::Input, &supplier, None, &home, None);
        // Registered comes before billing, and a shipping address is never used.
        assert_eq!(place.region.as_deref(), Some("32"));
        assert_eq!(place.source, PosSource::RegisteredAddress);
        assert_eq!(place.home_region.as_deref(), Some("27"));
    }

    #[test]
    fn an_override_replaces_the_derived_side_and_is_recorded() {
        let home = Home {
            region: Some("27".into()),
        };
        let customer = party(Some("registered"), Some("29"), vec![]);
        let sale = place_of_supply(
            TaxDirection::Output,
            &customer,
            None,
            &home,
            Some(&PosOverride::State("07".into())),
        );
        assert_eq!(sale.region.as_deref(), Some("07"));
        assert_eq!(sale.home_region.as_deref(), Some("27"));
        assert_eq!(sale.source, PosSource::Override);

        // On a purchase the override is the place of supply: it replaces
        // the home state, and the supplier's location stays what it was.
        let supplier = party(Some("registered"), Some("29"), vec![]);
        let purchase = place_of_supply(
            TaxDirection::Input,
            &supplier,
            None,
            &home,
            Some(&PosOverride::State("29".into())),
        );
        assert_eq!(purchase.region.as_deref(), Some("29"));
        assert_eq!(purchase.home_region.as_deref(), Some("29"));

        let export = place_of_supply(
            TaxDirection::Output,
            &customer,
            None,
            &home,
            Some(&PosOverride::Export),
        );
        assert_eq!(export.country.as_deref(), Some(OUTSIDE_INDIA));
    }

    fn row(registration: &str, code: &str, available: bool) -> ResolveRow {
        ResolveRow {
            registration_id: registration.to_string(),
            pack_id: "in-gst".to_string(),
            code: crate::tax::provider::ResolvedCode {
                code: code.to_string(),
                name: format!("{code} name"),
                jurisdiction: "IN".to_string(),
                supply: "intra_state".to_string(),
                reason: "intra state supply in IN".to_string(),
                available,
            },
        }
    }

    #[test]
    fn narrowing_names_why_a_line_has_no_single_answer() {
        let two = || vec![row(REG_ID, "GST5", true), row(REG_ID, "GST18", true)];
        // No determining registration: not engaged. Several: ambiguous.
        assert_eq!(narrow(two(), None, 0, &[]), Determined::NotEngaged);
        assert_eq!(
            narrow(two(), None, 2, &[]),
            Determined::Unresolved {
                reason: "ambiguous_registration".into(),
                candidates: Vec::new()
            }
        );
        // One available candidate is the answer; unavailable rows are ignored.
        let one = narrow(
            vec![row(REG_ID, "GST5", false), row(REG_ID, "GST18", true)],
            None,
            1,
            &[],
        );
        assert_eq!(one.code(), Some("GST18"));
        // None available.
        match narrow(
            vec![row(REG_ID, "GST5", false)],
            None,
            1,
            &["item_category"],
        ) {
            Determined::Unresolved { reason, candidates } => {
                assert_eq!(reason, "no_candidate");
                assert!(candidates.is_empty());
            }
            other => panic!("{other:?}"),
        }
        // Several: the first missing fact, else the codes.
        match narrow(two(), None, 1, &["item_category", "home_state"]) {
            Determined::Unresolved { reason, candidates } => {
                assert_eq!(reason, "missing_fact:item_category");
                assert_eq!(candidates.len(), 2);
            }
            other => panic!("{other:?}"),
        }
        match narrow(two(), None, 1, &[]) {
            Determined::Unresolved { reason, .. } => assert_eq!(reason, "ambiguous:GST5,GST18"),
            other => panic!("{other:?}"),
        }
        // The provider's out-of-scope reason comes before any candidate.
        assert_eq!(
            narrow(
                vec![row(REG_ID, "GST18", true)],
                Some("supplier_not_charging_gst"),
                1,
                &[]
            ),
            Determined::NotTaxable {
                reason: "supplier_not_charging_gst".into()
            }
        );
    }

    #[test]
    fn determination_chooses_the_code_from_the_item_and_the_place() {
        let resolver = resolver_in("27");
        let karnataka = party(Some("registered"), Some("29"), vec![]);
        let maharashtra = party(Some("registered"), Some("27"), vec![]);
        let consulting = item(CatalogItemKind::Service, Some("gst-18"));
        let intra = run(
            &resolver,
            TaxDirection::Output,
            &maharashtra,
            Some(&consulting),
            None,
            "2026-11-19",
        );
        assert_eq!(intra.outcome.code(), Some("GST18"));
        let inter = run(
            &resolver,
            TaxDirection::Output,
            &karnataka,
            Some(&consulting),
            None,
            "2026-11-19",
        );
        assert_eq!(inter.outcome.code(), Some("IGST18"));
        // The record keeps the facts, the registration and the date.
        assert_eq!(inter.record["registration_id"], json!(REG_ID));
        assert_eq!(inter.record["pack_version"], json!("2026.4.0"));
        assert_eq!(inter.record["tax_date"], json!("2026-11-19"));
        assert_eq!(inter.record["item_category"], json!("gst-18"));
        assert_eq!(inter.record["place_of_supply"]["source"], json!("gstin"));
        assert_eq!(inter.record["home_region"], json!("27"));
        assert_eq!(inter.record["unknown"], json!([]));

        // No category: unresolved, and the missing fact is named.
        let plain = item(CatalogItemKind::Service, None);
        let unknown = run(
            &resolver,
            TaxDirection::Output,
            &maharashtra,
            Some(&plain),
            None,
            "2026-11-19",
        );
        match &unknown.outcome {
            Determined::Unresolved { reason, candidates } => {
                assert_eq!(reason, "missing_fact:item_category");
                assert!(candidates.iter().any(|c| c.code == "GST18"));
                assert!(candidates.iter().all(|c| c.supply == "intra_state"));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(unknown.record["unknown"], json!(["item_category"]));
    }

    fn coded(category: &str, code: &str) -> ItemFacts {
        ItemFacts {
            category: Some(category.to_string()),
            hsn_sac: Some(code.to_string()),
            kind: CatalogItemKind::Service,
        }
    }

    /// Requirement 4.7 of `india-tax-depth`: under the depth version a
    /// purchase of a notified service is on reverse charge, chosen from the
    /// pack's rules and the item's code, and a purchase from an unregistered
    /// supplier is inside the tax exactly then.
    #[test]
    fn a_purchase_of_a_notified_service_is_determined_to_the_reverse_charge_code() {
        let resolver = resolver_in("27");
        let transport = coded("gst-18", "996511");
        let consulting = coded("gst-18", "998314");
        let uncoded = item(CatalogItemKind::Service, Some("gst-18"));
        let maharashtra = party(Some("registered"), Some("27"), vec![]);
        let karnataka = party(Some("registered"), Some("29"), vec![]);
        let unregistered = party(
            Some("unregistered"),
            None,
            vec![address(AddressKind::Registered, "IN", Some("KA"))],
        );
        let buy = |p: &PartyFacts, i: &ItemFacts| {
            run(
                &resolver,
                TaxDirection::Input,
                p,
                Some(i),
                None,
                "2026-11-19",
            )
        };
        assert_eq!(buy(&maharashtra, &transport).outcome.code(), Some("RCM18"));
        assert_eq!(
            buy(&karnataka, &transport).outcome.code(),
            Some("RCM-IGST18")
        );
        // Any other service, and an item with no code, is the supplier's.
        assert_eq!(buy(&maharashtra, &consulting).outcome.code(), Some("GST18"));
        assert_eq!(buy(&karnataka, &consulting).outcome.code(), Some("IGST18"));
        assert_eq!(buy(&maharashtra, &uncoded).outcome.code(), Some("GST18"));
        // A notified service from an unregistered supplier is assessed by the
        // recipient; anything else from one is outside the document tax.
        let assessed = buy(&unregistered, &transport);
        assert_eq!(assessed.outcome.code(), Some("RCM-IGST18"));
        assert_eq!(assessed.record["reverse_charge"], json!(true));
        let outside = buy(&unregistered, &consulting);
        assert_eq!(
            outside.outcome,
            Determined::NotTaxable {
                reason: "supplier_not_charging_gst".into()
            }
        );
        assert_eq!(outside.record["reverse_charge"], json!(false));
        // The slab decides: a 40% line has no reverse-charge code, and no rule
        // names it.
        assert_eq!(
            buy(&maharashtra, &coded("gst-40", "996511")).outcome.code(),
            Some("GST40")
        );
        // A line whose category is unknown cannot be settled either way.
        let unknown = ItemFacts {
            category: None,
            hsn_sac: Some("996511".into()),
            kind: CatalogItemKind::Service,
        };
        let open = buy(&maharashtra, &unknown);
        assert!(matches!(open.outcome, Determined::Unresolved { .. }));
        assert_eq!(open.record["reverse_charge"], json!(null));
    }

    #[test]
    fn a_sale_is_the_regular_schemes_unless_the_supply_is_on_reverse_charge() {
        let resolver = resolver_in("27");
        let maharashtra = party(Some("registered"), Some("27"), vec![]);
        let sell = |i: &ItemFacts| {
            run(
                &resolver,
                TaxDirection::Output,
                &maharashtra,
                Some(i),
                None,
                "2026-11-19",
            )
        };
        let sold = sell(&coded("gst-18", "998314"));
        assert_eq!(sold.outcome.code(), Some("GST18"));
        assert_eq!(sold.record["home_scheme"], json!("regular"));
        assert_eq!(sold.record["reverse_charge"], json!(false));
        // Legal services to a registered business are the recipient's tax:
        // the invoice charges none.
        let legal = sell(&coded("gst-18", "998212"));
        assert_eq!(legal.outcome.code(), Some("RCM-OUT"));
        assert_eq!(legal.record["reverse_charge"], json!(true));
        // To a customer with no GSTIN the supplier charges.
        let consumer = party(Some("unregistered"), None, vec![]);
        let to_consumer = run(
            &resolver,
            TaxDirection::Output,
            &consumer,
            Some(&coded("gst-18", "998212")),
            None,
            "2026-11-19",
        );
        assert_eq!(to_consumer.outcome.code(), Some("GST18"));
    }

    /// A version that lists no reverse-charge rules is asked nothing new: the
    /// determination, and its record, are as they were.
    #[test]
    fn the_previous_india_version_resolves_and_records_as_it_always_did() {
        let previous = crate::tax::pack::parse_pack(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/in-gst-2026.2.0.json"
        )))
        .unwrap();
        assert_eq!(previous.version, "2026.2.0");
        let resolver = resolver_with(previous, &gstin_for("27"));
        let transport = coded("gst-18", "996511");
        let unregistered = party(
            Some("unregistered"),
            None,
            vec![address(AddressKind::Registered, "IN", Some("KA"))],
        );
        let bought = run(
            &resolver,
            TaxDirection::Input,
            &unregistered,
            Some(&transport),
            None,
            "2026-11-19",
        );
        assert_eq!(
            bought.outcome,
            Determined::NotTaxable {
                reason: "supplier_not_charging_gst".into()
            }
        );
        let maharashtra = party(Some("registered"), Some("27"), vec![]);
        let sold = run(
            &resolver,
            TaxDirection::Output,
            &maharashtra,
            Some(&transport),
            None,
            "2026-11-19",
        );
        assert_eq!(sold.outcome.code(), Some("GST18"));
        for record in [&bought.record, &sold.record] {
            assert!(record.get("reverse_charge").is_none());
            assert!(record.get("home_scheme").is_none());
        }
    }

    #[test]
    fn a_registration_that_does_not_choose_rates_is_not_engaged() {
        // `in-gst 2026.1.0`, which every workspace registered before the
        // bundle holds until a person upgrades it.
        let previous = crate::tax::pack::parse_pack(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/in-gst-2026.1.0.json"
        )))
        .unwrap();
        assert_eq!(previous.version, "2026.1.0");
        let resolver = resolver_with(previous, &gstin_for("27"));
        assert!(resolver.determining().is_empty());
        let customer = party(Some("registered"), Some("29"), vec![]);
        let consulting = item(CatalogItemKind::Service, Some("gst-18"));
        let d = run(
            &resolver,
            TaxDirection::Output,
            &customer,
            Some(&consulting),
            None,
            "2026-11-19",
        );
        assert_eq!(d.outcome, Determined::NotEngaged);
        assert_eq!(d.record, json!({ "reason": "no_determining_registration" }));
        let none = Resolver::new(Vec::new(), HashMap::new());
        let d = run(
            &none,
            TaxDirection::Output,
            &customer,
            None,
            None,
            "2026-11-19",
        );
        assert_eq!(d.outcome, Determined::NotEngaged);
    }

    #[test]
    fn two_determining_registrations_leave_every_line_unresolved() {
        let pack = bundled_india();
        let mut owners = owners(&pack, REG_ID);
        owners.extend(self::owners(&pack, OTHER_REG_ID));
        let resolver = Resolver::new(
            vec![
                (registration(REG_ID, &pack, &gstin_for("27")), pack.clone()),
                (registration(OTHER_REG_ID, &pack, &gstin_for("29")), pack),
            ],
            owners,
        );
        let customer = party(Some("registered"), Some("29"), vec![]);
        let consulting = item(CatalogItemKind::Service, Some("gst-18"));
        let d = run(
            &resolver,
            TaxDirection::Output,
            &customer,
            Some(&consulting),
            None,
            "2026-11-19",
        );
        assert!(matches!(
            &d.outcome,
            Determined::Unresolved { reason, candidates } if reason == "ambiguous_registration" && candidates.is_empty()
        ));
    }

    #[test]
    fn codes_that_are_not_materialized_are_not_candidates() {
        let pack = bundled_india();
        let resolver = Resolver::new(
            vec![(registration(REG_ID, &pack, &gstin_for("27")), pack)],
            HashMap::new(),
        );
        let customer = party(Some("registered"), Some("27"), vec![]);
        let consulting = item(CatalogItemKind::Service, Some("gst-18"));
        let d = run(
            &resolver,
            TaxDirection::Output,
            &customer,
            Some(&consulting),
            None,
            "2026-11-19",
        );
        assert!(matches!(
            &d.outcome,
            Determined::Unresolved { reason, .. } if reason == "no_candidate"
        ));
    }

    #[test]
    fn purchases_from_suppliers_that_do_not_charge_are_not_taxable() {
        let resolver = resolver_in("27");
        let consulting = item(CatalogItemKind::Service, Some("gst-18"));
        let reason_for = |p: &PartyFacts| match run(
            &resolver,
            TaxDirection::Input,
            p,
            Some(&consulting),
            None,
            "2026-11-19",
        )
        .outcome
        {
            Determined::NotTaxable { reason } => Some(reason),
            _ => None,
        };
        assert_eq!(
            reason_for(&party(Some("unregistered"), None, vec![])).as_deref(),
            Some("supplier_not_charging_gst")
        );
        assert_eq!(
            reason_for(&party(Some("composition"), Some("27"), vec![])).as_deref(),
            Some("supplier_not_charging_gst")
        );
        for imported in [
            party(Some("sez"), Some("29"), vec![]),
            party(Some("overseas"), None, vec![]),
            party(
                Some("registered"),
                None,
                vec![address(AddressKind::Registered, "US", None)],
            ),
        ] {
            assert_eq!(
                reason_for(&imported).as_deref(),
                Some("import_outside_document_tax")
            );
        }
        // A registered supplier in India charges: Karnataka to a Maharashtra
        // buyer is IGST, and the same supplier in Maharashtra is CGST + SGST.
        let karnataka = party(Some("registered"), Some("29"), vec![]);
        let d = run(
            &resolver,
            TaxDirection::Input,
            &karnataka,
            Some(&consulting),
            None,
            "2026-11-19",
        );
        assert_eq!(d.outcome.code(), Some("IGST18"));
        let local = party(Some("registered"), Some("27"), vec![]);
        let d = run(
            &resolver,
            TaxDirection::Input,
            &local,
            Some(&consulting),
            None,
            "2026-11-19",
        );
        assert_eq!(d.outcome.code(), Some("GST18"));
        // A sale to an SEZ unit is an export, whatever state it is in.
        let zone = party(Some("sez"), Some("27"), vec![]);
        let d = run(
            &resolver,
            TaxDirection::Output,
            &zone,
            Some(&consulting),
            None,
            "2026-11-19",
        );
        assert_eq!(d.outcome.code(), Some("EXP0"));
    }

    #[test]
    fn settlement_examples_name_the_line_and_the_determined_outcome() {
        let one = Determined::One {
            code: "GST18".into(),
            registration_id: REG_ID.into(),
            jurisdiction: "IN".into(),
            supply: "intra_state".into(),
        };
        let refused = settle(2, &one, &TaxChoice::Code("GST5".into()), None, None, |_| {
            true
        })
        .unwrap_err();
        assert_eq!(refused.code(), "FORBIDDEN");
        assert_eq!(refused.reason(), "tax_override_reason_required:2:GST18");
        let overridden = settle(
            2,
            &one,
            &TaxChoice::Code("GST5".into()),
            Some("  zero-rated by notification "),
            None,
            |_| true,
        )
        .unwrap();
        assert_eq!(overridden.source, TaxSource::Override);
        assert_eq!(overridden.determined_code.as_deref(), Some("GST18"));
        assert_eq!(
            overridden.reason.as_deref(),
            Some("zero-rated by notification")
        );

        let kept = settle(
            1,
            &one,
            &TaxChoice::NoTax,
            None,
            Some(&TaxCarry::Source {
                label: "Kept from quote Q-0012 line 2".into(),
            }),
            |_| true,
        )
        .unwrap();
        assert_eq!((kept.source, kept.code), (TaxSource::Override, None));
        assert_eq!(
            kept.reason.as_deref(),
            Some("Kept from quote Q-0012 line 2")
        );

        let unresolved = Determined::Unresolved {
            reason: "missing_fact:item_category".into(),
            candidates: Vec::new(),
        };
        let refused = settle(
            3,
            &unresolved,
            &TaxChoice::Code("GST9".into()),
            None,
            None,
            |_| false,
        )
        .unwrap_err();
        assert_eq!(refused.reason(), "tax_code_not_applicable:3:GST9");
        let waiting = settle(3, &unresolved, &TaxChoice::Auto, None, None, |_| false).unwrap();
        assert_eq!(waiting.source, TaxSource::Unresolved);
        assert_eq!(waiting.note.as_deref(), Some("missing_fact:item_category"));

        // Without a determining registration the caller's code stands.
        let none = settle(
            1,
            &Determined::NotEngaged,
            &TaxChoice::Code("X".into()),
            Some("ignored"),
            None,
            |_| false,
        )
        .unwrap();
        assert_eq!(none.source, TaxSource::NotDetermined);
        assert_eq!(none.code.as_deref(), Some("X"));
        assert_eq!(none.reason, None);
        assert_eq!(none.note.as_deref(), Some("no_determining_registration"));
    }
}
