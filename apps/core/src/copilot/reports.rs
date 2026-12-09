//! `app_reads`, `app_read` and `build_report`: the agent's way to see anything the
//! app's screens show, and to turn it into a table or a chart.
//!
//! `app_reads` lists the reads the app has (each one a REST read the UI calls),
//! `app_read` runs one with the caller's own authority and workspace, and
//! `build_report` runs one and shapes its rows into a table and an optional bar,
//! line or pie chart for the chat to draw. Nothing here writes. The numbers in a
//! chart are the read's own exact decimal strings, never recomputed or typed by
//! the model.

use rust_decimal::Decimal;
use serde_json::{json, Map, Value};

use crate::copilot::read_registry;
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;

/// Most reads `app_reads` names in one answer.
const MAX_LISTED: usize = 60;
/// Chart bounds: points per series, series, and the labels' length.
const MAX_POINTS: usize = 60;
const MAX_SERIES: usize = 4;
const MAX_LABEL_CHARS: usize = 40;
/// Table bounds.
const MAX_ROWS: usize = 40;
const MAX_COLUMNS: usize = 8;
const MAX_CELL_CHARS: usize = 120;
/// Keys a read commonly keeps its rows under, in the order tried.
const ROW_KEYS: &[&str] = &[
    "items", "rows", "objects", "data", "lines", "accounts", "results",
];

/// Why a report could not be built, in words for the model.
#[derive(Debug, PartialEq, Eq)]
pub enum ReportError {
    Invalid(String),
    Failed(String),
}

fn invalid(reason: impl Into<String>) -> ReportError {
    ReportError::Invalid(reason.into())
}

// ------------------------------------------------------------------ app_reads

