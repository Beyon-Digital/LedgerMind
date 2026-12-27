//! `party.update_details` and `catalog.update_item`: descriptive edits to master data
//! through `commercial.party.update` and `commercial.catalog.upsert`. Both are
//! `Review::Always`, show old and new for every changed value, and are bound to
//! the record's version.
//!
//! A contact's display name and note are all that can change. Addresses
//! (remit-to included), contact channels, tax identities and treatment, credit
//! limit, payment terms, currency, status, roles (PAYEE included) and bank
//! details are never the model's, and a party that can be paid (the PAYEE role
//! or a registered beneficiary) keeps its name.
//!
//! An item's name, description and standard (BASE list) price in the workspace's
//! currency can change. Its code, kind, unit, HSN/SAC, tax category, stock link
//! and status are carried over unchanged; a model cannot create an item.

use rust_decimal::Decimal;
use sea_orm::ConnectionTrait;
use serde_json::{json, Map, Value};
use uuid::Uuid;

use super::super::tool::{BoxFut, ReachError, ReachTool, Review, Source, ToolFacts, Undo};
use super::common;
use super::everyday::{base_currency, broken, look, observe_version, statement, unread, Checked};
use super::submissions::{display_str, payload_id};
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::clock;
use crate::finance::commands::error::CommandError;
use crate::finance::commands::uow::Execution;
use crate::finance::commercial::master_data::service::{self, OP_CATALOG_UPSERT, OP_PARTY_UPDATE};
use crate::finance::commercial::master_data::types::{
    CatalogItem, CatalogItemSpec, CatalogItemStatus, PartyUpdateSpec, PriceInput, UomInput,
};
use crate::finance::commercial::master_data::{catalog, digest};
use crate::finance::copilot::act_gate::ObserveFn;
use crate::finance::copilot::readable::{undo_sentence, Accounts, Change, ReadableChange, Tax};
use crate::render::format_money;

const PARTY_KEYS: &[&str] = &["party_id", "display_name", "notes"];
const ITEM_KEYS: &[&str] = &["item_id", "name", "description", "unit_price", "currency"];
/// The domain bounds names in bytes.
const MAX_NAME: usize = 255;
const MAX_NOTES: usize = 500;
const MAX_DESCRIPTION: usize = 1000;
/// The price list the app's item screen and documents read.
const PRICE_LIST: &str = "BASE";
const PARTY_VERSION_SQL: &str =
    "SELECT row_version::bigint AS v FROM parties WHERE party_id = $1::uuid FOR UPDATE";
const ITEM_VERSION_SQL: &str = "SELECT row_version::bigint AS v FROM catalog_items \
     WHERE catalog_item_id = $1::uuid FOR UPDATE";

const PARTY_UNDO: Undo =
    Undo::Manual("Nothing is posted. A person can change it back on the contact's screen.");
const ITEM_UNDO: Undo = Undo::Manual(
    "Nothing is posted and documents already written keep their prices. A person can change it back on the item's screen.",
);

/// A name within the domain's byte bound.
fn name_of(o: &Map<String, Value>, key: &str) -> Result<Option<String>, ReachError> {
    let Some(name) = common::text(o, key, MAX_NAME, false)? else {
        return Ok(None);
    };
    if name.is_empty() || name.len() > MAX_NAME {
        return Err(ReachError::Invalid(format!(
            "{key} must be 1 to {MAX_NAME} characters"
        )));
    }
    Ok(Some(name))
}

/// A non-blank replacement text (a model never empties a field).
fn replacement(
    o: &Map<String, Value>,
    key: &str,
    max: usize,
) -> Result<Option<String>, ReachError> {
    match common::text(o, key, max, false)? {
        Some(text) if text.is_empty() => Err(ReachError::Invalid(format!("{key} cannot be blank"))),
        other => Ok(other),
    }
}

/// One old-and-new row, recorded for the preview.
fn changed(field: &str, before: &str, after: &str) -> Value {
    json!({"field": field, "before": before, "after": after})
}

