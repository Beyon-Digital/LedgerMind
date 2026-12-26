//! Typed tax setup routes over the canonical command boundary and read snapshot.

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use serde_json::{json, Map, Value};

use crate::api::v2::wire::{self, ApiErr};
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::commercial::documents;
use crate::finance::commercial::master_data::classification;
use crate::tax::commands::{self as reg_cmd, RegistrationRef};
use crate::tax::export;
use crate::tax::gst_details;
use crate::tax::hsn;
use crate::tax::profile::{self, service, EntityKind, SaveTaxProfile};
use crate::tax::registrations::{self, EnableRequest, ResolveRequest};
use crate::tax::returns;
use crate::tax::scheme;
use crate::tax::several;
use crate::tax::withholding;
use crate::tax::{tax_report_tx, TaxReportFilters};
use crate::AppState;

pub static OPS: &[&str] = &[
    service::SAVE_OPERATION,
    crate::tax::gst::SAVE_OPERATION,
    reg_cmd::ENABLE_OPERATION,
    reg_cmd::DISABLE_OPERATION,
    reg_cmd::UPGRADE_OPERATION,
    gst_details::SAVE_DETAILS_OPERATION,
    gst_details::SET_UQC_OPERATION,
    scheme::SET_SCHEME_OPERATION,
    withholding::party::SAVE_PROFILE_OPERATION,
    returns::preferences::SAVE_OPERATION,
    returns::prepare::PREPARE_OPERATION,
    returns::review::REVIEW_OPERATION,
    returns::statement::IMPORT_OPERATION,
    returns::filing::MARK_FILED_OPERATION,
    returns::settle::SETTLE_OPERATION,
    returns::settle::REVERSE_OPERATION,
    several::SET_DEFAULT_OPERATION,
    several::ASSIGN_SERIES_OPERATION,
];
/// The commands of this file that the capabilities inventory lists as
/// implemented (the working-paper commands have a state of their own).
pub static CONFIGURATION_OPS: &[&str] = &[
    reg_cmd::ENABLE_OPERATION,
    reg_cmd::DISABLE_OPERATION,
    reg_cmd::UPGRADE_OPERATION,
    gst_details::SAVE_DETAILS_OPERATION,
    gst_details::SET_UQC_OPERATION,
    scheme::SET_SCHEME_OPERATION,
    withholding::party::SAVE_PROFILE_OPERATION,
    returns::preferences::SAVE_OPERATION,
    returns::prepare::PREPARE_OPERATION,
    returns::review::REVIEW_OPERATION,
    returns::statement::IMPORT_OPERATION,
    returns::filing::MARK_FILED_OPERATION,
    returns::settle::SETTLE_OPERATION,
    returns::settle::REVERSE_OPERATION,
    several::SET_DEFAULT_OPERATION,
    several::ASSIGN_SERIES_OPERATION,
];
pub static READS: &[(&str, &str, &str)] = &[
    ("tax", "gst-draft", "/api/v2/finance/reads/tax/gst-draft"),
    ("tax", "catalog", "/api/v2/finance/reads/tax/catalog"),
    ("tax", "profile", "/api/v2/finance/reads/tax/profile"),
    ("tax", "preview", "/api/v2/finance/reads/tax/preview"),
    ("tax", "packs", "/api/v2/finance/reads/tax/packs"),
    (
        "tax",
        "registrations",
        "/api/v2/finance/reads/tax/registrations",
    ),
    ("tax", "resolve", "/api/v2/finance/reads/tax/resolve"),
    ("tax", "report", "/api/v2/finance/reads/tax/report"),
    ("tax", "hsn-search", "/api/v2/finance/reads/tax/hsn-search"),
    (
        "tax",
        "unclassified-items",
        "/api/v2/finance/reads/tax/unclassified-items",
    ),
    (
        "tax",
        "item-classifications",
        "/api/v2/finance/reads/tax/item-classifications",
    ),
    (
        "tax",
        "document-facts",
        "/api/v2/finance/reads/tax/document-facts",
    ),
    (
        "tax",
        "registration-details",
        "/api/v2/finance/reads/tax/registration-details",
    ),
    (
        "tax",
        "registration-scheme",
        "/api/v2/finance/reads/tax/registration-scheme",
    ),
    (
        "tax",
        "composition-liability",
        "/api/v2/finance/reads/tax/composition-liability",
    ),
    ("tax", "units", "/api/v2/finance/reads/tax/units"),
    (
        "tax",
        "withholding-sections",
        "/api/v2/finance/reads/tax/withholding-sections",
    ),
    (
        "tax",
        "withholding-party",
        "/api/v2/finance/reads/tax/withholding-party",
    ),
    (
        "tax",
        "withholding-ytd",
        "/api/v2/finance/reads/tax/withholding-ytd",
    ),
    (
        "tax",
        "document-withholding",
        "/api/v2/finance/reads/tax/document-withholding",
    ),
    ("tax", "einvoice", "/api/v2/finance/reads/tax/einvoice"),
    (
        "tax",
        "einvoice-batch",
        "/api/v2/finance/reads/tax/einvoice-batch",
    ),
    ("tax", "ewaybill", "/api/v2/finance/reads/tax/ewaybill"),
    ("tax", "calendar", "/api/v2/finance/reads/tax/calendar"),
    (
        "tax",
        "return-preview",
        "/api/v2/finance/reads/tax/return-preview",
    ),
    ("tax", "return", "/api/v2/finance/reads/tax/return"),
    ("tax", "gstr2b", "/api/v2/finance/reads/tax/gstr2b"),
    ("tax", "liability", "/api/v2/finance/reads/tax/liability"),
    (
        "tax",
        "return-export",
        "/api/v2/finance/reads/tax/return-export",
    ),
];

