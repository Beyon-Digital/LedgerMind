//! Tax settlement of draft lines on every path that drafts a document (roadmap
//! Phase 5c, spec `india-tax-determination`, slice 4b: requirements 1.1, 1.2,
//! 1.8, 1.9, 2.9 to 2.11, 3.1 to 3.7 and 3.9).
//!
//! The pure decisions live in [`super::determine`]; this module is the I/O
//! around them:
//!
//! * [`HeaderTax`] is the draft's own tax state kept in its header `detail`
//!   (the tax date and the place-of-supply override);
//! * [`load_document_facts`] reads the counterparty and the items a line names;
//! * [`for_draft`] settles every line of a draft: a line that mirrors an issued
//!   line is `ORIGINAL`, a source-attested line is `MANUAL`, every other line is
//!   determined against the entity's one determining registration and settled
//!   with the caller's choice;
//! * [`resettle`] re-settles the saved lines of a draft in place when its
//!   party, place of supply or tax date changed;
//! * [`preview_view`] reads back what was settled, with the candidates and
//!   whether determining again now would give another answer.
//!
//! Nothing here runs for a tenant without a determining registration beyond one
//! registry read: every such line is `NOT_DETERMINED` with the caller's code
//! exactly as it was before this phase (requirement 1.2).

use std::collections::{HashMap, HashSet};

use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::clock;
use crate::finance::commands::uow;
use crate::finance::commercial::master_data::types::{AddressKind, CatalogItemKind};
use crate::finance::context::AccountingDate;
use crate::tax::registrations::{RegistrationSelector, Resolver};
use crate::tax::scheme::{self, Scheme};
use crate::tax::types::TaxDirection;
use crate::tax::TaxError;

use super::determine::{
    audit_note, determine, settle, valid_reason, AddressFacts, Determination, Determined,
    ItemFacts, LineFacts, PartyFacts, PosOverride, Settled, TaxCarry, TaxChoice,
};
use super::error::DocumentError;
use super::rows;
use super::rowutil as ru;
use super::tax_registration::{self, Chosen};
use super::types::*;

fn tax_err(e: TaxError) -> DocumentError {
    DocumentError::dependency(format!("tax_resolution:{e}"))
}

// ----------------------------------------------------------------------
// The draft's own tax state
// ----------------------------------------------------------------------

/// A place-of-supply override as it is stored (requirement 3.7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredPlace {
    /// `export` or a two-digit GST state code.
    pub value: String,
    pub reason: String,
    /// The kind of principal that set it.
    pub set_by: String,
}

/// A person's stored answer to whether reverse charge applies
/// (`india-tax-depth` requirement 4.7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredReverseCharge {
    pub value: bool,
    pub reason: String,
    /// The kind of principal that set it: always a person.
    pub set_by: String,
}

/// The shortest reason accepted for a tax input that replaces what the pack's
/// rules say (`india-tax-depth` requirements 4.7 and 5.4).
pub const STATED_REASON_MIN_CHARS: usize = 10;

/// A reason of 10 to 500 characters once trimmed.
pub fn stated_reason(reason: Option<&str>) -> Option<String> {
    valid_reason(reason).filter(|r| r.chars().count() >= STATED_REASON_MIN_CHARS)
}

/// Refuse a tax input that only a person may state: one sent by a program, or
/// proposed by a model (the command then runs under an act grant, whoever
/// approved it). `what` names the input in the refusal.
pub(super) fn ensure_stated_by_person(
    what: &str,
    principal_kind: &str,
) -> Result<(), DocumentError> {
    if principal_kind != "USER" || uow::current_grant().is_some() {
        return Err(DocumentError::forbidden(format!(
            "tax_input_person_only:{what}"
        )));
    }
    Ok(())
}

/// The income tax a bill withholds, as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoredWithholding {
    Section {
        section: String,
        /// Decimal text with four places, `0.0000` when nothing was confirmed.
        catch_up_base: String,
        set_by: String,
    },
    None {
        reason: String,
        set_by: String,
    },
}

impl StoredWithholding {
    fn from_json(v: &Value) -> Option<Self> {
        let text = |key: &str| v.get(key).and_then(Value::as_str).map(str::to_string);
        let set_by = text("set_by").unwrap_or_default();
        match (text("section"), text("none_reason")) {
            (Some(section), _) => Some(StoredWithholding::Section {
                section,
                catch_up_base: text("catch_up_base").unwrap_or_else(|| "0.0000".into()),
                set_by,
            }),
            (None, Some(reason)) => Some(StoredWithholding::None { reason, set_by }),
            (None, None) => None,
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            StoredWithholding::Section {
                section,
                catch_up_base,
                set_by,
            } => json!({
                "section": section,
                "catch_up_base": catch_up_base,
                "set_by": set_by,
            }),
            StoredWithholding::None { reason, set_by } => json!({
                "none_reason": reason,
                "set_by": set_by,
            }),
        }
    }

    /// What a caller states, checked. Naming a section is a draft's ordinary
    /// input; taking on earlier base, and saying that no section applies, are a
    /// person's decisions (requirements 8.1, 8.3 and 8.7).
    fn stated(spec: &WithholdingSpec, principal_kind: &str) -> Result<Self, DocumentError> {
        let set_by = principal_kind.to_string();
        match spec {
            WithholdingSpec::Section {
                section,
                catch_up_base,
            } => {
                let catch_up = match catch_up_base {
                    Some(text) => {
                        ensure_stated_by_person("catch_up_base", principal_kind)?;
                        text.parse::<rust_decimal::Decimal>()
                            .ok()
                            .filter(|v| {
                                *v >= rust_decimal::Decimal::ZERO && v.normalize().scale() <= 4
                            })
                            .ok_or_else(|| DocumentError::forbidden("catch_up_base_invalid"))?
                    }
                    None => rust_decimal::Decimal::ZERO,
                };
                Ok(StoredWithholding::Section {
                    section: section.clone(),
                    catch_up_base: crate::render::format_money(&catch_up),
                    set_by,
                })
            }
            WithholdingSpec::None { reason } => {
                ensure_stated_by_person("withholding_none", principal_kind)?;
                Ok(StoredWithholding::None {
                    reason: stated_reason(reason.as_deref())
                        .ok_or_else(|| DocumentError::forbidden("withholding_reason_required"))?,
                    set_by,
                })
            }
        }
    }
}

/// The tax state of a draft header, kept in `detail.tax`:
/// `{"date": "2025-08-14", "place_of_supply": {"value": "27", "reason": "…",
/// "set_by": "USER"}, "reverse_charge": {"value": true, "reason": "…",
/// "set_by": "USER"}}`. The header guard freezes it once the document issues.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeaderTax {
    /// The date determination runs for, `YYYY-MM-DD` (requirement 1.8).
    pub date: Option<String>,
    pub place: Option<StoredPlace>,
    /// The workspace's own registration the document belongs to, when it was
    /// said.
    pub registration: Option<String>,
    /// Whether the recipient pays the tax, when a person said so.
    pub reverse_charge: Option<StoredReverseCharge>,
    pub withholding: Option<StoredWithholding>,
    /// The section an invoice collects income tax under. A person's input.
    pub collection: Option<String>,
}