/// The reads whose name contains every word of `query`, with their parameters;
/// with no query, how many reads each area has, so the model asks for one area.
pub fn list_reads(query: Option<&str>) -> Value {
    let words: Vec<String> = query
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .collect();
    let all = read_registry::catalog();
    if words.is_empty() {
        let mut areas: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
        for read in all {
            let area = read.name.split('.').next().unwrap_or(read.name);
            *areas.entry(area).or_default() += 1;
        }
        return json!({
            "read_count": all.len(),
            "areas": areas,
            "how_to": "Call app_reads again with words such as \"trial balance\" or an area name to see the reads and their parameters, then run one with app_read.",
        });
    }
    let matching: Vec<&read_registry::ReadSpec> = all
        .iter()
        .filter(|read| {
            let name = read.name.replace(['.', '_'], " ").to_ascii_lowercase();
            words.iter().all(|word| name.contains(word.as_str()))
        })
        .collect();
    let shown: Vec<Value> = matching
        .iter()
        .take(MAX_LISTED)
        .map(|read| {
            json!({
                "read": read.name,
                "params": read
                    .params
                    .iter()
                    .filter(|p| !read_registry::FIXED_PARAMS.iter().any(|(name, _)| *name == p.name))
                    .map(|p| describe_param(read.name, p))
                    .collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "matches": matching.len(),
        "reads": shown,
        "note": if matching.len() > MAX_LISTED { "Only the first reads are listed; add words to narrow it." } else { "" },
    })
}

/// What a caller must know to send one parameter: the fields inside a `spec`
/// and the words an `enum` takes.
fn describe_param(read: &str, param: &read_registry::ReadParam) -> Value {
    let mut out = json!({
        "name": param.name, "type": param.kind, "required": param.required,
    });
    let fields = read_registry::fields_of(read, param.name);
    if !fields.is_empty() {
        out["type"] = json!("object");
        out["fields"] = fields
            .iter()
            .map(|f| {
                let mut field = json!({
                    // A page size is filled in when it is left out.
                    "name": f.name, "type": f.kind, "required": f.required && f.name != "limit",
                });
                if !f.values.is_empty() {
                    field["values"] = json!(f.values);
                }
                field
            })
            .collect();
    }
    let values = read_registry::values_of(read, param.name);
    if !values.is_empty() {
        out["values"] = json!(values);
    }
    if let Some(note) = read_registry::note_of(read, param.name) {
        out["note"] = json!(note);
    }
    out
}

// ------------------------------------------------------------------- app_read

/// The query a read takes: the model's `params` object, nothing else.
pub fn params_of(args: &Value) -> Result<Map<String, Value>, ReportError> {
    match args.get("params") {
        None | Some(Value::Null) => Ok(Map::new()),
        Some(Value::Object(map)) => Ok(map.clone()),
        Some(_) => Err(invalid("params must be an object")),
    }
}

/// Run one read as the caller.
pub async fn run_read(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    args: &Value,
) -> Result<(String, Value), ReportError> {
    let name = args
        .get("read")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| invalid("read is required (see app_reads)"))?
        .to_string();
    let params = params_of(args)?;
    // The app ignores a parameter a read does not take, so a mistyped filter would
    // quietly return everything: say which ones were not used.
    let ignored = read_registry::unknown_params(&name, &params);
    let mut result = read_registry::run(registry, ctx, &name, params)
        .await
        .map_err(|failure| ReportError::Failed(format!("{}: {}", failure.code, failure.reason)))?;
    if !ignored.is_empty() {
        if let Some(object) = result.as_object_mut() {
            object.insert("ignored_params".into(), json!(ignored));
        }
    }
    Ok((name, result))
}

// --------------------------------------------------------------- build_report

/// The rows of a read's answer: the named path, else the first list of objects
/// among the usual keys, else any list of objects.
pub fn extract_rows(result: &Value, path: Option<&str>) -> Option<Vec<Map<String, Value>>> {
    let rows_at = |value: &Value| -> Option<Vec<Map<String, Value>>> {
        let list = value.as_array()?;
        let rows: Vec<Map<String, Value>> = list
            .iter()
            .filter_map(|row| row.as_object().cloned())
            .collect();
        (!rows.is_empty() && rows.len() == list.len()).then_some(rows)
    };
    if let Some(path) = path.map(str::trim).filter(|p| !p.is_empty()) {
        let mut node = result;
        for part in path.split('.') {
            node = node.get(part)?;
        }
        return rows_at(node);
    }
    if let Some(rows) = rows_at(result) {
        return Some(rows);
    }
    // Down through up to three levels (reads wrap their answer: `{data: {items: [...]}}`).
    let mut level = vec![result];
    for _ in 0..3 {
        let mut next = Vec::new();
        for node in &level {
            let Some(object) = node.as_object() else {
                continue;
            };
            for key in ROW_KEYS {
                if let Some(rows) = object.get(*key).and_then(rows_at) {
                    return Some(rows);
                }
            }
            for value in object.values() {
                if let Some(rows) = rows_at(value) {
                    return Some(rows);
                }
                next.push(value);
            }
        }
        level = next;
    }
    None
}

/// How a cell reads: text as it is, numbers and booleans as written, anything
/// nested as nothing (a table cell is one plain value).
fn cell(value: &Value) -> String {
    let text = match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    };
    if text.chars().count() > MAX_CELL_CHARS {
        let kept: String = text.chars().take(MAX_CELL_CHARS - 1).collect();
        format!("{kept}…")
    } else {
        text
    }
}

fn is_scalar(value: &Value) -> bool {
    matches!(value, Value::String(_) | Value::Number(_) | Value::Bool(_))
}

/// A column of record ids (`id`, `party_id`, ...): a person reading a table does
/// not want them, and they are still there when named in `columns`.
fn is_id_column(rows: &[Map<String, Value>], key: &str) -> bool {
    (key == "id" || key.ends_with("_id"))
        && rows
            .iter()
            .filter_map(|row| row.get(key))
            .filter_map(Value::as_str)
            .all(|text| uuid::Uuid::parse_str(text).is_ok())
        && rows
            .iter()
            .any(|row| row.get(key).is_some_and(Value::is_string))
}

