//! Reports on the wire (spec `.kiro/specs/suite-docs-email-reports/`, sections 9
//! to 11): their commands. The reads are in `reads.rs`, where the Copilot read
//! registry is generated from.

use std::collections::HashMap;

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use futures::future::BoxFuture;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use serde_json::{json, Map, Value};
use uuid::Uuid;

use crate::accounting::{canonical, service as statements, ReportRange};
use crate::api::v2::domains::reporting::{accounting_err, legacy_tenant};
use crate::api::v2::wire::{self, ApiErr, ParseEnum, ReadCtx};
use crate::db::routing;
use crate::errors::PersistenceError;
use crate::finance::authorization::{self, capability as cap};
use crate::finance::commands::envelope::MAX_PAYLOAD_BYTES;
use crate::finance::commands::error::CommandError;
use crate::finance::context::AccountingDate;
use crate::finance::documents_out::{self, pdf};
use crate::finance::reporting::budgets::{self, service as budget, Line};
use crate::finance::reporting::cash_flow::{self, CashClass, Period};
use crate::finance::reporting::export::{self, Heading, Report, ReportTable};
use crate::finance::reporting::sme::service as sme;
use crate::finance::reporting::sme::types::{AgingSpec, StatementSpec, TieOutSpec};
use crate::AppState;

/// The reads that answer with a file or take a body. The rest are in
/// `reads.rs`.
pub static READS: &[(&str, &str, &str)] = &[
    (
        "reporting",
        "export",
        "/api/v2/finance/reads/reporting/export",
    ),
    (
        "reporting",
        "preview_budget",
        "/api/v2/finance/reads/reporting/preview_budget",
    ),
    (
        "reporting",
        "preview_budget_import",
        "/api/v2/finance/reads/reporting/preview_budget_import",
    ),
];

impl ParseEnum for CashClass {
    fn parse_wire(s: &str) -> Option<Self> {
        CashClass::parse(s)
    }
}

/// `reporting.cash_flow.classify`.
async fn classify(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, cash_flow::OP_CLASSIFY, |c| {
        Box::pin(async move {
            let account = c.uuid("account_id")?;
            let class = c.parse_enum("cash_class")?;
            Ok(cash_flow::classify(c.registry, c.ctx, c.key(), account, class).await?)
        })
    })
    .await
}

/// `lines` as a budget takes them. The service bounds how many there are, so
/// that too many says so in the budget's own words.
fn budget_lines(v: &Value) -> Result<Vec<Line>, ApiErr> {
    let items = v
        .get("lines")
        .and_then(Value::as_array)
        .ok_or_else(|| ApiErr::invalid_field("lines", "expected_array"))?;
    items
        .iter()
        .take(budgets::MAX_ACCOUNTS + 1)
        .map(|line| {
            Ok(Line {
                account_id: wire::uuid_field(line, "account_id")?,
                amounts: wire::list_field(line, "amounts", wire::money_v)?,
            })
        })
        .collect::<Result<_, ApiErr>>()
        .map_err(|e| e.field("lines"))
}

/// `reporting.budget.create`.
async fn create_budget(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, budget::OP_CREATE, |c| {
        Box::pin(async move {
            let (name, year) = (c.string("name")?, c.uuid("fiscal_year_id")?);
            let lines = budget_lines(c.payload)?;
            Ok(budget::create(c.registry, c.ctx, c.key(), name, year, lines).await?)
        })
    })
    .await
}

/// `reporting.budget.revise`.
async fn revise_budget(State(state): State<AppState>, headers: HeaderMap, body: Bytes) -> Response {
    wire::command(state, headers, body, budget::OP_REVISE, |c| {
        Box::pin(async move {
            let (id, seen) = (c.uuid("budget_id")?, c.i64("expected_revision")?);
            let lines = budget_lines(c.payload)?;
            Ok(budget::revise(c.registry, c.ctx, c.key(), id, seen, lines).await?)
        })
    })
    .await
}

/// `reporting.budget.set_status`.
async fn set_budget_status(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    wire::command(state, headers, body, budget::OP_SET_STATUS, |c| {
        Box::pin(async move {
            let (id, seen) = (c.uuid("budget_id")?, c.i64("expected_revision")?);
            let status = c.string("status")?;
            Ok(budget::set_status(c.registry, c.ctx, c.key(), id, seen, status).await?)
        })
    })
    .await
}