/// The recorded old-and-new rows as a readable change.
fn readable_edit(subject: &str, headline: String, facts: &ToolFacts, undo: Undo) -> ReadableChange {
    let mut change = ReadableChange::new(
        headline,
        Accounts::None {
            reason: "No ledger entry is written.".to_string(),
        },
        Tax::None {
            reason: "No tax is recorded.".to_string(),
        },
        undo_sentence(undo),
    )
    .with_amount(facts.amount.clone(), facts.currency.clone());
    for row in facts
        .display
        .get("changes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let text = |key: &str| {
            row[key]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        change = change.with_change(Change {
            subject: subject.to_string(),
            field: row["field"].as_str().unwrap_or_default().to_string(),
            before: text("before"),
            after: text("after"),
        });
    }
    change
}

fn field_words(facts: &ToolFacts) -> String {
    let fields: Vec<String> = facts
        .display
        .get("changes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| r["field"].as_str())
        .map(str::to_lowercase)
        .collect();
    match fields.split_last() {
        None => "details".to_string(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

// ---------------------------------------------------------------------------
// party.update_details
// ---------------------------------------------------------------------------

pub struct PartyUpdateTool;

pub static PARTY_UPDATE: PartyUpdateTool = PartyUpdateTool;

struct PartyRead {
    name: String,
    notes: String,
    row_version: i64,
}

impl ReachTool for PartyUpdateTool {
    fn name(&self) -> &'static str {
        "party.update_details"
    }
    fn op(&self) -> &'static str {
        OP_PARTY_UPDATE
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["party:write"]
    }
    fn review(&self) -> Review {
        Review::Always
    }
    fn amount_bearing(&self) -> bool {
        false
    }
    fn undo(&self) -> Undo {
        PARTY_UNDO
    }
    fn compensator(&self) -> Option<&'static str> {
        None
    }
    fn groups(&self) -> &'static [&'static str] {
        &["everyday"]
    }
    fn description(&self) -> &'static str {
        "Change a customer's or vendor's display name or note (the note is replaced whole). Nothing else: addresses, contact, tax, terms, limits and bank details are changed by a person."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "party_id": {"type": "string", "description": "Look the party up first."},
                "display_name": {"type": "string", "maxLength": MAX_NAME},
                "notes": {"type": "string", "maxLength": MAX_NOTES, "description": "Replaces the whole note."}
            },
            "required": ["party_id"],
            "additionalProperties": false
        })
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let o = common::object(raw, "the arguments")?;
        common::only_keys(o, PARTY_KEYS, "the arguments")?;
        let mut out = Map::new();
        out.insert(
            "party_id".into(),
            json!(common::uuid(o, "party_id")?.to_string()),
        );
        if let Some(name) = name_of(o, "display_name")? {
            out.insert("display_name".into(), json!(name));
        }
        if let Some(notes) = replacement(o, "notes", MAX_NOTES)? {
            out.insert("notes".into(), json!(notes));
        }
        if out.len() == 1 {
            return Err(ReachError::Invalid("say what to change".into()));
        }
        Ok(Value::Object(out))
    }

    fn facts<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<ToolFacts, ReachError>> {
        Box::pin(async move {
            let party_id = payload_id(payload, "party_id")?;
            let renaming = payload.get("display_name").is_some();
            let party = read_party(registry, ctx, party_id, renaming).await?;
            let mut changes = Vec::new();
            for (field, key, before) in [
                ("Name", "display_name", &party.name),
                ("Note", "notes", &party.notes),
            ] {
                if let Some(after) = payload.get(key).and_then(Value::as_str) {
                    if after != before {
                        changes.push(changed(field, before, after));
                    }
                }
            }
            if changes.is_empty() {
                return Err(ReachError::Invalid("nothing would change".into()));
            }
            let mut display = Map::new();
            display.insert("name".into(), json!(party.name));
            display.insert("changes".into(), Value::Array(changes));
            Ok(ToolFacts {
                source: Some(Source {
                    kind: "PARTY".to_string(),
                    id: party_id.to_string(),
                    version: Some(party.row_version),
                }),
                display,
                ..ToolFacts::default()
            })
        })
    }

    fn observe(&self, payload: &Value) -> Option<ObserveFn> {
        let id = payload.get("party_id")?.as_str()?.to_string();
        Some(observe_version(PARTY_VERSION_SQL, id))
    }

    fn exec<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        idempotency_key: &'a str,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<Execution, CommandError>> {
        Box::pin(async move {
            let party_id = payload_id(payload, "party_id")
                .map_err(|_| CommandError::forbidden("party_payload_invalid"))?;
            let renaming = payload.get("display_name").is_some();
            let party = read_party(registry, ctx, party_id, renaming)
                .await
                .map_err(unread)?;
            let spec = party_spec(payload, party_id, party.row_version);
            service::update_party(registry, ctx, idempotency_key, spec)
                .await
                .map_err(CommandError::from)
        })
    }

    fn readable(&self, _payload: &Value, facts: &ToolFacts) -> ReadableChange {
        let name = display_str(facts, "name").unwrap_or("a contact");
        readable_edit(
            name,
            format!("Change the {} of {name}", field_words(facts)),
            facts,
            self.undo(),
        )
    }
}