impl HeaderTax {
    /// The state a header's `detail` holds.
    pub fn from_detail(detail: &Value) -> Self {
        let tax = detail.get("tax");
        let text = |v: Option<&Value>, key: &str| {
            v.and_then(|v| v.get(key))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        let place = tax.and_then(|t| t.get("place_of_supply")).and_then(|p| {
            Some(StoredPlace {
                value: text(Some(p), "value")?,
                reason: text(Some(p), "reason").unwrap_or_default(),
                set_by: text(Some(p), "set_by").unwrap_or_default(),
            })
        });
        let reverse_charge = tax.and_then(|t| t.get("reverse_charge")).and_then(|r| {
            Some(StoredReverseCharge {
                value: r.get("value")?.as_bool()?,
                reason: text(Some(r), "reason").unwrap_or_default(),
                set_by: text(Some(r), "set_by").unwrap_or_default(),
            })
        });
        HeaderTax {
            date: text(tax, "date"),
            place,
            registration: text(tax, "registration"),
            reverse_charge,
            withholding: tax
                .and_then(|t| t.get("withholding"))
                .and_then(StoredWithholding::from_json),
            collection: tax
                .and_then(|t| t.get("collection"))
                .and_then(|c| text(Some(c), "section")),
        }
    }

    /// A state that only carries the tax date (corrections draft and issue in
    /// one command, so the issue date is the tax date by construction).
    pub fn on(date: &AccountingDate) -> Self {
        HeaderTax {
            date: Some(date.to_db_string()),
            ..HeaderTax::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == HeaderTax::default()
    }

    /// The `tax` object stored in the header's detail.
    pub fn to_json(&self) -> Value {
        let mut map = Map::new();
        if let Some(date) = &self.date {
            map.insert("date".into(), json!(date));
        }
        if let Some(place) = &self.place {
            map.insert(
                "place_of_supply".into(),
                json!({
                    "value": place.value,
                    "reason": place.reason,
                    "set_by": place.set_by,
                }),
            );
        }
        if let Some(id) = &self.registration {
            map.insert("registration".into(), json!(id));
        }
        if let Some(stated) = &self.reverse_charge {
            map.insert(
                "reverse_charge".into(),
                json!({
                    "value": stated.value,
                    "reason": stated.reason,
                    "set_by": stated.set_by,
                }),
            );
        }
        if let Some(stated) = &self.withholding {
            map.insert("withholding".into(), stated.to_json());
        }
        if let Some(section) = &self.collection {
            map.insert("collection".into(), json!({ "section": section }));
        }
        Value::Object(map)
    }

    /// The whole `detail` of a new draft header: empty when nothing was said.
    pub fn detail(&self) -> Value {
        if self.is_empty() {
            json!({})
        } else {
            json!({ "tax": self.to_json() })
        }
    }

    /// The patch an update merges into the header's detail (`detail || patch`):
    /// the whole new `tax` object when it changed, nothing otherwise.
    pub fn patch_from(&self, new: &HeaderTax) -> Value {
        if self == new {
            json!({})
        } else {
            json!({ "tax": new.to_json() })
        }
    }

    /// This state with `intent` applied (requirements 3.7 and 3.9): a tax date
    /// replaces the stored one; a place-of-supply override must be `export` or
    /// a two-digit GST state code and needs a reason of 1 to 500 characters;
    /// the value `auto` removes an earlier override. A reverse-charge answer is
    /// a person's alone and needs a reason of 10 to 500 characters
    /// (`india-tax-depth` requirement 4.7).
    pub fn apply(
        &self,
        intent: &HeaderTaxIntent,
        principal_kind: &str,
    ) -> Result<HeaderTax, DocumentError> {
        let mut next = self.clone();
        if let Some(date) = &intent.tax_date {
            next.date = Some(date.to_db_string());
        }
        if let Some(place) = &intent.place_of_supply {
            if place.value.trim().eq_ignore_ascii_case("auto") {
                next.place = None;
            } else {
                let value = match PosOverride::parse(&place.value) {
                    Some(PosOverride::Export) => "export".to_string(),
                    Some(PosOverride::State(code)) => code,
                    None => return Err(DocumentError::forbidden("place_of_supply_invalid")),
                };
                let reason = valid_reason(place.reason.as_deref())
                    .ok_or_else(|| DocumentError::forbidden("place_of_supply_reason_required"))?;
                next.place = Some(StoredPlace {
                    value,
                    reason,
                    set_by: principal_kind.to_string(),
                });
            }
        }
        if let Some(id) = intent.registration.as_deref().map(str::trim) {
            next.registration = if id.eq_ignore_ascii_case("auto") {
                None
            } else {
                let id: Uuid = id
                    .parse()
                    .map_err(|_| DocumentError::forbidden("tax_registration_invalid"))?;
                Some(id.to_string())
            };
        }
        if let Some(stated) = &intent.inputs.reverse_charge {
            ensure_stated_by_person("reverse_charge", principal_kind)?;
            next.reverse_charge = stated
                .as_ref()
                .map(|s| {
                    let reason = stated_reason(s.reason.as_deref()).ok_or_else(|| {
                        DocumentError::forbidden("reverse_charge_reason_required")
                    })?;
                    Ok::<_, DocumentError>(StoredReverseCharge {
                        value: s.value,
                        reason,
                        set_by: principal_kind.to_string(),
                    })
                })
                .transpose()?;
        }
        if let Some(stated) = &intent.inputs.withholding {
            next.withholding = stated
                .as_ref()
                .map(|s| StoredWithholding::stated(s, principal_kind))
                .transpose()?;
        }
        if let Some(stated) = &intent.inputs.collection {
            ensure_stated_by_person("collection", principal_kind)?;
            next.collection = stated.clone();
        }
        Ok(next)
    }

    /// The date determination runs for and where it came from: the draft's
    /// own, else the workspace's today.
    pub async fn tax_date(
        &self,
        tx: &DatabaseTransaction,
        entity_id: &Uuid,
    ) -> Result<(String, &'static str), DocumentError> {
        Ok(match &self.date {
            Some(date) => (date.clone(), "draft"),
            None => (clock::today(tx, entity_id).await?.to_string(), "today"),
        })
    }

    pub fn place_override(&self) -> Option<PosOverride> {
        self.place
            .as_ref()
            .and_then(|p| PosOverride::parse(&p.value))
    }
}

// ----------------------------------------------------------------------
// Facts
// ----------------------------------------------------------------------

/// What determination reads about a document's counterparty and items.
#[derive(Debug, Clone, Default)]
pub struct DocFacts {
    pub party: PartyFacts,
    pub items: HashMap<Uuid, ItemFacts>,
}

/// Read the counterparty (stored treatment, GSTIN, primary address of each
/// kind) and the items (kind, tax category, HSN/SAC) a document names,
/// scoped to the entity (requirements 1.4, 1.5, 9.1). A party or item that is
/// not found simply has no facts: unknown never removes a candidate.
pub async fn load_document_facts(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    party_id: Option<Uuid>,
    item_ids: &[Uuid],
) -> Result<DocFacts, DocumentError> {
    let mut facts = DocFacts::default();
    if let Some(party_id) = party_id {
        let entity = entity_id.to_string();
        let party = party_id.to_string();
        let treatment = tx
            .query_one(ru::stmt(
                "SELECT tax_treatment FROM parties \
                 WHERE entity_id = $1::uuid AND party_id = $2::uuid",
                vec![entity.clone().into(), party.clone().into()],
            ))
            .await
            .map_err(DocumentError::storage)?
            .map(|r| ru::opt_str(&r, "tax_treatment"))
            .transpose()?
            .flatten();
        let gstin = tx
            .query_one(ru::stmt(
                "SELECT identity_value FROM party_tax_identities \
                 WHERE entity_id = $1::uuid AND party_id = $2::uuid \
                   AND jurisdiction = 'IN' AND upper(identity_type) = 'GSTIN' \
                 ORDER BY identity_type LIMIT 1",
                vec![entity.clone().into(), party.clone().into()],
            ))
            .await
            .map_err(DocumentError::storage)?
            .map(|r| ru::opt_str(&r, "identity_value"))
            .transpose()?
            .flatten();
        let mut addresses = Vec::new();
        for row in tx
            .query_all(ru::stmt(
                "SELECT address_kind, country_code, region FROM party_addresses \
                 WHERE entity_id = $1::uuid AND party_id = $2::uuid AND is_primary \
                 ORDER BY address_kind, created_at, address_id",
                vec![entity.into(), party.into()],
            ))
            .await
            .map_err(DocumentError::storage)?
        {
            let Some(kind) = AddressKind::parse(&ru::req_str(&row, "address_kind")?) else {
                continue;
            };
            addresses.push(AddressFacts {
                kind,
                country: ru::req_str(&row, "country_code")?,
                region: ru::opt_str(&row, "region")?,
            });
        }
        facts.party = PartyFacts::from_stored(treatment.as_deref(), gstin.as_deref(), addresses);
    }
    if !item_ids.is_empty() {
        let ids: Vec<String> = item_ids.iter().map(Uuid::to_string).collect();
        for row in tx
            .query_all(ru::stmt(
                "SELECT catalog_item_id::text AS catalog_item_id, item_kind, \
                        tax_category, hsn_sac \
                 FROM catalog_items \
                 WHERE entity_id = $1::uuid AND catalog_item_id::text = ANY($2::text[])",
                vec![entity_id.to_string().into(), ids.into()],
            ))
            .await
            .map_err(DocumentError::storage)?
        {
            let Some(kind) = CatalogItemKind::parse(&ru::req_str(&row, "item_kind")?) else {
                continue;
            };
            facts.items.insert(
                ru::req_uuid(&row, "catalog_item_id")?,
                ItemFacts {
                    category: ru::opt_str(&row, "tax_category")?,
                    hsn_sac: ru::opt_str(&row, "hsn_sac")?,
                    kind,
                },
            );
        }
    }
    Ok(facts)
}

// ----------------------------------------------------------------------
// Settlement
// ----------------------------------------------------------------------

/// The draft a settlement is for.
#[derive(Debug, Clone)]
pub struct TaxDoc<'a> {
    pub header_id: Uuid,
    pub kind: DocumentKind,
    pub party_id: Option<Uuid>,
    /// The issued document a correction draft corrects.
    pub original_header_id: Option<Uuid>,
    /// The number series the draft is pinned to.
    pub series_id: Option<Uuid>,
    pub tax: &'a HeaderTax,
}

/// What a caller says about one line.
#[derive(Debug, Clone)]
pub struct LineInput<'a> {
    pub ordinal: i32,
    pub catalog_item_id: Option<Uuid>,
    pub tax_code: Option<&'a str>,
    pub source_line_ref: Option<&'a str>,
    pub intent: &'a LineTaxIntent,
}