fn read_body(body: &Bytes) -> Result<Value, ApiErr> {
    if body.len() > MAX_PAYLOAD_BYTES {
        return Err(ApiErr::invalid_field("body", "payload_too_large:max:65536"));
    }
    serde_json::from_slice(body).map_err(|_| ApiErr::invalid_field("body", "expected_json"))
}

/// `reporting/preview_budget` — `{fiscal_year_id, lines}`: the checks saving a
/// grid would make, and its totals. It writes nothing; a grid does not fit a
/// query string.
async fn preview_budget(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let asked = read_body(&body)
        .and_then(|v| Ok((wire::uuid_field(&v, "fiscal_year_id")?, budget_lines(&v)?)));
    let (year, lines) = match asked {
        Ok(asked) => asked,
        Err(refused) => return refused.into_response(),
    };
    wire::read_tx(state, headers, Map::new(), move |r, tx| {
        Box::pin(async move {
            documents_out::require(r.ctx, cap::REPORT_EXPORT)?;
            Ok(budget::preview(tx, r.entity(), year, lines).await?)
        })
    })
    .await
}

/// `reporting/preview_budget_import` — `{fiscal_year_id, csv}`: every row of a
/// budget file with what it would be, and the good ones as lines.
async fn preview_budget_import(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let asked = read_body(&body).and_then(|v| {
        let csv = v["csv"].as_str().map(str::to_string);
        let csv = csv.ok_or_else(|| ApiErr::invalid_field("csv", "expected_string"))?;
        Ok((wire::uuid_field(&v, "fiscal_year_id")?, csv))
    });
    let (year, csv) = match asked {
        Ok(asked) => asked,
        Err(refused) => return refused.into_response(),
    };
    wire::read_tx(state, headers, Map::new(), move |r, tx| {
        Box::pin(async move {
            documents_out::require(r.ctx, cap::REPORT_EXPORT)?;
            Ok(budget::preview_import(tx, r.entity(), year, &csv).await?)
        })
    })
    .await
}

impl ParseEnum for Report {
    fn parse_wire(s: &str) -> Option<Self> {
        Report::parse(s)
    }
}

#[derive(Clone, Copy)]
enum Format {
    Csv,
    Pdf,
}

impl ParseEnum for Format {
    fn parse_wire(s: &str) -> Option<Self> {
        match s {
            "csv" => Some(Format::Csv),
            "pdf" => Some(Format::Pdf),
            _ => None,
        }
    }
}

/// `reporting/export?report=&format=csv|pdf` and the report's own `start` and
/// `end`, or `as_of`, with `party_id` for a statement, or for a budget the
/// parameters `reporting/budget_vs_actual` takes. The whole report, not the
/// page on screen. It is a file for a person, so it is not among the reads the
/// copilot is offered.
async fn export_report(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<Map<String, Value>>,
) -> Response {
    match file(&state, &headers, &query).await {
        Ok(response) => response,
        Err(refused) => refused.into_response(),
    }
}

