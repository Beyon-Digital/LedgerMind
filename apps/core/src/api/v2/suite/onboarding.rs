//! Routes for setting up a workspace's books (spec
//! `suite-payments-onboarding-workbench`, stream 5): the country starter
//! chart, chart import, opening balances, the setup checklist and applying a
//! firm's template.
//!
//! Like the rest of `suite`, nothing here bypasses the command boundary:
//! commands go through `wire::command` into `uow::execute`, reads through
//! `wire::read_tx`. The logic is in `finance::setup` and
//! `finance::accounts::{chart_plan, import}`.
//!
//! The commands are listed in `suite::OPS`. `scripts/gen-copilot-reads.py`
//! lifts the GET reads of this file into the Copilot read registry, so each
//! read's work is one closure over `r` and `tx`. A read whose input does not
//! fit a query string takes it in a POST body and is not lifted.

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use serde_json::{Map, Value};

use crate::api::v2::wire::{self, ApiErr, ReadCtx};
use crate::finance::accounts::import;
use crate::finance::authorization::capability as cap;
use crate::finance::setup::starter_chart;
use crate::AppState;

pub static READS: &[(&str, &str, &str)] = &[
    (
        "setup",
        "starter_chart",
        "/api/v2/finance/reads/setup/starter_chart",
    ),
    (
        "accounts",
        "preview_import",
        "/api/v2/finance/reads/accounts/preview_import",
    ),
];

/// Who may look at how the books are set up: anyone who keeps or reads them.
const SETUP_READ: &[&str] = &[
    cap::ENTITY_MANAGE,
    cap::JOURNAL_POST,
    cap::REPORT_EXPORT,
    cap::PARTY_READ,
];

/// Require at least one of `caps`.
fn need_any(r: &ReadCtx<'_>, caps: &[&str]) -> Result<(), ApiErr> {
    if caps.iter().any(|c| r.ctx.has_capability(c)) {
        return Ok(());
    }
    Err(ApiErr::new(
        "FORBIDDEN",
        format!("capability:{}", caps.join("|")),
        "request the missing capability",
    ))
}

/// The JSON object a POST read carries. A read's body is held to the size of
/// a command's payload, so whatever can be previewed can also be sent.
fn read_body(body: &Bytes) -> Result<Value, ApiErr> {
    if body.len() > crate::finance::commands::envelope::MAX_PAYLOAD_BYTES {
        return Err(ApiErr::invalid_field("body", "payload_too_large:max:65536"));
    }
    let value: Value =
        serde_json::from_slice(body).map_err(|_| ApiErr::invalid_field("body", "expected_json"))?;
    if !value.is_object() {
        return Err(ApiErr::invalid_field("body", "expected_object"));
    }
    Ok(value)
}

/// The CSV text of a chart import. It is far longer than an ordinary text
/// field, so it is read directly; the reader bounds its size.
fn csv_field(v: &Value) -> Result<String, ApiErr> {
    v.get("csv")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| ApiErr::invalid_field("csv", "expected_string"))
}

/// `setup/starter_chart` — what applying the country starter chart would do to
/// this workspace's chart, row by row. `country` (two letters) defaults to the
/// workspace's own; `replace_unused` previews the mode that also brings unused
/// accounts in line.
async fn read_starter_chart(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    wire::read_tx(state, headers, query, |r, tx| {
        Box::pin(async move {
            need_any(r, SETUP_READ)?;
            let spec = crate::finance::setup::starter_chart::StarterSpec {
                country: r.q_string("country")?,
                replace_unused: r.q_bool("replace_unused")?.unwrap_or(false),
            };
            Ok(crate::finance::setup::starter_chart::preview(tx, &spec).await?)
        })
    })
    .await
}

/// `setup.chart.apply_starter` — `{country?, replace_unused?}`.
async fn apply_starter_chart(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, starter_chart::OP_APPLY, |c| {
        Box::pin(async move {
            let spec = starter_chart::StarterSpec {
                country: c.opt_string("country")?,
                replace_unused: c.opt_bool("replace_unused")?.unwrap_or(false),
            };
            Ok(starter_chart::apply(c.registry, c.ctx, c.key(), spec).await?)
        })
    })
    .await
}

/// `accounts/preview_import` — `{csv}`: every row of a chart CSV with what
/// importing it would do (`create`, `update`, `unchanged` or `invalid`, with
/// the reason in words) and the digest to send back with the import. A read:
/// it writes nothing.
async fn preview_chart_import(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let csv = match read_body(&body).and_then(|v| csv_field(&v)) {
        Ok(csv) => csv,
        Err(e) => return e.into_response(),
    };
    wire::read_tx(state, headers, Map::new(), move |r, tx| {
        Box::pin(async move {
            need_any(r, SETUP_READ)?;
            Ok(import::preview(tx, &csv).await?)
        })
    })
    .await
}

/// `core.accounts.import_csv` — `{csv, preview_digest}`: import the file
/// exactly as previewed, or nothing.
async fn import_chart_csv(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, import::OP_IMPORT_CSV, |c| {
        Box::pin(async move {
            let csv = csv_field(c.payload)?;
            let preview_digest = c.string("preview_digest")?;
            Ok(import::import_csv(c.registry, c.ctx, c.key(), csv, preview_digest).await?)
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/reads/setup/starter_chart",
            get(read_starter_chart),
        )
        .route(
            "/api/v2/finance/commands/setup.chart.apply_starter",
            post(apply_starter_chart),
        )
        .route(
            "/api/v2/finance/reads/accounts/preview_import",
            post(preview_chart_import),
        )
        .route(
            "/api/v2/finance/commands/core.accounts.import_csv",
            post(import_chart_csv),
        )
}