impl<'a> LineInput<'a> {
    pub fn of_spec(ordinal: i32, spec: &'a DraftLineSpec) -> Self {
        LineInput {
            ordinal,
            catalog_item_id: spec.catalog_item_id,
            tax_code: spec.tax_code.as_deref(),
            source_line_ref: spec.source_line_ref.as_deref(),
            intent: &spec.tax,
        }
    }
}

/// How one line's tax was settled, with the record kept on the line.
#[derive(Debug, Clone, PartialEq)]
pub struct LineSettlement {
    pub settled: Settled,
    /// The line's `tax_determination` (requirement 1.9).
    pub record: Value,
    /// The issued line an `ORIGINAL` line mirrors.
    pub original_line_id: Option<Uuid>,
}

impl LineSettlement {
    fn new(settled: Settled, record: Value) -> Self {
        LineSettlement {
            settled,
            record,
            original_line_id: None,
        }
    }
}

fn not_engaged_record() -> Value {
    json!({ "reason": NO_DETERMINING_REGISTRATION })
}

fn line_choice(input: &LineInput<'_>) -> Result<TaxChoice, DocumentError> {
    match (input.tax_code, input.intent.choice) {
        (Some(_), Some(_)) => Err(DocumentError::forbidden(format!(
            "tax_choice_conflict:{}",
            input.ordinal
        ))),
        (Some(code), None) => Ok(TaxChoice::Code(code.to_string())),
        (None, Some(TaxChoiceSpec::NoTax)) => Ok(TaxChoice::NoTax),
        (None, None) => Ok(TaxChoice::Auto),
    }
}

/// The resolver plus everything determination reads for one document.
pub(super) struct Engine {
    chosen: Chosen,
    engaged: bool,
    facts: DocFacts,
    direction: TaxDirection,
    tax_date: String,
    place: Option<PosOverride>,
    reverse_charge: Option<bool>,
    home_scheme: &'static str,
}

impl Engine {
    pub(super) async fn load_resolver(
        tx: &DatabaseTransaction,
        entity_id: Uuid,
    ) -> Result<Resolver, DocumentError> {
        Resolver::load_tx(tx, Some(entity_id), RegistrationSelector::default())
            .await
            .map_err(tax_err)
    }