async fn file(
    state: &AppState,
    headers: &HeaderMap,
    query: &Map<String, Value>,
) -> Result<Response, ApiErr> {
    let (registry, ctx) = wire::resolve(state, headers).await?;
    let r = ReadCtx {
        registry: &registry,
        ctx: &ctx,
        query,
    };
    documents_out::require(r.ctx, cap::REPORT_EXPORT)?;
    let required = |field: &str| ApiErr::invalid_field(field, "required");
    let report: Report = r.q_enum("report")?.ok_or_else(|| required("report"))?;
    let format: Format = r.q_enum("format")?.ok_or_else(|| required("format"))?;
    let source = Source::from_query(&r, report)?;
    let pages = source.pages(&r, report).await?;
    let (names, about) = source.about(&r, report, &pages).await?;
    let table = report
        .table(&pages, &names)
        .ok_or_else(|| CommandError::forbidden("nothing_to_export"))?;
    if table.rows.len() > export::MAX_ROWS {
        return Err(too_large());
    }
    let (extension, content_type) = match format {
        Format::Csv => ("csv", "text/csv; charset=utf-8"),
        Format::Pdf => ("pdf", "application/pdf"),
    };
    let subject = about.subject.as_deref();
    let dates = source.dates(&pages).0;
    let name = export::file_name(report.title(), subject, &dates, extension);
    let bytes = render(format, about, table).await?;
    Ok((
        [
            (header::CONTENT_TYPE, content_type.to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{name}\""),
            ),
            (header::CACHE_CONTROL, "no-store".to_string()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        bytes,
    )
        .into_response())
}

fn too_large() -> ApiErr {
    CommandError::forbidden(format!("export_too_large:max:{}", export::MAX_ROWS)).into()
}

/// A long PDF takes a while to lay out, so it is not done on an async thread.
async fn render(format: Format, about: Heading, table: ReportTable) -> Result<Vec<u8>, ApiErr> {
    match format {
        Format::Csv => Ok(table.to_csv().into_bytes()),
        Format::Pdf => Ok(
            tokio::task::spawn_blocking(move || pdf::report(&about, &table))
                .await
                .map_err(|_| ApiErr::dependency("pdf_render"))??,
        ),
    }
}

/// What a report covers, as its own read takes it.
enum Source {
    Range {
        start: AccountingDate,
        end: AccountingDate,
        party: Option<Uuid>,
    },
    AsOf(AccountingDate),
    Budget {
        budget_id: Uuid,
        revision: Option<i64>,
        from: Option<i64>,
        to: Option<i64>,
    },
}

/// The largest page the paged reports give.
const PAGE: i64 = 200;

impl Source {
    fn from_query(r: &ReadCtx<'_>, report: Report) -> Result<Self, ApiErr> {
        let day = |field: &str| {
            r.q_date(field)?
                .ok_or_else(|| ApiErr::invalid_field(field, "required"))
        };
        let party = match report {
            Report::BalanceSheet | Report::ArAging | Report::ApAging | Report::ControlTieOut => {
                return Ok(Source::AsOf(day("as_of")?))
            }
            Report::CustomerStatement | Report::VendorStatement => Some(
                r.q_uuid("party_id")?
                    .ok_or_else(|| ApiErr::invalid_field("party_id", "required"))?,
            ),
            Report::BudgetVsActual => {
                return Ok(Source::Budget {
                    budget_id: r.q_uuid_req("budget_id")?,
                    revision: r.q_i64("revision")?,
                    from: r.q_i64("from_period")?,
                    to: r.q_i64("to_period")?,
                })
            }
            Report::IncomeStatement | Report::TrialBalance | Report::CashFlow => None,
        };
        let (start, end) = (day("start")?, day("end")?);
        if start.naive() > end.naive() {
            return Err(ApiErr::invalid_field("end", "before_start"));
        }
        Ok(Source::Range { start, end, party })
    }

    /// The dates in the file's name and in its heading.
    fn dates(&self, pages: &[Value]) -> (String, String) {
        let between = |start: &str, end: &str| {
            let words = format!("{} to {}", export::day(start), export::day(end));
            (format!("{start}_to_{end}"), words)
        };
        match self {
            Source::Range { start, end, .. } => between(&start.to_string(), &end.to_string()),
            Source::AsOf(at) => {
                let at = at.to_string();
                (format!("as-at_{at}"), format!("As at {}", export::day(&at)))
            }
            // The periods asked for, as the read turned them into days.
            Source::Budget { .. } => {
                let day = |key: &str| {
                    let of = pages.first().and_then(|p| p[key].as_str());
                    of.unwrap_or_default()
                };
                between(day("start"), day("end"))
            }
        }
    }

    /// Every page of the read behind the report. Later pages of an aging or a
    /// statement replay the first one's snapshot, so the file is one moment.
    async fn pages(&self, r: &ReadCtx<'_>, report: Report) -> Result<Vec<Value>, ApiErr> {
        let encode = |what: serde_json::Result<Value>| {
            what.map(|v| vec![v])
                .map_err(|_| ApiErr::dependency("report_encode"))
        };
        match *self {
            Source::Budget {
                budget_id,
                revision,
                from,
                to,
            } => {
                let entity = r.entity();
                let compared = in_snapshot(r, move |tx| {
                    Box::pin(async move {
                        let read =
                            budget::against_actual(tx, entity, budget_id, revision, from, to);
                        Ok(read.await?)
                    })
                });
                Ok(vec![compared.await?])
            }
            Source::AsOf(as_of) => match report {
                Report::ControlTieOut => {
                    let entity = r.entity();
                    let book = in_snapshot(r, move |tx| {
                        Box::pin(async move { Ok(cash_flow::primary_book(tx, entity).await?) })
                    })
                    .await?;
                    let spec = TieOutSpec {
                        as_of,
                        book_id: Some(book),
                        currency: None,
                    };
                    Ok(vec![sme::control_tie_out(r.registry, r.ctx, spec).await?])
                }
                Report::ArAging | Report::ApAging => {
                    let mut all = Pages::default();
                    while let Some(cursor) = all.upcoming()? {
                        let spec = AgingSpec {
                            as_of,
                            party_id: None,
                            book_id: None,
                            currency: None,
                            bucket_days: None,
                            limit: PAGE,
                            cursor,
                        };
                        let page = match report {
                            Report::ArAging => sme::ar_aging(r.registry, r.ctx, spec).await?,
                            _ => sme::ap_aging(r.registry, r.ctx, spec).await?,
                        };
                        let rows = page["rows"].as_array().map_or(0, Vec::len);
                        all.push(page, rows);
                    }
                    Ok(all.pages)
                }
                _ => {
                    let tenant = legacy_tenant(r.ctx);
                    let sheet =
                        statements::balance_sheet(r.registry, &tenant, Some(as_of.to_string()));
                    encode(serde_json::to_value(sheet.await.map_err(accounting_err)?))
                }
            },
            Source::Range {
                start,
                end,
                party: Some(party_id),
            } => {
                let mut all = Pages::default();
                while let Some(cursor) = all.upcoming()? {
                    let spec = StatementSpec {
                        party_id,
                        from: start,
                        to: end,
                        book_id: None,
                        currency: None,
                        limit: PAGE,
                        cursor,
                    };
                    let page = match report {
                        Report::VendorStatement => {
                            sme::vendor_statement(r.registry, r.ctx, spec).await?
                        }
                        _ => sme::customer_statement(r.registry, r.ctx, spec).await?,
                    };
                    let groups = page["statements"].as_array().into_iter().flatten();
                    let rows = groups
                        .map(|g| g["lines"].as_array().map_or(0, Vec::len))
                        .sum();
                    all.push(page, rows);
                }
                Ok(all.pages)
            }
            Source::Range {
                start,
                end,
                party: None,
            } => {
                let range = ReportRange {
                    start: Some(start.to_string()),
                    end: Some(end.to_string()),
                };
                let tenant = legacy_tenant(r.ctx);
                match report {
                    Report::CashFlow => {
                        let entity = r.entity();
                        let period = Period {
                            start: start.naive(),
                            end: end.naive(),
                        };
                        let flow = in_snapshot(r, move |tx| {
                            Box::pin(async move { Ok(cash_flow::read(tx, entity, period).await?) })
                        });
                        Ok(vec![flow.await?])
                    }
                    Report::TrialBalance => {
                        let trial = statements::trial_balance(r.registry, &tenant, &range);
                        encode(serde_json::to_value(trial.await.map_err(accounting_err)?))
                    }
                    _ => {
                        let income = statements::income_statement(r.registry, &tenant, &range);
                        encode(serde_json::to_value(income.await.map_err(accounting_err)?))
                    }
                }
            }
        }
    }

    /// The names of the parties on the report, and what stands above its table.
    async fn about(
        &self,
        r: &ReadCtx<'_>,
        report: Report,
        pages: &[Value],
    ) -> Result<(HashMap<String, String>, Heading), ApiErr> {
        let party = match self {
            Source::Range { party, .. } => party.map(|p| p.to_string()),
            Source::AsOf(_) | Source::Budget { .. } => None,
        };
        let mut wanted: Vec<String> = pages
            .iter()
            .flat_map(|p| p["rows"].as_array().into_iter().flatten())
            .filter_map(|row| row["party_id"].as_str().map(str::to_string))
            .chain(party.clone())
            .collect();
        wanted.sort_unstable();
        wanted.dedup();
        let entity = r.entity();
        let (names, workspace, currency, counted) = in_snapshot(r, move |tx| {
            Box::pin(async move {
                let storage = |e| ApiErr::from(CommandError::storage(e));
                let found = documents_out::rows(
                    tx,
                    "SELECT party_id, display_name FROM parties \
                      WHERE entity_id = $1::uuid \
                        AND party_id IN (SELECT jsonb_array_elements_text($2::jsonb)::uuid)",
                    vec![entity.to_string().into(), json!(wanted).to_string().into()],
                )
                .await
                .map_err(storage)?;
                let names: HashMap<String, String> = found
                    .iter()
                    .filter_map(|p| {
                        let name = documents_out::text(p, "display_name")?;
                        Some((p["party_id"].as_str()?.to_string(), name.to_string()))
                    })
                    .collect();
                let profile = documents_out::row(
                    tx,
                    "SELECT display_name, functional_currency FROM legal_entity_profile \
                      WHERE entity_id = $1::uuid",
                    vec![entity.to_string().into()],
                )
                .await
                .map_err(storage)?
                .unwrap_or_default();
                let text = |key| {
                    documents_out::text(&profile, key)
                        .unwrap_or_default()
                        .to_string()
                };
                let lane = canonical::scope(tx).await.map_err(storage)?;
                Ok((
                    names,
                    text("display_name"),
                    text("functional_currency"),
                    canonical::statement_basis(&lane),
                ))
            })
        })
        .await?;
        let basis = match report {
            Report::IncomeStatement | Report::BalanceSheet | Report::TrialBalance => {
                counted.to_string()
            }
            Report::CashFlow | Report::BudgetVsActual => {
                format!("By accounting date, in {currency}")
            }
            _ => "By accounting date, in the currency of each document".to_string(),
        };
        let now = chrono::Utc::now().format("%-d %b %Y, %H:%M UTC");
        let about = Heading {
            workspace,
            title: report.title().to_string(),
            subject: match self {
                Source::Budget { .. } => budget_subject(pages),
                _ => party.and_then(|p| names.get(&p).cloned()),
            },
            when: self.dates(pages).1,
            basis,
            generated: format!("Generated {now}"),
        };
        Ok((names, about))
    }
}

/// Which budget, and which revision of it.
fn budget_subject(pages: &[Value]) -> Option<String> {
    let page = pages.first()?;
    let (name, revision) = (page["name"].as_str()?, page["revision"].as_i64()?);
    Some(format!("{name}, revision {revision}"))
}

/// The pages of a paged report, up to the most rows a file holds.
#[derive(Default)]
struct Pages {
    pages: Vec<Value>,
    rows: usize,
}

impl Pages {
    /// The cursor of the page to read next (`None` for the first), or `None`
    /// when all are read.
    fn upcoming(&self) -> Result<Option<Option<String>>, ApiErr> {
        if self.rows > export::MAX_ROWS {
            return Err(too_large());
        }
        let Some(last) = self.pages.last() else {
            return Ok(Some(None));
        };
        let page = &last["page"];
        let cursor = page["next_cursor"].as_str().map(str::to_string);
        Ok(cursor.filter(|_| page["has_more"] == true).map(Some))
    }

    fn push(&mut self, page: Value, rows: usize) {
        self.rows += rows;
        self.pages.push(page);
    }
}

/// Run a read in its own read-only snapshot, as `wire::read_tx` does.
async fn in_snapshot<T, F>(r: &ReadCtx<'_>, f: F) -> Result<T, ApiErr>
where
    T: Send + 'static,
    F: for<'c> FnOnce(&'c DatabaseTransaction) -> BoxFuture<'c, Result<T, ApiErr>> + Send + 'static,
{
    let target = authorization::open_routing_target(r.registry, r.ctx.route())
        .await
        .map_err(ApiErr::from)?;
    let ctx = r.ctx.clone();
    routing::with_tenant_connection(r.registry, target, move |tx| {
        Box::pin(async move {
            tx.execute_unprepared("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .await
                .map_err(|e| ApiErr::from(PersistenceError::Storage(e.to_string())))?;
            authorization::verify_execution_binding(tx, &ctx)
                .await
                .map_err(ApiErr::from)?;
            f(tx).await
        })
    })
    .await
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v2/finance/commands/reporting.cash_flow.classify",
            post(classify),
        )
        .route(
            "/api/v2/finance/commands/reporting.budget.create",
            post(create_budget),
        )
        .route(
            "/api/v2/finance/commands/reporting.budget.revise",
            post(revise_budget),
        )
        .route(
            "/api/v2/finance/commands/reporting.budget.set_status",
            post(set_budget_status),
        )
        .route(
            "/api/v2/finance/reads/reporting/preview_budget",
            post(preview_budget),
        )
        .route(
            "/api/v2/finance/reads/reporting/preview_budget_import",
            post(preview_budget_import),
        )
        .route("/api/v2/finance/reads/reporting/export", get(export_report))
}