/// The patch. Everything a model may not choose is empty here.
fn party_spec(payload: &Value, party_id: Uuid, expected_version: i64) -> PartyUpdateSpec {
    let text = |key: &str| payload.get(key).and_then(Value::as_str).map(str::to_string);
    PartyUpdateSpec {
        party_id,
        expected_version,
        display_name: text("display_name"),
        status: None,
        notes: text("notes"),
        default_payment_terms_id: None,
        credit_limit: None,
        default_currency: None,
        tax_treatment: None,
        clear_fields: Vec::new(),
        remove_address_ids: Vec::new(),
        remove_channel_ids: Vec::new(),
        remove_tax_identities: Vec::new(),
        acknowledge_duplicates: false,
        open_roles: Vec::new(),
        close_roles: Vec::new(),
        addresses: Vec::new(),
        channels: Vec::new(),
        tax_identities: Vec::new(),
    }
}

async fn read_party(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    party_id: Uuid,
    renaming: bool,
) -> Result<PartyRead, ReachError> {
    let entity = ctx.entity_id();
    look(registry, ctx, move |tx| {
        Box::pin(async move {
            let row = tx
                .query_one(statement(
                    "SELECT p.display_name, COALESCE(p.notes, '') AS notes, \
                            p.row_version::bigint AS row_version, \
                            EXISTS (SELECT 1 FROM party_aliases a \
                                     WHERE a.alias_party_id = p.party_id) AS merged, \
                            (EXISTS (SELECT 1 FROM party_roles r WHERE r.party_id = p.party_id \
                                      AND r.role = 'PAYEE' AND r.closed_at IS NULL) \
                             OR EXISTS (SELECT 1 FROM beneficiary_details b \
                                         WHERE b.party_id = p.party_id)) AS payable \
                     FROM parties p WHERE p.party_id = $1::uuid AND p.entity_id = $2::uuid",
                    vec![party_id.to_string().into(), entity.to_string().into()],
                ))
                .await?;
            let Some(row) = row else {
                return Ok(Err("that contact does not exist".into()));
            };
            if row.try_get::<bool>("", "merged")? {
                return Ok(Err("that contact was merged into another".into()));
            }
            if renaming && row.try_get::<bool>("", "payable")? {
                return Ok(Err(
                    "that contact can be paid, so a person changes its name".into(),
                ));
            }
            Ok(Ok(PartyRead {
                name: row.try_get("", "display_name")?,
                notes: row.try_get("", "notes")?,
                row_version: row.try_get("", "row_version")?,
            }))
        })
    })
    .await
}

// ---------------------------------------------------------------------------
// catalog.update_item
// ---------------------------------------------------------------------------