pub fn can_configure(ctx: &ResolvedExecutionContext) -> bool {
    ctx.has_capability("entity:manage") && ctx.has_scope("tax:write")
}

fn version(r: &wire::ReadCtx<'_>, field: &str) -> Result<Option<i32>, ApiErr> {
    r.q_i64(field)?
        .map(|v| {
            i32::try_from(v)
                .ok()
                .filter(|v| *v > 0)
                .ok_or_else(|| ApiErr::invalid_field(field, "expected a positive revision"))
        })
        .transpose()
}

fn cmd_err(e: crate::tax::TaxError) -> ApiErr {
    ApiErr::from(crate::finance::commands::CommandError::from(e))
}

/// Install any missing bundled pack before a read-only transaction opens.
fn seed<'c>(
    registry: &'c crate::db::DbRegistry,
    ctx: &'c ResolvedExecutionContext,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), ApiErr>> + Send + 'c>> {
    Box::pin(async move {
        let target = crate::finance::authorization::open_routing_target(registry, ctx.route())
            .await
            .map_err(ApiErr::from)?;
        crate::tax::store::ensure_bundled(registry, target)
            .await
            .map_err(cmd_err)?;
        Ok(())
    })
}

async fn catalog(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx_prepared(state, headers, query, seed, |r, tx| {
        Box::pin(async move {
            service::require_read(r.ctx)?;
            let country = r.q_string_req("country")?;
            let kind = r.q_string_req("entity_kind")?;
            let kind: EntityKind = serde_json::from_value(Value::String(kind))
                .map_err(|_| ApiErr::invalid_field("entity_kind", "unknown taxpayer kind"))?;
            let as_of = r.q_string_req("as_of")?;
            let result = profile::catalog_tx(tx, r.ctx.entity_id(), &country, kind, &as_of).await?;
            let mut result = serde_json::to_value(result)
                .map_err(|_| ApiErr::dependency("tax_catalog_serialization"))?;
            result["can_configure"] = json!(can_configure(r.ctx));
            Ok(result)
        })
    })
    .await
}

async fn packs(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx_prepared(state, headers, query, seed, |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            let packs = registrations::list_packs_tx(tx, Some(r.ctx.entity_id()))
                .await
                .map_err(cmd_err)?;
            Ok(json!({"packs": packs, "can_configure": can_configure(r.ctx)}))
        })
    })
    .await
}

async fn list_registrations(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx_prepared(state, headers, query, seed, |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            let include_inactive = r.q_bool("include_inactive")?.unwrap_or(false);
            let list =
                registrations::list_registrations_tx(tx, Some(r.ctx.entity_id()), include_inactive)
                    .await
                    .map_err(cmd_err)?;
            Ok(json!({"registrations": list, "can_configure": can_configure(r.ctx)}))
        })
    })
    .await
}

async fn resolve(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx_prepared(state, headers, query, seed, |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            let req = ResolveRequest {
                registration_id: r.q_string("registration_id")?,
                jurisdiction: r.q_string("jurisdiction")?,
                counterparty_country: r.q_string("counterparty_country")?,
                counterparty_region: r.q_string("counterparty_region")?,
                home_region: r.q_string("home_region")?,
                document_date: r.q_string("document_date")?,
                direction: r.q_string("direction")?,
                item_category: r.q_string("item_category")?,
                party_treatment: r.q_string("party_treatment")?,
                reverse_charge: r.q_bool("reverse_charge")?,
                home_scheme: None,
            };
            let rows = registrations::resolve_tx(tx, Some(r.ctx.entity_id()), &req)
                .await
                .map_err(cmd_err)?;
            Ok(json!({"suggestions": rows}))
        })
    })
    .await
}