    pub(super) fn new(chosen: Chosen, doc: &TaxDoc<'_>, tax_date: String, facts: DocFacts) -> Self {
        Engine {
            engaged: !chosen.resolver.determining().is_empty(),
            chosen,
            facts,
            direction: super::tax::direction_of(doc.kind),
            tax_date,
            place: doc.tax.place_override(),
            reverse_charge: doc.tax.reverse_charge.as_ref().map(|r| r.value),
            home_scheme: Scheme::Regular.home_scheme(),
        }
    }

    /// The engine with the scheme the determining registration is under on the
    /// tax date, which decides the sale codes (`india-tax-depth` requirement
    /// 6.2). A purchase, and a tenant that determines nothing, reads nothing.
    pub(super) async fn with_scheme(
        mut self,
        tx: &DatabaseTransaction,
    ) -> Result<Self, DocumentError> {
        if self.direction == TaxDirection::Output {
            if let [only] = self.chosen.resolver.determining().as_slice() {
                self.home_scheme = scheme::scheme_on(tx, &only.id, &self.tax_date)
                    .await?
                    .home_scheme();
            }
        }
        Ok(self)
    }

    pub(super) fn determine(&self, item: Option<Uuid>) -> Result<Determination, DocumentError> {
        determine(
            &self.chosen.resolver,
            &LineFacts {
                direction: self.direction,
                party: &self.facts.party,
                item: item.and_then(|id| self.facts.items.get(&id)),
                place_override: self.place.as_ref(),
                reverse_charge: self.reverse_charge,
                home_scheme: self.home_scheme,
                tax_date: &self.tax_date,
            },
        )
        .map_err(tax_err)
    }
}

impl Engine {
    /// Whether the determining registration's pinned version lists
    /// reverse-charge rules, so a person's answer has codes to choose.
    fn lists_reverse_charge(&self) -> bool {
        match self.chosen.resolver.determining().as_slice() {
            [only] => self
                .chosen
                .resolver
                .descriptor_for(&only.id)
                .is_some_and(|d| d.declared_rcm_rules().is_some()),
            _ => false,
        }
    }
}

/// Whether the entity has a determining registration, so a derived draft
/// knows if its source's tax choice is re-determined or kept as it was
/// (requirements 1.2, 2.11).
pub async fn is_engaged(tx: &DatabaseTransaction, entity_id: Uuid) -> Result<bool, DocumentError> {
    Ok(!Engine::load_resolver(tx, entity_id)
        .await?
        .determining()
        .is_empty())
}

/// A code a person chose must exist, be active and be in force on the tax
/// date (requirement 3.5).
pub(super) async fn ensure_code_usable(
    tx: &DatabaseTransaction,
    ordinal: i32,
    code: &str,
    tax_date: &str,
) -> Result<(), DocumentError> {
    let Some(loaded) = super::tax::load_tax_code(tx, code).await? else {
        return Err(DocumentError::forbidden(format!(
            "tax_code_unknown:{ordinal}:{code}"
        )));
    };
    if !loaded.is_active {
        return Err(DocumentError::forbidden(format!(
            "tax_code_inactive:{ordinal}:{code}"
        )));
    }
    if !in_force_on(
        loaded.effective_from.as_deref(),
        loaded.effective_to.as_deref(),
        tax_date,
    ) {
        return Err(DocumentError::forbidden(format!(
            "tax_code_not_in_force:{ordinal}:{code}:{tax_date}"
        )));
    }
    Ok(())
}

/// Whether a code's effective window (either end open) covers a date. Dates
/// are `YYYY-MM-DD`, so text order is date order.
fn in_force_on(from: Option<&str>, to: Option<&str>, date: &str) -> bool {
    !from.is_some_and(|from| date < from) && !to.is_some_and(|to| date > to)
}

fn with_carry(mut record: Value, carry: Option<&TaxCarry>) -> Value {
    if let (Value::Object(map), Some(carry)) = (&mut record, carry) {
        let (kind, label) = match carry {
            TaxCarry::Source { label } => ("source", label),
            TaxCarry::Attested { label } => ("attested", label),
        };
        map.insert("carry".into(), json!({ "kind": kind, "label": label }));
    }
    record
}

/// Settle a line that names a line of the corrected original (requirement
/// 2.9). Under a determining registration it is `ORIGINAL` when the choice is
/// automatic or the original's code, and an `OVERRIDE` against the original's
/// code otherwise (a reason is required). Without one nothing changes from
/// before this phase except that a line that keeps the original's own code is
/// `ORIGINAL`, so it reverses where the original posted.
fn settle_original(
    engaged: bool,
    input: &LineInput<'_>,
    choice: &TaxChoice,
    original: &DocumentLine,
) -> Result<Option<LineSettlement>, DocumentError> {
    let original_code = original.tax_code.clone();
    let keeps = match choice {
        TaxChoice::Code(code) => original_code.as_deref() == Some(code.as_str()),
        TaxChoice::Auto => original_code.is_none(),
        TaxChoice::NoTax => false,
    };
    if !engaged && !keeps {
        return Ok(None);
    }
    let record = json!({
        "outcome": "original",
        "original_line_id": original.line_id.to_string(),
        "code": original_code,
    });
    if !engaged {
        return Ok(Some(LineSettlement {
            settled: Settled {
                source: TaxSource::Original,
                code: original_code.clone(),
                determined_code: original_code.clone(),
                determined: original_code.clone().unwrap_or_else(|| "untaxed".into()),
                reason: None,
                note: None,
            },
            record,
            original_line_id: Some(original.line_id),
        }));
    }
    let stands_for = match &original_code {
        Some(code) => Determined::One {
            code: code.clone(),
            registration_id: String::new(),
            jurisdiction: String::new(),
            supply: String::new(),
        },
        None => Determined::NotTaxable {
            reason: "original_untaxed".to_string(),
        },
    };
    let mut settled = settle(
        input.ordinal as usize,
        &stands_for,
        choice,
        input.intent.reason.as_deref(),
        input.intent.carry.as_ref(),
        |_| true,
    )?;
    if matches!(
        settled.source,
        TaxSource::Determined | TaxSource::NotTaxable
    ) {
        settled.source = TaxSource::Original;
    }
    let original_line_id = (settled.source == TaxSource::Original).then_some(original.line_id);
    Ok(Some(LineSettlement {
        settled,
        record,
        original_line_id,
    }))
}