pub struct CatalogUpdateItemTool;

pub static CATALOG_UPDATE_ITEM: CatalogUpdateItemTool = CatalogUpdateItemTool;

/// The price in force today on the standard list.
struct Price {
    unit_price: String,
    valid_from: String,
    valid_to: Option<String>,
}

struct ItemRead {
    item: CatalogItem,
    uom: Option<UomInput>,
    currency: String,
    price: Option<Price>,
    /// The next price already scheduled after today.
    scheduled: Option<String>,
    /// The workspace's today, the day a new price starts.
    day: String,
}

/// A stored price as money when four places hold it exactly, else as stored.
fn price_words(stored: &str) -> String {
    match Decimal::from_str_exact(stored).map(|d| d.normalize()) {
        Ok(d) if d.scale() <= 4 => format_money(&d),
        Ok(d) => d.to_string(),
        Err(_) => stored.to_string(),
    }
}

impl ReachTool for CatalogUpdateItemTool {
    fn name(&self) -> &'static str {
        "catalog.update_item"
    }
    fn op(&self) -> &'static str {
        OP_CATALOG_UPSERT
    }
    fn caps_all(&self) -> &'static [&'static str] {
        &["party:write"]
    }
    fn review(&self) -> Review {
        Review::Always
    }
    // A rename carries no money; a price change always declares its new price
    // (`facts`), so amount rules see it.
    fn amount_bearing(&self) -> bool {
        false
    }
    fn undo(&self) -> Undo {
        ITEM_UNDO
    }
    fn compensator(&self) -> Option<&'static str> {
        None
    }
    fn groups(&self) -> &'static [&'static str] {
        &["everyday"]
    }
    fn description(&self) -> &'static str {
        "Change an existing item's name, description or standard sales price (workspace currency, from today). Nothing else changes and no item is created. Look up the item's id first."
    }
    fn schema(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "item_id": {"type": "string", "description": "catalog_item_id of an existing item."},
                "name": {"type": "string", "maxLength": MAX_NAME},
                "description": {"type": "string", "maxLength": MAX_DESCRIPTION},
                "unit_price": {"type": "string", "description": "New standard price as a decimal string."},
                "currency": {"type": "string", "description": "Optional; must be the workspace currency."}
            },
            "required": ["item_id"],
            "additionalProperties": false
        })
    }

    fn normalise(&self, raw: &Value) -> Result<Value, ReachError> {
        let o = common::object(raw, "the arguments")?;
        common::only_keys(o, ITEM_KEYS, "the arguments")?;
        let mut out = Map::new();
        out.insert(
            "item_id".into(),
            json!(common::uuid(o, "item_id")?.to_string()),
        );
        if let Some(name) = name_of(o, "name")? {
            out.insert("name".into(), json!(name));
        }
        if let Some(description) = replacement(o, "description", MAX_DESCRIPTION)? {
            out.insert("description".into(), json!(description));
        }
        if let Some(price) = common::decimal(
            o,
            "unit_price",
            4,
            Decimal::ZERO,
            false,
            Some(Decimal::from(1_000_000_000_000u64)),
        )? {
            out.insert("unit_price".into(), json!(price.to_string()));
        }
        if out.len() == 1 {
            return Err(ReachError::Invalid("say what to change".into()));
        }
        if o.get("currency").is_some_and(|v| !v.is_null()) {
            out.insert("currency".into(), json!(common::currency(o, "currency")?));
        }
        Ok(Value::Object(out))
    }

    fn facts<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<ToolFacts, ReachError>> {
        Box::pin(async move {
            let item_id = payload_id(payload, "item_id")?;
            let read = read_item(registry, ctx, item_id).await?;
            let day = &read.day;
            if let Some(currency) = payload.get("currency").and_then(Value::as_str) {
                if currency != read.currency {
                    return Err(ReachError::Invalid(format!(
                        "prices here are changed in {} only",
                        read.currency
                    )));
                }
            }
            let mut changes = Vec::new();
            for (field, key, before) in [
                ("Name", "name", &read.item.label),
                ("Description", "description", &read.item.description),
            ] {
                if let Some(after) = payload.get(key).and_then(Value::as_str) {
                    if after != before {
                        changes.push(changed(field, before, after));
                    }
                }
            }
            let mut amount = None;
            if let Some(raw) = payload.get("unit_price").and_then(Value::as_str) {
                let new = Decimal::from_str_exact(raw)
                    .map_err(|_| ReachError::Invalid("unit_price is not a decimal".into()))?;
                // The price row is keyed from the item's code.
                if digest::catalog_item_identity(&ctx.entity_id(), &read.item.sku) != item_id {
                    return Err(ReachError::Invalid(
                        "a person changes this item's price on its screen".into(),
                    ));
                }
                let old = read
                    .price
                    .as_ref()
                    .and_then(|p| Decimal::from_str_exact(&p.unit_price).ok());
                if old != Some(new) {
                    amount = Some(format_money(&new));
                    let before = read
                        .price
                        .as_ref()
                        .map(|p| format!("{} {}", price_words(&p.unit_price), read.currency))
                        .unwrap_or_default();
                    changes.push(changed(
                        "Sales price",
                        &before,
                        &format!("{} {} from {day}", format_money(&new), read.currency),
                    ));
                    if let Some(end) = read.price.as_ref().and_then(|p| p.valid_to.clone()) {
                        let keeps = read.price.as_ref().is_some_and(|p| p.valid_from == *day);
                        changes.push(changed(
                            "Price end date",
                            &end,
                            if keeps { &end } else { "No end date" },
                        ));
                    }
                    if let Some(next) = &read.scheduled {
                        changes.push(changed(
                            "Already scheduled",
                            "",
                            &format!("Another price still takes over on {next}"),
                        ));
                    }
                }
            }
            if changes.is_empty() {
                return Err(ReachError::Invalid("nothing would change".into()));
            }
            let mut display = Map::new();
            display.insert("name".into(), json!(read.item.label));
            display.insert("code".into(), json!(read.item.sku));
            display.insert("changes".into(), Value::Array(changes));
            let currency = amount.as_ref().map(|_| read.currency.clone());
            Ok(ToolFacts {
                amount,
                currency,
                source: Some(Source {
                    kind: "CATALOG_ITEM".to_string(),
                    id: item_id.to_string(),
                    version: Some(read.item.row_version),
                }),
                display,
                ..ToolFacts::default()
            })
        })
    }

    fn observe(&self, payload: &Value) -> Option<ObserveFn> {
        let id = payload.get("item_id")?.as_str()?.to_string();
        Some(observe_version(ITEM_VERSION_SQL, id))
    }

    fn exec<'a>(
        &'a self,
        registry: &'a DbRegistry,
        ctx: &'a ResolvedExecutionContext,
        idempotency_key: &'a str,
        payload: &'a Value,
    ) -> BoxFut<'a, Result<Execution, CommandError>> {
        Box::pin(async move {
            let item_id = payload_id(payload, "item_id")
                .map_err(|_| CommandError::forbidden("item_payload_invalid"))?;
            let read = read_item(registry, ctx, item_id).await.map_err(unread)?;
            service::upsert_catalog_item(
                registry,
                ctx,
                idempotency_key,
                item_spec(payload, &read, &read.day),
            )
            .await
            .map_err(CommandError::from)
        })
    }

    fn readable(&self, _payload: &Value, facts: &ToolFacts) -> ReadableChange {
        let name = display_str(facts, "name").unwrap_or("an item");
        let subject = match display_str(facts, "code") {
            Some(code) => format!("{name} ({code})"),
            None => name.to_string(),
        };
        readable_edit(
            &subject,
            format!("Change the {} of {subject}", field_words(facts)),
            facts,
            self.undo(),
        )
    }
}