/// The tax report: per tax code, the taxable base, tax collected, tax paid
/// and net payable over an inclusive date range, with reversing documents
/// (credit notes, debit notes, voids) counted negatively. Both dates are
/// required; the registration and jurisdiction filters are optional.
async fn report(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            let range = crate::accounting::ReportRange {
                start: Some(r.q_string_req("start")?),
                end: Some(r.q_string_req("end")?),
            };
            let registration_id = r.q_string("registration_id")?;
            let jurisdiction = r.q_string("jurisdiction")?;
            let report = tax_report_tx(
                tx,
                &range,
                &TaxReportFilters {
                    registration_id: registration_id.as_deref(),
                    jurisdiction: jurisdiction.as_deref(),
                },
            )
            .await
            .map_err(cmd_err)?;
            serde_json::to_value(report).map_err(|_| ApiErr::dependency("tax_report_serialization"))
        })
    })
    .await
}

/// A read's `limit`: 1 to `max`, `default` when absent.
fn limit_of(stated: Option<i64>, default: usize, max: usize) -> Result<usize, ApiErr> {
    match stated {
        None => Ok(default),
        Some(v) => usize::try_from(v)
            .ok()
            .filter(|v| (1..=max).contains(v))
            .ok_or_else(|| ApiErr::invalid_field("limit", format!("expected 1 to {max}"))),
    }
}

/// Search the HSN/SAC dictionary by the start of a code or by words.
async fn hsn_search(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, _tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            let q = r.q_string_req("q")?;
            let kind = r
                .q_enum::<crate::finance::commercial::master_data::types::CatalogItemKind>(
                    "kind",
                )?;
            let limit = limit_of(r.q_i64("limit")?, 20, hsn::SEARCH_LIMIT)?;
            let dictionary = hsn::dictionary();
            Ok(json!({
                "matches": dictionary.search(&q, kind, limit),
                "dictionary_version": dictionary.version,
                "headings_complete": dictionary.headings_complete,
            }))
        })
    })
    .await
}

/// Active items with no HSN/SAC code, or one the dictionary refuses.
async fn unclassified_items(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            let limit = limit_of(r.q_i64("limit")?, 100, 500)?;
            Ok(classification::unclassified_items(tx, r.ctx.entity_id(), limit).await?)
        })
    })
    .await
}

/// Who gave one item its codes, newest first.
async fn item_classifications(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            let item = r.q_uuid_req("catalog_item_id")?;
            Ok(classification::history(tx, r.ctx.entity_id(), item).await?)
        })
    })
    .await
}

/// The GST facts a document froze when it issued. `facts` is null for a
/// document that has none, with the reason.
async fn document_facts(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            let header_id = r.q_uuid_req("header_id")?;
            let entity_id = r.ctx.entity_id();
            let header = documents::rows::get_header(tx, &entity_id, &header_id)
                .await?
                .ok_or_else(|| documents::DocumentError::not_found("document", header_id))?;
            let facts = documents::gst_facts::read(tx, &entity_id, &header_id).await?;
            let absent = match (&facts, header.status) {
                (Some(_), _) => None,
                (None, documents::DocumentStatus::Draft) => Some("not_issued"),
                (None, _) => Some("issued_without_gst_facts"),
            };
            Ok(json!({
                "header_id": header_id.to_string(),
                "facts": facts,
                "absent_reason": absent,
            }))
        })
    })
    .await
}

/// The seller details a registration's documents carry today.
async fn registration_details(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            let registration = r.q_uuid_req("registration_id")?;
            let details = gst_details::current_details(tx, &registration).await?;
            Ok(json!({"details": details, "can_configure": can_configure(r.ctx)}))
        })
    })
    .await
}

/// The scheme of a registration on a date (`as_of`), and every change of it.
async fn registration_scheme(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            let registration = r.q_uuid_req("registration_id")?;
            let as_of = r.q_date_req("as_of")?.to_db_string();
            Ok(scheme::history(tx, &registration, &as_of).await?)
        })
    })
    .await
}

/// The composition tax a registration owes on a quarter's turnover.
async fn composition_liability(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            let registration = r.q_uuid_req("registration_id")?;
            let quarter = r.q_string_req("quarter")?;
            let entity_id = r.ctx.entity_id();
            Ok(scheme::quarter_liability(tx, &entity_id, &registration, &quarter).await?)
        })
    })
    .await
}