/// The columns to show: the named ones that exist, else the scalar keys of the
/// first row in order, up to [`MAX_COLUMNS`].
fn pick_columns(rows: &[Map<String, Value>], wanted: &[String]) -> Vec<String> {
    if !wanted.is_empty() {
        return wanted
            .iter()
            .filter(|c| rows.iter().any(|row| row.contains_key(c.as_str())))
            .take(MAX_COLUMNS)
            .cloned()
            .collect();
    }
    let mut columns: Vec<String> = Vec::new();
    for row in rows.iter().take(5) {
        for (key, value) in row {
            if is_scalar(value) && !columns.contains(key) && !is_id_column(rows, key) {
                columns.push(key.clone());
            }
        }
    }
    columns.truncate(MAX_COLUMNS);
    columns
}

/// A value that is an exact decimal, as the string a chart plots.
fn decimal_of(value: &Value) -> Option<String> {
    let text = match value {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) if n.is_i64() || n.is_u64() => n.to_string(),
        _ => return None,
    };
    Decimal::from_str_exact(&text).ok()?;
    Some(text)
}

fn numeric_columns(rows: &[Map<String, Value>], columns: &[String], skip: &str) -> Vec<String> {
    columns
        .iter()
        .filter(|c| c.as_str() != skip)
        .filter(|c| {
            rows.iter()
                .filter_map(|row| row.get(c.as_str()))
                .filter(|v| !v.is_null())
                .all(|v| decimal_of(v).is_some())
                && rows
                    .iter()
                    .any(|row| row.get(c.as_str()).is_some_and(|v| decimal_of(v).is_some()))
        })
        .cloned()
        .collect()
}

/// What `build_report` asks for, read from the model's arguments.
#[derive(Debug, Default)]
pub struct ReportSpec {
    pub title: Option<String>,
    /// `bar`, `line`, `pie`, or none for a table only.
    pub kind: Option<String>,
    pub rows_path: Option<String>,
    pub columns: Vec<String>,
    pub x: Option<String>,
    pub y: Vec<String>,
}

fn strings(args: &Value, key: &str) -> Result<Vec<String>, ReportError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty() && s.len() <= 80)
                    .ok_or_else(|| invalid(format!("{key} must be a list of column names")))
            })
            .collect(),
        Some(_) => Err(invalid(format!("{key} must be a list of column names"))),
    }
}

fn opt_string(args: &Value, key: &str, max: usize) -> Result<Option<String>, ReportError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let s = s.trim();
            if s.chars().any(char::is_control) || s.chars().count() > max {
                return Err(invalid(format!("{key} is not valid")));
            }
            Ok((!s.is_empty()).then(|| s.to_string()))
        }
        Some(_) => Err(invalid(format!("{key} must be text"))),
    }
}

/// The report the model asked for, checked.
pub fn spec_of(args: &Value) -> Result<ReportSpec, ReportError> {
    let kind = opt_string(args, "chart", 10)?.map(|k| k.to_ascii_lowercase());
    if let Some(kind) = &kind {
        if !matches!(kind.as_str(), "bar" | "line" | "pie") {
            return Err(invalid("chart must be bar, line or pie"));
        }
    }
    Ok(ReportSpec {
        title: opt_string(args, "title", 120)?,
        kind,
        rows_path: opt_string(args, "rows_path", 120)?,
        columns: strings(args, "columns")?,
        x: opt_string(args, "x", 80)?,
        y: strings(args, "y")?,
    })
}