/// Settle every line of a draft (requirements 1.1, 1.2, 2.9, 2.11, 3.2 to 3.5),
/// one `LineSettlement` per input in order, or the first refusal. Reads only;
/// the caller writes the lines and records the audit note
/// ([`record_audit`]).
pub async fn for_draft(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    doc: &TaxDoc<'_>,
    inputs: &[LineInput<'_>],
) -> Result<Vec<LineSettlement>, DocumentError> {
    let entity_id = ctx.entity_id();
    let resolver = Engine::load_resolver(tx, entity_id).await?;
    let codes: Vec<&str> = inputs.iter().filter_map(|i| i.tax_code).collect();
    let chosen =
        tax_registration::choose_for(tx, &entity_id, resolver, doc, &codes, None, false).await?;
    settle_lines(tx, ctx, doc, inputs, chosen).await
}

/// [`for_draft`] once the document's registration is known.
async fn settle_lines(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    doc: &TaxDoc<'_>,
    inputs: &[LineInput<'_>],
    chosen: Chosen,
) -> Result<Vec<LineSettlement>, DocumentError> {
    let entity_id = ctx.entity_id();
    let engaged = !chosen.resolver.determining().is_empty();

    let originals: HashMap<Uuid, DocumentLine> = match doc.original_header_id {
        Some(original) => rows::list_lines(tx, &original)
            .await?
            .into_iter()
            .map(|l| (l.line_id, l))
            .collect(),
        None => HashMap::new(),
    };
    let needs_facts = engaged
        && inputs
            .iter()
            .any(|i| !is_attested(i) && original_of(&originals, i).is_none());
    let facts = if needs_facts {
        let items: Vec<Uuid> = inputs
            .iter()
            .filter_map(|i| i.catalog_item_id)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        load_document_facts(tx, &entity_id, doc.party_id, &items).await?
    } else {
        DocFacts::default()
    };
    let (tax_date, _) = doc.tax.tax_date(tx, &entity_id).await?;
    let engine = Engine::new(chosen, doc, tax_date, facts)
        .with_scheme(tx)
        .await?;
    if engine.reverse_charge.is_some() && !engine.lists_reverse_charge() {
        // Without the rules (and the codes that come with them) the answer
        // would change nothing, or tax a purchase the supplier never charged.
        return Err(DocumentError::forbidden(
            "reverse_charge_requires_pack_upgrade",
        ));
    }

    let mut out = Vec::with_capacity(inputs.len());
    for input in inputs {
        let choice = line_choice(input)?;
        let ordinal = input.ordinal as usize;
        if let TaxChoice::Code(code) = &choice {
            engine.chosen.refuse_other(input.ordinal, code)?;
        }

        if let (Some(TaxCarry::Attested { label }), true) = (&input.intent.carry, engine.engaged) {
            out.push(LineSettlement::new(
                Settled::attested(choice_code(&choice), label.clone()),
                with_carry(
                    json!({ "outcome": "attested" }),
                    input.intent.carry.as_ref(),
                ),
            ));
            continue;
        }

        if let Some(original) = original_of(&originals, input) {
            if let Some(settlement) = settle_original(engine.engaged, input, &choice, original)? {
                if engine.engaged {
                    if let (TaxSource::Override, Some(code)) =
                        (settlement.settled.source, &settlement.settled.code)
                    {
                        ensure_code_usable(tx, input.ordinal, code, &engine.tax_date).await?;
                    }
                }
                out.push(settlement);
                continue;
            }
        }

        if !engine.engaged {
            let settled = settle(
                ordinal,
                &Determined::NotEngaged,
                &choice,
                input.intent.reason.as_deref(),
                input.intent.carry.as_ref(),
                |_| true,
            )?;
            out.push(LineSettlement::new(settled, not_engaged_record()));
            continue;
        }

        let determination = engine.determine(input.catalog_item_id)?;
        let settled = settle(
            ordinal,
            &determination.outcome,
            &choice,
            input.intent.reason.as_deref(),
            input.intent.carry.as_ref(),
            |code| engine.chosen.resolver.active_codes().contains_key(code),
        )?;
        if let (TaxSource::Override | TaxSource::Manual, Some(code)) =
            (settled.source, &settled.code)
        {
            ensure_code_usable(tx, input.ordinal, code, &engine.tax_date).await?;
        }
        out.push(LineSettlement::new(
            settled,
            with_carry(determination.record, input.intent.carry.as_ref()),
        ));
    }
    Ok(out)
}

/// The issued line a draft line names as the one it corrects.
fn original_of<'o>(
    originals: &'o HashMap<Uuid, DocumentLine>,
    input: &LineInput<'_>,
) -> Option<&'o DocumentLine> {
    input
        .source_line_ref
        .and_then(|r| r.parse::<Uuid>().ok())
        .and_then(|id| originals.get(&id))
}

fn is_attested(input: &LineInput<'_>) -> bool {
    matches!(input.intent.carry, Some(TaxCarry::Attested { .. }))
}

fn choice_code(choice: &TaxChoice) -> Option<String> {
    match choice {
        TaxChoice::Code(code) => Some(code.clone()),
        _ => None,
    }
}

/// Record the audit note of one drafted document (requirement 3.6): every
/// `OVERRIDE` and `MANUAL` line and the place-of-supply override, under the
/// key `tax_determination:<header_id>`, unique to the document so a command
/// that drafts several documents keeps each record.
pub fn record_audit(doc: &TaxDoc<'_>, lines: &[(i32, &LineSettlement)], principal_kind: &str) {
    let settled: Vec<(usize, &Settled)> = lines
        .iter()
        .map(|(ordinal, s)| (*ordinal as usize, &s.settled))
        .collect();
    let mut entries = match audit_note(&doc.header_id.to_string(), &settled, principal_kind) {
        Some((_, Value::Array(entries))) => entries,
        _ => Vec::new(),
    };
    if let Some(place) = &doc.tax.place {
        entries.push(json!({
            "header": "place_of_supply",
            "value": place.value,
            "reason": place.reason,
            "principal_kind": place.set_by,
        }));
    }
    if let Some(stated) = &doc.tax.reverse_charge {
        entries.push(json!({
            "header": "reverse_charge",
            "value": stated.value,
            "reason": stated.reason,
            "principal_kind": stated.set_by,
        }));
    }
    if let Some(stated) = &doc.tax.withholding {
        let mut entry = stated.to_json();
        entry["header"] = json!("withholding");
        entries.push(entry);
    }
    if let Some(id) = &doc.tax.registration {
        entries.push(json!({ "header": "registration", "value": id }));
    }
    if let Some(section) = &doc.tax.collection {
        entries.push(json!({ "header": "collection", "section": section }));
    }
    if !entries.is_empty() {
        uow::record_audit_note(
            &format!("tax_determination:{}", doc.header_id),
            Value::Array(entries),
        );
    }
}

// ----------------------------------------------------------------------
// Re-settling saved lines
// ----------------------------------------------------------------------

/// The carry a saved line was settled with, read from its record.
fn stored_carry(line: &DocumentLine) -> Option<TaxCarry> {
    let carry = line.tax_determination.as_ref()?.get("carry")?;
    let label = carry.get("label")?.as_str()?.to_string();
    match carry.get("kind")?.as_str()? {
        "source" => Some(TaxCarry::Source { label }),
        "attested" => Some(TaxCarry::Attested { label }),
        _ => None,
    }
}