/// The workspace's units with the GST unit code each maps to.
async fn units(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            Ok(gst_details::units(tx, &r.ctx.entity_id()).await?)
        })
    })
    .await
}

/// The withholding sections in force on a date.
async fn withholding_sections(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            let date = r.q_date_req("date")?.to_db_string();
            Ok(withholding::party::sections(tx, &r.ctx.entity_id(), &date).await?)
        })
    })
    .await
}

/// A party's withholding profile and the kind of payee it counts as.
async fn withholding_party(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            let party_id = r.q_uuid_req("party_id")?;
            Ok(withholding::party::profile(tx, &r.ctx.entity_id(), &party_id).await?)
        })
    })
    .await
}

/// What a party's documents of a financial year add up to under one section.
async fn withholding_ytd(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            let party_id = r.q_uuid_req("party_id")?;
            let section = r.q_string_req("section")?;
            let fy = r.q_string_req("fy")?;
            let entity_id = r.ctx.entity_id();
            Ok(documents::withholding::year_read(tx, &entity_id, &party_id, &section, &fy).await?)
        })
    })
    .await
}

/// The income tax an issued document withheld or collected.
async fn document_withholding(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            let header_id = r.q_uuid_req("header_id")?;
            let row = documents::withholding::read(tx, &r.ctx.entity_id(), &header_id).await?;
            Ok(json!({"header_id": header_id.to_string(), "withholding": row}))
        })
    })
    .await
}

/// The e-invoice file of one issued document, or what stops it.
async fn einvoice(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            let header_id = r.q_uuid_req("header_id")?;
            Ok(export::load::einvoice(tx, &r.ctx.entity_id(), &header_id).await?)
        })
    })
    .await
}

/// Every GST return each registration files between two months, when it is due
/// and where it stands (`from` and `to`, `YYYY-MM`; `registration_id` limits it
/// to one). Without a range: the last three months and the next one.
async fn filing_calendar(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx_prepared(state, headers, query, seed, |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            let today = returns::calendar::today_ist();
            let (first, last) = returns::calendar::default_range(today);
            let from = match r.q_string("from")? {
                Some(month) => returns::parse_month("from", &month)?,
                None => first,
            };
            let to = match r.q_string("to")? {
                Some(month) => returns::parse_month("to", &month)?,
                None => last,
            };
            let only = r.q_uuid("registration_id")?;
            let entity_id = r.ctx.entity_id();
            Ok(returns::calendar::read(tx, &entity_id, only, from, to, today).await?)
        })
    })
    .await
}

/// The return a read is about: `registration_id`, `form`, `period_start`
/// (`YYYY-MM`) and `period_months` (1, or 3 for a quarter).
fn return_of(
    r: &wire::ReadCtx<'_>,
) -> Result<(uuid::Uuid, returns::ReturnForm, returns::TaxPeriod), ApiErr> {
    let registration = r.q_uuid_req("registration_id")?;
    let form = returns::ReturnForm::parse(&r.q_string_req("form")?)?;
    let start = r.q_string_req("period_start")?;
    let months = r.q_i64("period_months")?.unwrap_or(1);
    Ok((
        registration,
        form,
        returns::TaxPeriod::parse(&start, months)?,
    ))
}

fn page_of(r: &wire::ReadCtx<'_>) -> Result<returns::reads::Page, ApiErr> {
    let offset = match r.q_i64("offset")? {
        Some(v) => usize::try_from(v)
            .map_err(|_| ApiErr::invalid_field("offset", "must not be negative"))?,
        None => 0,
    };
    let limit = limit_of(r.q_i64("limit")?, 200, returns::reads::PAGE_MAX)?;
    Ok(returns::reads::Page { offset, limit })
}

/// What the books give one return right now, without keeping it: its tables,
/// HSN and document summaries, and what is wrong.
async fn return_preview(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            let (registration, form, period) = return_of(r)?;
            let page = page_of(r)?;
            let entity_id = r.ctx.entity_id();
            Ok(returns::reads::preview(tx, &entity_id, &registration, form, period, page).await?)
        })
    })
    .await
}

/// One prepared return, with whether the books moved since, what was decided
/// and what still stops its export. `version` picks an older one.
async fn return_detail(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx_prepared(state, headers, query, seed, |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            let (registration, form, period) = return_of(r)?;
            let wanted = version(r, "version")?;
            let page = page_of(r)?;
            let entity_id = r.ctx.entity_id();
            let today = returns::calendar::today_ist();
            Ok(returns::reads::detail(
                tx,
                &entity_id,
                &registration,
                form,
                period,
                wanted,
                page,
                today,
            )
            .await?)
        })
    })
    .await
}