/// The upsert overwrites the whole item, so everything the model did not name
/// is the stored value.
fn item_spec(payload: &Value, read: &ItemRead, day: &str) -> CatalogItemSpec {
    let text = |key: &str, current: &str| {
        payload
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or(current)
            .to_string()
    };
    let price = payload
        .get("unit_price")
        .and_then(Value::as_str)
        .filter(|new| {
            read.price
                .as_ref()
                .and_then(|p| Decimal::from_str_exact(&p.unit_price).ok())
                != Decimal::from_str_exact(new).ok()
        })
        .map(|new| PriceInput {
            price_list: PRICE_LIST.to_string(),
            currency: read.currency.clone(),
            unit_price: new.to_string(),
            valid_from: day.to_string(),
            // Rewriting today's own row keeps its end date.
            valid_to: read
                .price
                .as_ref()
                .filter(|p| p.valid_from == day)
                .and_then(|p| p.valid_to.clone()),
        });
    CatalogItemSpec {
        sku: read.item.sku.clone(),
        label: text("name", &read.item.label),
        description: text("description", &read.item.description),
        item_kind: read.item.item_kind,
        uom: read.uom.clone(),
        price,
        // `None` leaves the stored value.
        hsn_sac: None,
        tax_category: None,
    }
}

async fn read_item(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    item_id: Uuid,
) -> Result<ItemRead, ReachError> {
    let entity = ctx.entity_id();
    look(registry, ctx, move |tx| {
        Box::pin(async move {
            let refused = |why: &str| -> Result<Checked<ItemRead>, _> { Ok(Err(why.to_string())) };
            let Some(item) = catalog::get_item_by_id(tx, item_id)
                .await
                .map_err(broken)?
                .filter(|i| i.entity_id == entity)
            else {
                return refused("that item does not exist");
            };
            if item.status != CatalogItemStatus::Active {
                return refused("that item is not active");
            }
            let uom = match &item.uom_code {
                Some(code) => catalog::get_uom(tx, entity, code)
                    .await
                    .map_err(broken)?
                    .map(|u| UomInput {
                        code: u.uom_code,
                        label: u.label,
                        dimension: u.dimension,
                        base_ratio: Some(u.base_ratio),
                    }),
                None => None,
            };
            if item.uom_code.is_some() && uom.is_none() {
                return refused("that item's unit is missing; a person fixes it first");
            }
            let day = clock::today(tx, &entity).await?.to_string();
            let currency = base_currency(tx, entity).await?;
            let values = || -> Vec<sea_orm::Value> {
                vec![
                    item_id.to_string().into(),
                    PRICE_LIST.into(),
                    currency.clone().into(),
                    day.clone().into(),
                ]
            };
            let price = tx
                .query_one(statement(
                    "SELECT unit_price::text AS unit_price, valid_from::text AS valid_from, \
                            valid_to::text AS valid_to FROM prices \
                     WHERE catalog_item_id = $1::uuid AND price_list = $2 AND currency = $3 \
                       AND valid_from <= $4::date AND (valid_to IS NULL OR valid_to >= $4::date) \
                     ORDER BY valid_from DESC LIMIT 1",
                    values(),
                ))
                .await?
                .map(|r| {
                    Ok::<_, sea_orm::DbErr>(Price {
                        unit_price: r.try_get("", "unit_price")?,
                        valid_from: r.try_get("", "valid_from")?,
                        valid_to: r.try_get("", "valid_to")?,
                    })
                })
                .transpose()?;
            let scheduled = tx
                .query_one(statement(
                    "SELECT MIN(valid_from)::text AS next FROM prices \
                     WHERE catalog_item_id = $1::uuid AND price_list = $2 AND currency = $3 \
                       AND valid_from > $4::date",
                    values(),
                ))
                .await?
                .and_then(|r| r.try_get::<Option<String>>("", "next").ok().flatten());
            Ok(Ok(ItemRead {
                item,
                uom,
                currency,
                price,
                scheduled,
                day,
            }))
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finance::commercial::master_data::types::{CatalogItemKind, UomDimension};
    use crate::finance::copilot::reach::gate::offered_reason;

    const ID: &str = "6f9619ff-8b86-d011-b42d-00c04fc964ff";

    #[test]
    fn a_contact_edit_is_a_name_or_a_note_and_nothing_else() {
        let n = PARTY_UPDATE
            .normalise(&json!({"party_id": ID, "display_name": "  Acme  ", "notes": "net 30"}))
            .unwrap();
        assert_eq!(n["display_name"], "Acme");
        assert_eq!(PARTY_UPDATE.normalise(&n).unwrap(), n);
        for key in [
            "email",
            "phone",
            "addresses",
            "channels",
            "tax_identities",
            "gstin",
            "tax_treatment",
            "credit_limit",
            "default_payment_terms_id",
            "default_currency",
            "status",
            "open_roles",
            "close_roles",
            "roles",
            "clear_fields",
            "remove_address_ids",
            "acknowledge_duplicates",
            "beneficiary_id",
            "bank_account",
            "expected_version",
        ] {
            let mut bad = n.clone();
            bad[key] = json!("PAYEE");
            assert!(PARTY_UPDATE.normalise(&bad).is_err(), "{key}");
        }
        for bad in [
            json!({"party_id": ID}),
            json!({"party_id": ID, "display_name": " "}),
            json!({"party_id": ID, "notes": ""}),
            json!({"party_id": ID, "display_name": "x".repeat(256)}),
            json!({"party_id": ID, "display_name": "\u{e9}".repeat(128)}),
            json!({"party_id": ID, "notes": "n".repeat(501)}),
            json!({"party_id": ID, "display_name": "Ac\u{202E}me"}),
        ] {
            assert!(PARTY_UPDATE.normalise(&bad).is_err(), "{bad}");
        }
        let spec = party_spec(&n, Uuid::nil(), 3);
        assert_eq!(spec.expected_version, 3);
        assert!(spec.status.is_none() && spec.credit_limit.is_none());
        assert!(spec.default_payment_terms_id.is_none() && spec.default_currency.is_none());
        assert!(spec.tax_treatment.is_none() && spec.open_roles.is_empty());
        assert!(spec.close_roles.is_empty() && spec.addresses.is_empty());
        assert!(spec.channels.is_empty() && spec.tax_identities.is_empty());
        assert!(spec.clear_fields.is_empty() && !spec.acknowledge_duplicates);
    }

    #[test]
    fn an_item_edit_is_a_name_a_description_or_a_price() {
        let n = CATALOG_UPDATE_ITEM
            .normalise(&json!({"item_id": ID, "unit_price": "120.50", "currency": "inr"}))
            .unwrap();
        assert_eq!(n["unit_price"], "120.5");
        assert_eq!(n["currency"], "INR");
        assert_eq!(CATALOG_UPDATE_ITEM.normalise(&n).unwrap(), n);
        for key in [
            "sku",
            "item_kind",
            "uom",
            "hsn_sac",
            "tax_category",
            "inv_item_id",
            "status",
            "price_list",
            "valid_from",
            "price",
        ] {
            let mut bad = n.clone();
            bad[key] = json!("x");
            assert!(CATALOG_UPDATE_ITEM.normalise(&bad).is_err(), "{key}");
        }
        for bad in [
            json!({"item_id": ID}),
            json!({"item_id": ID, "currency": "INR"}),
            json!({"item_id": ID, "unit_price": "-1"}),
            json!({"item_id": ID, "unit_price": 10.5}),
            json!({"item_id": ID, "unit_price": "1.00001"}),
            json!({"item_id": ID, "name": ""}),
        ] {
            assert!(CATALOG_UPDATE_ITEM.normalise(&bad).is_err(), "{bad}");
        }
    }

    fn read(price: Option<Price>) -> ItemRead {
        let now = chrono::Utc::now();
        ItemRead {
            item: CatalogItem {
                catalog_item_id: Uuid::nil(),
                entity_id: Uuid::nil(),
                sku: "CONS".into(),
                label: "Consulting".into(),
                description: "Per hour".into(),
                item_kind: CatalogItemKind::Service,
                uom_code: Some("HR".into()),
                status: CatalogItemStatus::Active,
                hsn_sac: Some("9983".into()),
                tax_category: Some("services".into()),
                inv_item_id: None,
                created_at: now,
                updated_at: now,
                row_version: 4,
            },
            uom: Some(UomInput {
                code: "HR".into(),
                label: "Hour".into(),
                dimension: UomDimension::Count,
                base_ratio: Some("1".into()),
            }),
            currency: "INR".into(),
            price,
            scheduled: None,
            day: "2026-12-08".into(),
        }
    }

    #[test]
    fn the_upsert_carries_over_what_the_model_did_not_name() {
        let current = read(Some(Price {
            unit_price: "100.00000000".into(),
            valid_from: "2026-12-08".into(),
            valid_to: Some("2026-12-31".into()),
        }));
        let spec = item_spec(
            &json!({"item_id": ID, "name": "Advice"}),
            &current,
            "2026-12-08",
        );
        assert_eq!(spec.sku, "CONS");
        assert_eq!(spec.label, "Advice");
        assert_eq!(spec.description, "Per hour");
        assert_eq!(spec.item_kind, CatalogItemKind::Service);
        assert_eq!(spec.uom.as_ref().map(|u| u.code.as_str()), Some("HR"));
        assert!(spec.hsn_sac.is_none() && spec.tax_category.is_none());
        assert!(spec.price.is_none());
        // The same price is not rewritten.
        let same = item_spec(&json!({"unit_price": "100"}), &current, "2026-12-08");
        assert!(same.price.is_none());
        let new = item_spec(&json!({"unit_price": "120"}), &current, "2026-12-08")
            .price
            .expect("price");
        assert_eq!(new.price_list, "BASE");
        assert_eq!(new.currency, "INR");
        assert_eq!(new.valid_from, "2026-12-08");
        assert_eq!(new.valid_to.as_deref(), Some("2026-12-31"));
        assert_eq!(price_words("100.00000000"), "100.0000");
        assert_eq!(price_words("0.00000125"), "0.00000125");
    }

    #[test]
    fn both_always_need_a_person_and_bind_the_version() {
        let tools: [&dyn ReachTool; 2] = [&PARTY_UPDATE, &CATALOG_UPDATE_ITEM];
        for tool in tools {
            assert_eq!(tool.review(), Review::Always, "{}", tool.name());
            assert!(offered_reason(tool.op()).is_none(), "{}", tool.name());
        }
        assert!(PARTY_UPDATE.observe(&json!({"party_id": ID})).is_some());
        assert!(CATALOG_UPDATE_ITEM
            .observe(&json!({"item_id": ID}))
            .is_some());
    }

    #[test]
    fn the_approver_reads_old_and_new_for_every_change() {
        let facts = ToolFacts {
            amount: Some("120.0000".into()),
            currency: Some("INR".into()),
            display: [
                ("name", json!("Consulting")),
                ("code", json!("CONS")),
                (
                    "changes",
                    json!([
                        changed("Name", "Consulting", "Advice"),
                        changed(
                            "Sales price",
                            "100.0000 INR",
                            "120.0000 INR from 2026-12-08"
                        ),
                    ]),
                ),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
            ..ToolFacts::default()
        };
        let read = CATALOG_UPDATE_ITEM.readable(&json!({"item_id": ID}), &facts);
        assert_eq!(
            read.headline,
            "Change the name and sales price of Consulting (CONS)"
        );
        assert_eq!(read.changes[0].before.as_deref(), Some("Consulting"));
        assert_eq!(read.changes[0].after.as_deref(), Some("Advice"));
        assert_eq!(read.changes[1].before.as_deref(), Some("100.0000 INR"));
        assert_eq!(read.amount.as_deref(), Some("120.0000"));
    }
}