/// What a saved line asks of determination again (requirement 3.9): an
/// `OVERRIDE` or `MANUAL` line keeps its code (or "no tax") and reason; a
/// `DETERMINED`, `NOT_TAXABLE` or `UNRESOLVED` line is determined again; a
/// line with no tax source (legacy) and an `ORIGINAL` line are not touched.
fn stored_intent(line: &DocumentLine) -> Option<(Option<String>, LineTaxIntent)> {
    let carry = stored_carry(line);
    match line.tax_source? {
        TaxSource::Original => None,
        TaxSource::Override | TaxSource::Manual => Some((
            line.tax_code.clone(),
            LineTaxIntent {
                choice: line.tax_code.is_none().then_some(TaxChoiceSpec::NoTax),
                reason: line.tax_reason.clone(),
                carry,
                itc_override: None,
                hsn_sac: None,
                supplier_invoice: None,
            },
        )),
        TaxSource::NotDetermined => Some((
            line.tax_code.clone(),
            LineTaxIntent {
                choice: None,
                reason: line.tax_reason.clone(),
                carry,
                itc_override: None,
                hsn_sac: None,
                supplier_invoice: None,
            },
        )),
        TaxSource::Determined | TaxSource::NotTaxable | TaxSource::Unresolved => {
            Some((None, LineTaxIntent::default()))
        }
    }
}

/// Re-settle the saved lines of a draft in place with their stored choices,
/// after its party, place of supply or tax date changed (requirement 3.9).
/// Returns the lines' new settlements with their ordinals; a re-settled line
/// that now needs a reason refuses the whole update.
pub async fn resettle(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    doc: &TaxDoc<'_>,
) -> Result<Vec<(DocumentLine, LineSettlement)>, DocumentError> {
    let lines = rows::list_lines(tx, &doc.header_id).await?;
    let mut touched: Vec<(&DocumentLine, Option<String>, LineTaxIntent)> = Vec::new();
    for line in &lines {
        if let Some((code, intent)) = stored_intent(line) {
            touched.push((line, code, intent));
        }
    }
    let entity_id = ctx.entity_id();
    let resolver = Engine::load_resolver(tx, entity_id).await?;
    let settled = tax_registration::of_lines(&lines);
    let codes = tax_registration::codes_of(&lines, &settled);
    let chosen =
        tax_registration::choose_for(tx, &entity_id, resolver, doc, &codes, settled, false).await?;
    // A code picked by hand follows the document to its other registration.
    for (_, code, _) in &mut touched {
        if let Some(own) = code.as_deref().and_then(|c| chosen.own_code(c)) {
            *code = Some(own);
        }
    }
    let inputs: Vec<LineInput<'_>> = touched
        .iter()
        .map(|(line, code, intent)| LineInput {
            ordinal: line.ordinal,
            catalog_item_id: line.catalog_item_id,
            tax_code: code.as_deref(),
            source_line_ref: line.source_line_ref.as_deref(),
            intent,
        })
        .collect();
    let settlements = settle_lines(tx, ctx, doc, &inputs, chosen).await?;
    Ok(touched
        .into_iter()
        .zip(settlements)
        .map(|((line, _, _), settlement)| (line.clone(), settlement))
        .collect())
}

// ----------------------------------------------------------------------
// Reading back
// ----------------------------------------------------------------------

/// One code a person can choose, with its components for the screen to put
/// in words.
fn code_view(code: &str, info: &HashMap<String, CodeInfo>) -> Value {
    match info.get(code) {
        Some(c) => json!({
            "code": code,
            "name": c.name,
            "jurisdiction": c.jurisdiction,
            "components": c.components,
        }),
        None => json!({ "code": code }),
    }
}

struct CodeInfo {
    name: String,
    jurisdiction: String,
    components: Vec<Value>,
    effective_from: Option<String>,
    effective_to: Option<String>,
}

impl CodeInfo {
    fn in_force_on(&self, date: &str) -> bool {
        in_force_on(
            self.effective_from.as_deref(),
            self.effective_to.as_deref(),
            date,
        )
    }
}

async fn load_code_info(
    tx: &DatabaseTransaction,
    codes: &[String],
) -> Result<HashMap<String, CodeInfo>, DocumentError> {
    let mut out = HashMap::new();
    if codes.is_empty() {
        return Ok(out);
    }
    for row in tx
        .query_all(ru::stmt(
            "SELECT code, name, jurisdiction, components::text AS components, \
                    effective_from, effective_to \
             FROM tax_codes WHERE code = ANY($1::text[])",
            vec![codes.to_vec().into()],
        ))
        .await
        .map_err(DocumentError::storage)?
    {
        let components: Vec<crate::tax::types::TaxComponentSpec> = ru::opt_str(&row, "components")?
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        out.insert(
            ru::req_str(&row, "code")?,
            CodeInfo {
                name: ru::req_str(&row, "name")?,
                jurisdiction: ru::req_str(&row, "jurisdiction")?,
                components: components
                    .iter()
                    .map(|c| json!({ "name": c.name, "rate": c.rate }))
                    .collect(),
                effective_from: ru::opt_str(&row, "effective_from")?,
                effective_to: ru::opt_str(&row, "effective_to")?,
            },
        );
    }
    Ok(out)
}

/// What a draft's tax looks like now: the header's tax state and, per line
/// (keyed by line id), the source, the determined code, the reason, the place
/// of supply, the candidates and the other codes a person may choose, and
/// whether determining again now, for the draft's tax date, would give a
/// different outcome (requirements 1.9, 3.4).
pub struct TaxView {
    pub header: Value,
    pub lines: HashMap<String, Value>,
}

/// The outcome a stored record says determination reached, as a token that
/// compares with [`Determined::token`].
pub(super) fn stored_token(record: &Value) -> Option<String> {
    match record.get("outcome")?.as_str()? {
        "determined" => record.get("code")?.as_str().map(str::to_string),
        "not_taxable" => Some("not_taxable".into()),
        "unresolved" => Some("unresolved".into()),
        _ => None,
    }
}