/// A month's GSTR-2B statement (`period`, `YYYY-MM`) and what became of each
/// purchase and each of its rows.
async fn gstr2b(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            let registration = r.q_uuid_req("registration_id")?;
            let month = returns::parse_month("period", &r.q_string_req("period")?)?;
            let wanted = version(r, "version")?;
            let page = page_of(r)?;
            let entity_id = r.ctx.entity_id();
            Ok(returns::reads::gstr2b(tx, &entity_id, &registration, month, wanted, page).await?)
        })
    })
    .await
}

/// The tax a period makes payable: output tax, credit set against it in the
/// lawful order, and the cash left to pay.
async fn return_liability(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx_prepared(state, headers, query, seed, |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            let registration = r.q_uuid_req("registration_id")?;
            let start = r.q_string_req("period_start")?;
            let months = r.q_i64("period_months")?.unwrap_or(1);
            let period = returns::TaxPeriod::parse(&start, months)?;
            let entity_id = r.ctx.entity_id();
            let today = returns::calendar::today_ist();
            Ok(returns::reads::liability(tx, &entity_id, &registration, period, today).await?)
        })
    })
    .await
}

/// The files of a prepared return, or everything that stops them. `format` is
/// `json` (the portal's own), `csv` (GSTR-1, for the offline tool) or
/// `worksheet` (GSTR-3B). Nothing is sent anywhere.
async fn return_export(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx_prepared(state, headers, query, seed, |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            let (registration, form, period) = return_of(r)?;
            let wanted = version(r, "version")?;
            let format = r.q_string("format")?.unwrap_or_else(|| "json".into());
            let format = returns::reads::Format::parse(&format, form)?;
            let entity_id = r.ctx.entity_id();
            let today = returns::calendar::today_ist();
            Ok(returns::reads::export(
                tx,
                &entity_id,
                &registration,
                form,
                period,
                wanted,
                format,
                today,
            )
            .await?)
        })
    })
    .await
}

fn export_body(body: &Bytes, known: &[&str]) -> Result<Value, ApiErr> {
    let v: Value = wire::json_body(body, wire::MAX_BODY_BYTES).map_err(|fault| {
        ApiErr::invalid(match fault {
            wire::BodyFault::TooLarge => "body_too_large",
            wire::BodyFault::Unreadable(_) => "body_must_be_json",
        })
    })?;
    match v.as_object() {
        Some(o) if o.keys().all(|k| known.contains(&k.as_str())) => Ok(v),
        Some(_) => Err(ApiErr::invalid("unknown_field")),
        None => Err(ApiErr::invalid("body_must_be_an_object")),
    }
}

/// `POST tax/einvoice-batch` — `{header_ids}`: the e-invoice files of up to a
/// hundred documents. A read: it writes nothing.
async fn einvoice_batch(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let ids = match export_body(&body, &["header_ids"])
        .and_then(|v| export::load::header_ids(&v).map_err(ApiErr::from))
    {
        Ok(ids) => ids,
        Err(e) => return e.into_response(),
    };
    wire::read_tx(state, headers, Map::new(), move |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            Ok(export::load::einvoice_batch(tx, &r.ctx.entity_id(), &ids).await?)
        })
    })
    .await
}

/// `POST tax/ewaybill` — `{header_ids, transport}`: one e-way bill file for the
/// chosen documents. A read: neither the file nor the transport details are
/// kept.
async fn ewaybill(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    let decode = || -> Result<(Vec<uuid::Uuid>, export::ewaybill::Transport), ApiErr> {
        let v = export_body(&body, &["header_ids", "transport"])?;
        let ids = export::load::header_ids(&v).map_err(ApiErr::from)?;
        let transport = serde_json::from_value(v["transport"].clone())
            .map_err(|e| ApiErr::invalid_field("transport", e.to_string()))?;
        Ok((ids, transport))
    };
    let (ids, transport) = match decode() {
        Ok(decoded) => decoded,
        Err(e) => return e.into_response(),
    };
    wire::read_tx(state, headers, Map::new(), move |r, tx| {
        Box::pin(async move {
            reg_cmd::require_read(r.ctx)?;
            Ok(export::load::ewaybill(tx, &r.ctx.entity_id(), &ids, &transport).await?)
        })
    })
    .await
}

async fn save_party_withholding(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        withholding::party::SAVE_PROFILE_OPERATION,
        |c| {
            Box::pin(async move {
                let input: withholding::party::SaveProfile =
                    serde_json::from_value(c.payload.clone()).map_err(|e| {
                        ApiErr::invalid(format!("invalid withholding profile: {e}"))
                    })?;
                Ok(withholding::party::save_profile(c.registry, c.ctx, c.key(), input).await?)
            })
        },
    )
    .await
}