/// Shape a read's answer into the report the chat draws: `{source, title,
/// row_count, table, chart?}`. Pure: the same answer and spec give the same report.
pub fn shape(source: &str, result: &Value, spec: &ReportSpec) -> Result<Value, ReportError> {
    let rows = extract_rows(result, spec.rows_path.as_deref()).ok_or_else(|| {
        invalid("the read has no list of rows to report on; pick another read or give rows_path")
    })?;
    let columns = pick_columns(&rows, &spec.columns);
    if columns.is_empty() {
        return Err(invalid("the rows have no plain columns to show"));
    }
    let row_count = rows.len();
    let table_rows: Vec<Vec<String>> = rows
        .iter()
        .take(MAX_ROWS)
        .map(|row| {
            columns
                .iter()
                .map(|c| row.get(c).map(cell).unwrap_or_default())
                .collect()
        })
        .collect();
    let currency = result
        .get("currency")
        .or_else(|| result.pointer("/data/currency"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let mut report = json!({
        "source": source,
        "title": spec.title.clone().unwrap_or_else(|| source.to_string()),
        "row_count": row_count,
        "table": {"columns": columns, "rows": table_rows},
    });
    if row_count > MAX_ROWS {
        report["table_truncated"] = json!(true);
    }
    if let Some(kind) = &spec.kind {
        let x = match &spec.x {
            Some(x) if columns.contains(x) => x.clone(),
            Some(_) => return Err(invalid("x is not one of the report's columns")),
            None => columns[0].clone(),
        };
        let y: Vec<String> = if spec.y.is_empty() {
            numeric_columns(&rows, &columns, &x)
        } else {
            for name in &spec.y {
                if !numeric_columns(&rows, std::slice::from_ref(name), &x).contains(name) {
                    return Err(invalid(format!("{name} is not a numeric column")));
                }
            }
            spec.y.clone()
        };
        let y: Vec<String> = y
            .into_iter()
            .take(if kind == "pie" { 1 } else { MAX_SERIES })
            .collect();
        if y.is_empty() {
            return Err(invalid(
                "no numeric column to chart; name the columns to plot in y",
            ));
        }
        let points: Vec<&Map<String, Value>> = rows.iter().take(MAX_POINTS).collect();
        let labels: Vec<String> = points
            .iter()
            .map(|row| {
                let label = row.get(&x).map(cell).unwrap_or_default();
                if label.chars().count() > MAX_LABEL_CHARS {
                    let kept: String = label.chars().take(MAX_LABEL_CHARS - 1).collect();
                    format!("{kept}…")
                } else {
                    label
                }
            })
            .collect();
        let series: Vec<Value> = y
            .iter()
            .map(|name| {
                json!({
                    "name": name,
                    "values": points
                        .iter()
                        .map(|row| row.get(name).and_then(decimal_of).unwrap_or_else(|| "0".to_string()))
                        .collect::<Vec<_>>(),
                })
            })
            .collect();
        report["chart"] = json!({
            "kind": kind,
            "labels": labels,
            "series": series,
            "currency": currency,
        });
        if row_count > MAX_POINTS {
            report["chart_truncated"] = json!(true);
        }
    }
    Ok(report)
}

/// Run a read and shape it: the whole of `build_report`.
pub async fn build(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    args: &Value,
) -> Result<Value, ReportError> {
    let spec = spec_of(args)?;
    let (source, result) = run_read(registry, ctx, args).await?;
    shape(&source, &result, &spec)
}

/// The part of a tool result the chat draws, for the run event: only a
/// `build_report` result that carries a table or a chart.
pub fn view_of(tool: &str, result: &Value) -> Option<Value> {
    (tool == "build_report" && (result.get("chart").is_some() || result.get("table").is_some()))
        .then(|| result.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn income() -> Value {
        json!({
            "currency": "INR",
            "items": [
                {"month": "Jan", "revenue": "1200.0000", "cost": "800.0000", "note": null},
                {"month": "Feb", "revenue": "900.5000", "cost": "700.0000", "note": null},
                {"month": "Mar", "revenue": "-50.2500", "cost": "10", "note": null}
            ]
        })
    }

    #[test]
    fn rows_are_found_under_a_path_a_usual_key_or_one_level_down() {
        let rows = extract_rows(&income(), None).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(extract_rows(&income(), Some("items")).unwrap().len(), 3);
        let wrapped = json!({"data": {"report": {"lines": [{"a": "1"}, {"a": "2"}]}}});
        assert_eq!(extract_rows(&wrapped, None).unwrap().len(), 2);
        assert_eq!(extract_rows(&json!([{"a": 1}]), None).unwrap().len(), 1);
        assert!(extract_rows(&json!({"total": "5"}), None).is_none());
        // A list that mixes rows with scalars is not a table.
        assert!(extract_rows(&json!({"items": [{"a": 1}, 3]}), None).is_none());
        assert!(extract_rows(&income(), Some("nope")).is_none());
        assert!(extract_rows(&income(), Some("items.0")).is_none());
    }

    #[test]
    fn a_table_keeps_plain_columns_and_caps_rows_and_cells() {
        let report = shape("reporting.income", &income(), &ReportSpec::default()).unwrap();
        assert_eq!(report["source"], "reporting.income");
        assert_eq!(report["title"], "reporting.income");
        assert_eq!(report["row_count"], 3);
        assert!(report.get("chart").is_none());
        // `note` is null in every row, so it is not a column.
        assert_eq!(
            report["table"]["columns"],
            json!(["month", "revenue", "cost"])
        );
        assert_eq!(report["table"]["rows"][2], json!(["Mar", "-50.2500", "10"]));
        let many = json!({"rows": (0..100).map(|i| json!({"n": i.to_string(), "t": "x".repeat(300)})).collect::<Vec<_>>()});
        let big = shape("r", &many, &ReportSpec::default()).unwrap();
        assert_eq!(big["table"]["rows"].as_array().unwrap().len(), MAX_ROWS);
        assert_eq!(big["table_truncated"], true);
        assert!(big["table"]["rows"][0][1].as_str().unwrap().chars().count() <= MAX_CELL_CHARS);
    }

    #[test]
    fn id_columns_are_left_out_unless_named() {
        let rows = json!({"items": [
            {"id": "606df114-5fa2-5a8f-b9e2-f3e0f30c3777", "name": "Cash", "party_id": "36cd4cb3-c0de-521f-8e69-14c66d7d213d", "ref_id": "R-1"},
            {"id": "36cd4cb3-c0de-521f-8e69-14c66d7d213d", "name": "Bank", "party_id": null, "ref_id": "R-2"}
        ]});
        let shown = shape("r", &rows, &ReportSpec::default()).unwrap();
        // `ref_id` holds readable references, not uuids, so it stays.
        assert_eq!(shown["table"]["columns"], json!(["name", "ref_id"]));
        let named = spec_of(&json!({"columns": ["id", "name"]})).unwrap();
        let shown = shape("r", &rows, &named).unwrap();
        assert_eq!(shown["table"]["columns"], json!(["id", "name"]));
    }

    #[test]
    fn a_chart_plots_the_reads_own_decimal_strings() {
        let spec = spec_of(
            &json!({"chart": "bar", "title": "Revenue", "x": "month", "y": ["revenue", "cost"]}),
        )
        .unwrap();
        let report = shape("reporting.income", &income(), &spec).unwrap();
        assert_eq!(report["title"], "Revenue");
        let chart = &report["chart"];
        assert_eq!(chart["kind"], "bar");
        assert_eq!(chart["currency"], "INR");
        assert_eq!(chart["labels"], json!(["Jan", "Feb", "Mar"]));
        assert_eq!(chart["series"][0]["name"], "revenue");
        assert_eq!(
            chart["series"][0]["values"],
            json!(["1200.0000", "900.5000", "-50.2500"])
        );
        assert_eq!(
            chart["series"][1]["values"],
            json!(["800.0000", "700.0000", "10"])
        );
    }

    #[test]
    fn a_chart_defaults_to_the_first_column_and_every_numeric_one() {
        let spec = spec_of(&json!({"chart": "line"})).unwrap();
        let report = shape("r", &income(), &spec).unwrap();
        let names: Vec<&str> = report["chart"]["series"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["revenue", "cost"]);
        let pie = shape("r", &income(), &spec_of(&json!({"chart": "pie"})).unwrap()).unwrap();
        assert_eq!(pie["chart"]["series"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_chart_is_bounded_in_points_and_series() {
        let rows: Vec<Value> = (0..100)
            .map(
                |i| json!({"k": format!("p{i}"), "a": "1", "b": "2", "c": "3", "d": "4", "e": "5"}),
            )
            .collect();
        let report = shape(
            "r",
            &json!({"items": rows}),
            &spec_of(&json!({"chart": "bar"})).unwrap(),
        )
        .unwrap();
        assert_eq!(
            report["chart"]["labels"].as_array().unwrap().len(),
            MAX_POINTS
        );
        assert_eq!(
            report["chart"]["series"].as_array().unwrap().len(),
            MAX_SERIES
        );
        assert_eq!(report["chart_truncated"], true);
    }

    #[test]
    fn a_bad_request_is_refused_in_words() {
        for args in [
            json!({"chart": "scatter"}),
            json!({"chart": 3}),
            json!({"columns": "a"}),
            json!({"columns": [1]}),
            json!({"title": "bad\u{7}"}),
            json!({"title": "t".repeat(121)}),
        ] {
            assert!(spec_of(&args).is_err(), "{args}");
        }
        let chart = |args: Value| shape("r", &income(), &spec_of(&args).unwrap());
        assert!(chart(json!({"chart": "bar", "x": "nope"})).is_err());
        assert!(chart(json!({"chart": "bar", "y": ["month"]})).is_err());
        assert!(chart(json!({"chart": "bar", "y": ["missing"]})).is_err());
        let text_only = json!({"items": [{"a": "x"}, {"a": "y"}]});
        assert!(shape("r", &text_only, &spec_of(&json!({"chart": "bar"})).unwrap()).is_err());
        assert!(shape("r", &json!({"total": 3}), &ReportSpec::default()).is_err());
    }

    #[test]
    fn money_never_goes_through_a_float() {
        let rows =
            json!({"items": [{"k": "a", "v": "0.1"}, {"k": "b", "v": "0.2"}, {"k": "c", "v": 7}]});
        let report = shape("r", &rows, &spec_of(&json!({"chart": "bar"})).unwrap()).unwrap();
        assert_eq!(
            report["chart"]["series"][0]["values"],
            json!(["0.1", "0.2", "7"])
        );
        // A float is not an exact decimal and is not plotted.
        assert!(decimal_of(&json!(0.5)).is_none());
        assert!(decimal_of(&json!("1e3")).is_none());
        assert!(decimal_of(&json!("abc")).is_none());
        assert_eq!(decimal_of(&json!(" 12.50 ")).as_deref(), Some("12.50"));
    }

    #[test]
    fn only_a_report_result_is_drawn_by_the_chat() {
        let report = shape("r", &income(), &spec_of(&json!({"chart": "bar"})).unwrap()).unwrap();
        assert_eq!(view_of("build_report", &report), Some(report.clone()));
        assert_eq!(view_of("app_read", &report), None);
        assert_eq!(view_of("build_report", &json!({"error": "x"})), None);
    }

    #[test]
    fn the_read_catalog_lists_areas_then_matches() {
        let overview = list_reads(None);
        assert!(overview["read_count"].as_u64().unwrap() > 0);
        assert!(overview["areas"].as_object().is_some());
        let none = list_reads(Some("zzzz nothing"));
        assert_eq!(none["matches"], 0);
        let first = read_registry::catalog().first().expect("a read").name;
        let word = first.split('.').next().unwrap();
        assert!(list_reads(Some(word))["matches"].as_u64().unwrap() >= 1);
    }

    #[test]
    fn params_are_an_object_or_nothing() {
        assert!(params_of(&json!({"read": "a.b"})).unwrap().is_empty());
        assert_eq!(
            params_of(&json!({"params": {"limit": 5}})).unwrap().len(),
            1
        );
        assert!(params_of(&json!({"params": [1]})).is_err());
    }
}