pub async fn preview_view(
    tx: &DatabaseTransaction,
    ctx: &ResolvedExecutionContext,
    header: &DocumentHeader,
    lines: &[DocumentLine],
) -> Result<TaxView, DocumentError> {
    let entity_id = ctx.entity_id();
    let header_tax = HeaderTax::from_detail(&header.detail);
    let doc = TaxDoc {
        header_id: header.header_id,
        kind: header.kind,
        party_id: header.party_id,
        original_header_id: header.original_header_id,
        series_id: header.series_id,
        tax: &header_tax,
    };
    let resolver = Engine::load_resolver(tx, entity_id).await?;
    let settled = tax_registration::of_lines(lines);
    let codes = tax_registration::codes_of(lines, &settled);
    let chosen =
        tax_registration::choose_for(tx, &entity_id, resolver, &doc, &codes, settled, true).await?;
    let registration = chosen.to_json();
    let engaged = !chosen.resolver.determining().is_empty();
    let rechecked = |line: &DocumentLine| {
        engaged
            && line
                .tax_determination
                .as_ref()
                .and_then(stored_token)
                .is_some()
    };
    let facts = if lines.iter().any(rechecked) {
        let items: Vec<Uuid> = lines
            .iter()
            .filter(|l| rechecked(l))
            .filter_map(|l| l.catalog_item_id)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        load_document_facts(tx, &entity_id, doc.party_id, &items).await?
    } else {
        DocFacts::default()
    };
    let (tax_date, tax_date_source) = header_tax.tax_date(tx, &entity_id).await?;
    let engine = Engine::new(chosen, &doc, tax_date.clone(), facts)
        .with_scheme(tx)
        .await?;

    let mut wanted: HashSet<String> = HashSet::new();
    if engaged {
        wanted.extend(engine.chosen.resolver.active_codes().keys().cloned());
    }
    wanted.extend(lines.iter().filter_map(|l| l.tax_code.clone()));
    let wanted: Vec<String> = wanted.into_iter().collect();
    let info = load_code_info(tx, &wanted).await?;

    let mut by_line = HashMap::new();
    for line in lines {
        let record = line.tax_determination.clone().unwrap_or(Value::Null);
        let text = |key: &str| record.get(key).and_then(Value::as_str).map(str::to_string);
        let candidates: Vec<String> = match record.get("outcome").and_then(Value::as_str) {
            Some("determined") => text("code").into_iter().collect(),
            Some("unresolved") => record
                .get("candidates")
                .and_then(Value::as_array)
                .map(|c| {
                    c.iter()
                        .filter_map(|c| c.get("code").and_then(Value::as_str).map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let mut others: Vec<&String> = if engaged {
            engine
                .chosen
                .resolver
                .active_codes()
                .keys()
                .filter(|c| !candidates.contains(c))
                .filter(|c| info.get(*c).is_none_or(|i| i.in_force_on(&tax_date)))
                .collect()
        } else {
            Vec::new()
        };
        others.sort();
        let stale = if rechecked(line) {
            let now = engine.determine(line.catalog_item_id)?;
            line.tax_determination.as_ref().and_then(stored_token) != Some(now.outcome.token())
        } else {
            false
        };
        let jurisdiction = line
            .tax_code
            .as_ref()
            .and_then(|c| info.get(c))
            .map(|c| c.jurisdiction.clone())
            .or_else(|| text("jurisdiction"));
        by_line.insert(
            line.line_id.to_string(),
            json!({
                "tax_source": line.tax_source.map(|s| s.as_str()),
                "determined_tax_code": line.determined_tax_code,
                "tax_reason": line.tax_reason,
                "outcome": text("outcome"),
                "outcome_reason": text("reason"),
                "place_of_supply": record.get("place_of_supply").cloned(),
                "supply": text("supply"),
                "jurisdiction": jurisdiction,
                "unknown": record.get("unknown").cloned().unwrap_or_else(|| json!([])),
                "candidates": candidates.iter().map(|c| code_view(c, &info)).collect::<Vec<_>>(),
                "other_codes": others.iter().map(|c| code_view(c, &info)).collect::<Vec<_>>(),
                "stale": stale,
            }),
        );
    }
    let mut view = TaxView {
        header: json!({
            "engaged": engaged,
            "tax_date": tax_date,
            "tax_date_source": tax_date_source,
            "place_of_supply_override": header_tax.place.as_ref().map(|p| json!({
                "value": p.value,
                "reason": p.reason,
                "set_by": p.set_by,
            })),
            "reverse_charge_override": header_tax.reverse_charge.as_ref().map(|r| json!({
                "value": r.value,
                "reason": r.reason,
                "set_by": r.set_by,
            })),
        }),
        lines: by_line,
    };
    // Only when there was a choice: every other view keeps its shape.
    if let Some(registration) = registration {
        view.header["registration"] = registration;
    }
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pos(value: &str, reason: Option<&str>) -> PosOverrideSpec {
        PosOverrideSpec {
            value: value.into(),
            reason: reason.map(str::to_string),
        }
    }

    fn intent(date: Option<&str>, place: Option<PosOverrideSpec>) -> HeaderTaxIntent {
        HeaderTaxIntent {
            tax_date: date.map(|d| AccountingDate::parse(d).expect("date")),
            place_of_supply: place,
            ..HeaderTaxIntent::default()
        }
    }

    fn reverse(value: bool, reason: Option<&str>) -> HeaderTaxIntent {
        HeaderTaxIntent {
            inputs: TaxInputsSpec {
                reverse_charge: Some(Some(ReverseChargeSpec {
                    value,
                    reason: reason.map(str::to_string),
                })),
                ..TaxInputsSpec::default()
            },
            ..HeaderTaxIntent::default()
        }
    }

    #[test]
    fn a_reverse_charge_answer_needs_a_person_and_ten_characters() {
        let apply = |intent: &HeaderTaxIntent, who: &str| {
            HeaderTax::default()
                .apply(intent, who)
                .map_err(|e| e.reason().to_string())
        };
        let state = apply(&reverse(true, Some("  Agent of a goods carrier ")), "USER")
            .expect("a person with a reason");
        let stored = state.reverse_charge.clone().expect("stored");
        assert_eq!(
            (stored.value, stored.reason.as_str(), stored.set_by.as_str()),
            (true, "Agent of a goods carrier", "USER")
        );
        assert_eq!(HeaderTax::from_detail(&state.detail()), state);

        for short in [None, Some(""), Some("too short"), Some("  123456789  ")] {
            assert_eq!(
                apply(&reverse(false, short), "USER"),
                Err("reverse_charge_reason_required".to_string())
            );
        }
        assert!(apply(&reverse(false, Some("1234567890")), "USER").is_ok());
        assert_eq!(
            apply(
                &reverse(true, Some("A long enough reason")),
                "SERVICE_PRINCIPAL"
            ),
            Err("tax_input_person_only:reverse_charge".to_string())
        );

        // `null` removes it, and so does clearing every input.
        let cleared = state
            .apply(
                &HeaderTaxIntent {
                    inputs: TaxInputsSpec::cleared(),
                    ..HeaderTaxIntent::default()
                },
                "USER",
            )
            .expect("cleared");
        assert!(cleared.is_empty());
        assert_eq!(state.patch_from(&cleared), json!({ "tax": {} }));
        // Saying nothing keeps it.
        assert_eq!(
            state.apply(&HeaderTaxIntent::default(), "SERVICE_PRINCIPAL"),
            Ok(state.clone())
        );
    }

    #[test]
    fn a_model_may_name_a_section_and_nothing_else_about_withholding() {
        let apply = |spec: WithholdingSpec, who: &str| {
            HeaderTax::default()
                .apply(
                    &HeaderTaxIntent {
                        inputs: TaxInputsSpec {
                            withholding: Some(Some(spec)),
                            ..TaxInputsSpec::default()
                        },
                        ..HeaderTaxIntent::default()
                    },
                    who,
                )
                .map_err(|e| e.reason().to_string())
        };
        let section = |catch_up: Option<&str>| WithholdingSpec::Section {
            section: "S1".into(),
            catch_up_base: catch_up.map(str::to_string),
        };
        let none = |reason: &str| WithholdingSpec::None {
            reason: Some(reason.into()),
        };
        let state = apply(section(None), "SERVICE_PRINCIPAL").expect("a section");
        assert_eq!(HeaderTax::from_detail(&state.detail()), state);
        assert_eq!(
            apply(section(Some("100")), "SERVICE_PRINCIPAL"),
            Err("tax_input_person_only:catch_up_base".to_string())
        );
        let state = apply(section(Some("100.5")), "USER").expect("a catch-up");
        assert_eq!(
            state.withholding,
            Some(StoredWithholding::Section {
                section: "S1".into(),
                catch_up_base: "100.5000".into(),
                set_by: "USER".into(),
            })
        );
        for bad in ["-1", "ten", "1.00001"] {
            assert_eq!(
                apply(section(Some(bad)), "USER"),
                Err("catch_up_base_invalid".to_string())
            );
        }
        assert_eq!(
            apply(none("Purchase of goods"), "SERVICE_PRINCIPAL"),
            Err("tax_input_person_only:withholding_none".to_string())
        );
        assert_eq!(
            apply(none("goods"), "USER"),
            Err("withholding_reason_required".to_string())
        );
        let state = apply(none("Purchase of goods only"), "USER").expect("none");
        assert_eq!(HeaderTax::from_detail(&state.detail()), state);
    }

    #[test]
    fn an_empty_state_stores_nothing_and_a_set_one_round_trips() {
        assert_eq!(HeaderTax::default().detail(), json!({}));
        let state = HeaderTax::default()
            .apply(
                &intent(
                    Some("2025-08-14"),
                    Some(pos(" 29 ", Some(" shipped to Bengaluru "))),
                ),
                "USER",
            )
            .expect("valid");
        assert_eq!(state.date.as_deref(), Some("2025-08-14"));
        let place = state.place.clone().expect("place");
        assert_eq!(
            (
                place.value.as_str(),
                place.reason.as_str(),
                place.set_by.as_str()
            ),
            ("29", "shipped to Bengaluru", "USER")
        );
        assert_eq!(HeaderTax::from_detail(&state.detail()), state);
        assert_eq!(state.place_override(), PosOverride::parse("29"));
    }

    #[test]
    fn an_override_needs_a_state_code_or_export_and_a_reason() {
        let apply = |value: &str, reason: Option<&str>| {
            HeaderTax::default()
                .apply(&intent(None, Some(pos(value, reason))), "USER")
                .map(|s| s.place.map(|p| p.value))
                .map_err(|e| e.reason().to_string())
        };
        assert_eq!(apply("export", Some("LUT")), Ok(Some("export".into())));
        assert_eq!(apply("EXPORT", Some("LUT")), Ok(Some("export".into())));
        assert_eq!(apply("27", Some("x")), Ok(Some("27".into())));
        assert_eq!(
            apply("ZZ", Some("x")),
            Err("place_of_supply_invalid".into())
        );
        assert_eq!(apply("", Some("x")), Err("place_of_supply_invalid".into()));
        assert_eq!(
            apply("27", None),
            Err("place_of_supply_reason_required".into())
        );
        assert_eq!(
            apply("27", Some("  ")),
            Err("place_of_supply_reason_required".into())
        );
        let long = "x".repeat(501);
        assert_eq!(
            apply("27", Some(&long)),
            Err("place_of_supply_reason_required".into())
        );
    }

    #[test]
    fn auto_removes_an_override_and_the_patch_names_only_a_change() {
        let set = HeaderTax::default()
            .apply(
                &intent(Some("2026-06-15"), Some(pos("27", Some("why")))),
                "USER",
            )
            .expect("set");
        let cleared = set
            .apply(&intent(None, Some(pos("auto", None))), "USER")
            .expect("cleared");
        assert_eq!(cleared.place, None);
        assert_eq!(cleared.date.as_deref(), Some("2026-06-15"));
        assert_eq!(set.patch_from(&set), json!({}));
        assert_eq!(
            set.patch_from(&cleared),
            json!({ "tax": { "date": "2026-06-15" } })
        );
    }

    #[test]
    fn a_saved_detail_without_tax_is_an_empty_state() {
        assert_eq!(HeaderTax::from_detail(&json!({})), HeaderTax::default());
        assert_eq!(HeaderTax::from_detail(&Value::Null), HeaderTax::default());
        assert_eq!(
            HeaderTax::from_detail(&json!({"other": 1, "tax": {"date": "2026-01-01"}})).date,
            Some("2026-01-01".to_string())
        );
    }

    #[test]
    fn stored_tokens_compare_with_what_determination_says_now() {
        assert_eq!(
            stored_token(&json!({"outcome": "determined", "code": "GST18"})),
            Some("GST18".to_string())
        );
        assert_eq!(
            stored_token(&json!({"outcome": "unresolved"})),
            Some(
                Determined::Unresolved {
                    reason: String::new(),
                    candidates: vec![]
                }
                .token()
            )
        );
        assert_eq!(
            stored_token(&json!({"outcome": "not_taxable"})),
            Some("not_taxable".to_string())
        );
        assert_eq!(stored_token(&json!({"outcome": "original"})), None);
        assert_eq!(
            stored_token(&json!({"reason": "no_determining_registration"})),
            None
        );
    }

    #[test]
    fn a_code_is_in_force_between_its_dates_and_open_where_a_date_is_missing() {
        assert!(in_force_on(None, None, "2026-11-20"));
        assert!(in_force_on(Some("2025-09-22"), None, "2025-09-22"));
        assert!(!in_force_on(Some("2025-09-22"), None, "2025-09-21"));
        assert!(in_force_on(None, Some("2025-09-21"), "2025-09-21"));
        assert!(!in_force_on(None, Some("2025-09-21"), "2025-09-22"));
        assert!(in_force_on(
            Some("2025-04-01"),
            Some("2025-09-21"),
            "2025-06-30"
        ));
    }
}