async fn save_registration_details(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        gst_details::SAVE_DETAILS_OPERATION,
        |c| {
            Box::pin(async move {
                let input: gst_details::SaveDetails = serde_json::from_value(c.payload.clone())
                    .map_err(|e| ApiErr::invalid(format!("invalid seller details: {e}")))?;
                Ok(gst_details::save_details(c.registry, c.ctx, c.key(), input).await?)
            })
        },
    )
    .await
}

async fn import_gstr2b(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(
        state,
        headers,
        body,
        returns::statement::IMPORT_OPERATION,
        |c| {
            Box::pin(async move {
                let input: returns::statement::Import =
                    serde_json::from_value(c.payload.clone())
                        .map_err(|e| ApiErr::invalid(format!("invalid import: {e}")))?;
                let media = c.media.as_deref();
                Ok(returns::statement::import(c.registry, c.ctx, c.key(), input, media).await?)
            })
        },
    )
    .await
}

/// `tax.return.mark_filed`: a person says they filed this version on the
/// portal. Nothing is filed from here.
async fn mark_return_filed(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        returns::filing::MARK_FILED_OPERATION,
        |c| {
            Box::pin(async move {
                let input: returns::filing::MarkFiled =
                    serde_json::from_value(c.payload.clone())
                        .map_err(|e| ApiErr::invalid(format!("invalid filing: {e}")))?;
                let today = returns::calendar::today_ist();
                Ok(returns::filing::mark_filed(c.registry, c.ctx, c.key(), input, today).await?)
            })
        },
    )
    .await
}

/// `tax.return.settle`: a person says the tax of a filed GSTR-3B was paid; one
/// journal clears it.
async fn settle_return(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(
        state,
        headers,
        body,
        returns::settle::SETTLE_OPERATION,
        |c| {
            Box::pin(async move {
                let input: returns::settle::Settle = serde_json::from_value(c.payload.clone())
                    .map_err(|e| ApiErr::invalid(format!("invalid settlement: {e}")))?;
                let today = returns::calendar::today_ist();
                Ok(returns::settle::settle(c.registry, c.ctx, c.key(), input, today).await?)
            })
        },
    )
    .await
}

/// `tax.return.settlement.reverse`: take a settlement back with its mirror
/// journal.
async fn reverse_settlement(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        returns::settle::REVERSE_OPERATION,
        |c| {
            Box::pin(async move {
                let input: returns::settle::Reverse = serde_json::from_value(c.payload.clone())
                    .map_err(|e| ApiErr::invalid(format!("invalid reversal: {e}")))?;
                let today = returns::calendar::today_ist();
                Ok(returns::settle::reverse(c.registry, c.ctx, c.key(), input, today).await?)
            })
        },
    )
    .await
}

async fn prepare_return(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        returns::prepare::PREPARE_OPERATION,
        |c| {
            Box::pin(async move {
                let input: returns::prepare::Prepare = serde_json::from_value(c.payload.clone())
                    .map_err(|e| ApiErr::invalid(format!("invalid return: {e}")))?;
                Ok(returns::prepare::prepare(c.registry, c.ctx, c.key(), input).await?)
            })
        },
    )
    .await
}

async fn review_return(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(
        state,
        headers,
        body,
        returns::review::REVIEW_OPERATION,
        |c| {
            Box::pin(async move {
                let input: returns::review::SaveReview = serde_json::from_value(c.payload.clone())
                    .map_err(|e| ApiErr::invalid(format!("invalid review: {e}")))?;
                Ok(returns::review::save(c.registry, c.ctx, c.key(), input).await?)
            })
        },
    )
    .await
}

/// `tax.registration.set_default`: the GSTIN documents use when nothing on them
/// says otherwise.
async fn set_default_registration(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, several::SET_DEFAULT_OPERATION, |c| {
        Box::pin(async move {
            let input: reg_cmd::RegistrationRef = serde_json::from_value(c.payload.clone())
                .map_err(|e| ApiErr::invalid(format!("invalid registration: {e}")))?;
            Ok(several::set_default(c.registry, c.ctx, c.key(), input).await?)
        })
    })
    .await
}

/// `tax.registration.assign_series`: which GSTIN a number series is for.
async fn assign_series(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(
        state,
        headers,
        body,
        several::ASSIGN_SERIES_OPERATION,
        |c| {
            Box::pin(async move {
                let input: several::AssignSeries = serde_json::from_value(c.payload.clone())
                    .map_err(|e| ApiErr::invalid(format!("invalid series: {e}")))?;
                Ok(several::assign_series(c.registry, c.ctx, c.key(), input).await?)
            })
        },
    )
    .await
}

async fn save_filing_preferences(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(
        state,
        headers,
        body,
        returns::preferences::SAVE_OPERATION,
        |c| {
            Box::pin(async move {
                let input: returns::preferences::SavePreferences =
                    serde_json::from_value(c.payload.clone())
                        .map_err(|e| ApiErr::invalid(format!("invalid preferences: {e}")))?;
                Ok(returns::preferences::save(c.registry, c.ctx, c.key(), input).await?)
            })
        },
    )
    .await
}

async fn set_registration_scheme(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, scheme::SET_SCHEME_OPERATION, |c| {
        Box::pin(async move {
            let input: scheme::SetScheme = serde_json::from_value(c.payload.clone())
                .map_err(|e| ApiErr::invalid(format!("invalid scheme: {e}")))?;
            Ok(scheme::set_scheme(c.registry, c.ctx, c.key(), input).await?)
        })
    })
    .await
}

async fn set_unit_code(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, gst_details::SET_UQC_OPERATION, |c| {
        Box::pin(async move {
            let input: gst_details::SetUqc = serde_json::from_value(c.payload.clone())
                .map_err(|e| ApiErr::invalid(format!("invalid unit code: {e}")))?;
            Ok(gst_details::set_uqc(c.registry, c.ctx, c.key(), input).await?)
        })
    })
    .await
}

async fn enable_registration(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, reg_cmd::ENABLE_OPERATION, |c| {
        Box::pin(async move {
            let input: EnableRequest = serde_json::from_value(c.payload.clone())
                .map_err(|e| ApiErr::invalid(format!("invalid registration: {e}")))?;
            Ok(reg_cmd::enable(c.registry, c.ctx, c.key(), input).await?)
        })
    })
    .await
}

async fn disable_registration(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, reg_cmd::DISABLE_OPERATION, |c| {
        Box::pin(async move {
            let input: RegistrationRef = serde_json::from_value(c.payload.clone())
                .map_err(|e| ApiErr::invalid(format!("invalid registration: {e}")))?;
            Ok(reg_cmd::disable(c.registry, c.ctx, c.key(), input).await?)
        })
    })
    .await
}

async fn upgrade_registration(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, reg_cmd::UPGRADE_OPERATION, |c| {
        Box::pin(async move {
            let input: RegistrationRef = serde_json::from_value(c.payload.clone())
                .map_err(|e| ApiErr::invalid(format!("invalid registration: {e}")))?;
            Ok(reg_cmd::upgrade(c.registry, c.ctx, c.key(), input).await?)
        })
    })
    .await
}

async fn get_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            Ok(json!({"profile": profile::get_profile(tx, r.ctx, version(r, "version")?).await?}))
        })
    })
    .await
}

async fn preview(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            let version = version(r, "profile_version")?
                .ok_or_else(|| ApiErr::invalid_field("profile_version", "required"))?;
            let code = r.q_string_req("code")?;
            let amount = r.q_string_req("amount")?;
            let document_date = r.q_string_req("document_date")?;
            let mode = r.q_string("mode")?;
            let result = profile::preview(
                tx,
                r.ctx,
                version,
                &code,
                &amount,
                &document_date,
                mode.as_deref(),
            )
            .await?;
            serde_json::to_value(result)
                .map_err(|_| ApiErr::dependency("tax_preview_serialization"))
        })
    })
    .await
}

async fn save_profile(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, service::SAVE_OPERATION, |c| {
        Box::pin(async move {
            let input: SaveTaxProfile = serde_json::from_value(c.payload.clone())
                .map_err(|e| ApiErr::invalid(format!("invalid tax profile: {e}")))?;
            Ok(profile::save_profile(c.registry, c.ctx, c.key(), input).await?)
        })
    })
    .await
}

async fn gst_draft(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state,headers,query,|r,tx|Box::pin(async move {
        Ok(json!({"draft": crate::tax::gst::get(tx,r.ctx,&r.q_string_req("period")?,version(r,"version")?,r.q_uuid("registration_id")?).await?}))
    })).await
}
async fn save_gst_draft(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, crate::tax::gst::SAVE_OPERATION, |c| {
        Box::pin(async move {
            let input = serde_json::from_value(c.payload.clone())
                .map_err(|e| ApiErr::invalid(format!("invalid GST draft: {e}")))?;
            Ok(crate::tax::gst::save(c.registry, c.ctx, c.key(), input).await?)
        })
    })
    .await
}
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v2/finance/reads/tax/gst-draft", get(gst_draft))
        .route(
            "/api/v2/finance/commands/tax.gst.draft.save",
            post(save_gst_draft),
        )
        .route("/api/v2/finance/reads/tax/catalog", get(catalog))
        .route("/api/v2/finance/reads/tax/profile", get(get_profile))
        .route("/api/v2/finance/reads/tax/preview", get(preview))
        .route("/api/v2/finance/reads/tax/packs", get(packs))
        .route(
            "/api/v2/finance/reads/tax/registrations",
            get(list_registrations),
        )
        .route("/api/v2/finance/reads/tax/resolve", get(resolve))
        .route("/api/v2/finance/reads/tax/report", get(report))
        .route("/api/v2/finance/reads/tax/hsn-search", get(hsn_search))
        .route(
            "/api/v2/finance/reads/tax/unclassified-items",
            get(unclassified_items),
        )
        .route(
            "/api/v2/finance/reads/tax/item-classifications",
            get(item_classifications),
        )
        .route(
            "/api/v2/finance/reads/tax/document-facts",
            get(document_facts),
        )
        .route(
            "/api/v2/finance/reads/tax/registration-details",
            get(registration_details),
        )
        .route(
            "/api/v2/finance/reads/tax/registration-scheme",
            get(registration_scheme),
        )
        .route(
            "/api/v2/finance/reads/tax/composition-liability",
            get(composition_liability),
        )
        .route("/api/v2/finance/reads/tax/units", get(units))
        .route(
            "/api/v2/finance/reads/tax/withholding-sections",
            get(withholding_sections),
        )
        .route(
            "/api/v2/finance/reads/tax/withholding-party",
            get(withholding_party),
        )
        .route(
            "/api/v2/finance/reads/tax/withholding-ytd",
            get(withholding_ytd),
        )
        .route(
            "/api/v2/finance/reads/tax/document-withholding",
            get(document_withholding),
        )
        .route("/api/v2/finance/reads/tax/einvoice", get(einvoice))
        .route(
            "/api/v2/finance/reads/tax/einvoice-batch",
            post(einvoice_batch),
        )
        .route("/api/v2/finance/reads/tax/ewaybill", post(ewaybill))
        .route("/api/v2/finance/reads/tax/calendar", get(filing_calendar))
        .route(
            "/api/v2/finance/reads/tax/return-preview",
            get(return_preview),
        )
        .route("/api/v2/finance/reads/tax/return", get(return_detail))
        .route("/api/v2/finance/reads/tax/gstr2b", get(gstr2b))
        .route("/api/v2/finance/reads/tax/liability", get(return_liability))
        .route(
            "/api/v2/finance/reads/tax/return-export",
            get(return_export),
        )
        .route(
            "/api/v2/finance/commands/tax.withholding.party_profile.save",
            post(save_party_withholding),
        )
        .route(
            "/api/v2/finance/commands/tax.registration.save_details",
            post(save_registration_details),
        )
        .route(
            "/api/v2/finance/commands/tax.registration.set_scheme",
            post(set_registration_scheme),
        )
        .route(
            "/api/v2/finance/commands/commercial.uom.set_gst_uqc",
            post(set_unit_code),
        )
        .route(
            "/api/v2/finance/commands/tax.registration.enable",
            post(enable_registration),
        )
        .route(
            "/api/v2/finance/commands/tax.registration.disable",
            post(disable_registration),
        )
        .route(
            "/api/v2/finance/commands/tax.registration.upgrade",
            post(upgrade_registration),
        )
        .route(
            "/api/v2/finance/commands/tax.filing.preferences.save",
            post(save_filing_preferences),
        )
        .route(
            "/api/v2/finance/commands/tax.return.prepare",
            post(prepare_return),
        )
        .route(
            "/api/v2/finance/commands/tax.return.review",
            post(review_return),
        )
        .route(
            "/api/v2/finance/commands/tax.gst.gstr2b.import",
            post(import_gstr2b),
        )
        .route(
            "/api/v2/finance/commands/tax.return.mark_filed",
            post(mark_return_filed),
        )
        .route(
            "/api/v2/finance/commands/tax.return.settle",
            post(settle_return),
        )
        .route(
            "/api/v2/finance/commands/tax.return.settlement.reverse",
            post(reverse_settlement),
        )
        .route(
            "/api/v2/finance/commands/tax.registration.set_default",
            post(set_default_registration),
        )
        .route(
            "/api/v2/finance/commands/tax.registration.assign_series",
            post(assign_series),
        )
        .route(
            "/api/v2/finance/commands/tax.profile.save",
            post(save_profile),
        )
}
