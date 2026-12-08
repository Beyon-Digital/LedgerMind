//! Read registry: every `GET /api/v2/finance/reads/<domain>/<name>` the UI
//! uses, callable by the Copilot agent and MCP without HTTP.
//!
//! The reads themselves are generated (`read_registry_generated.rs`, built by
//! `scripts/gen-copilot-reads.py` from `api/v2/domains/*.rs` and
//! `api/v2/suite/reads.rs`): each handler's closure body is lifted verbatim, so a
//! registry read runs the same code, the same capability checks and the same
//! `REPEATABLE READ, READ ONLY` binding-verified transaction as the REST route.
//! This file is the hand-written glue: the public catalog, the denylist, query
//! normalisation for model-supplied arguments, and [`run`], which mirrors
//! `wire::read` / `wire::read_tx_inner`.
//!
//! `run` takes an already-resolved [`ResolvedExecutionContext`]; resolving it
//! (tenant + entity/book selection + capabilities) stays with the caller, exactly
//! as `wire::resolve` does for HTTP, so a registry call can never see more than
//! the acting principal could over REST.

use std::sync::OnceLock;

use sea_orm::{ConnectionTrait, DatabaseTransaction, TransactionTrait};
use serde_json::{json, Map, Value};

use crate::api::v2::wire::{ApiErr, ReadCtx};
use crate::db::routing::{self, Target};
use crate::db::DbRegistry;
use crate::finance::authorization::{self, ResolvedExecutionContext};

#[path = "read_registry_generated.rs"]
mod generated;

// Reads whose shape the generator cannot lift (hand-wired).
#[path = "read_registry_extra.rs"]
mod extra;

/// One query parameter a read accepts.
///
/// `kind` is one of `uuid | string | int | bool | date | datetime | enum | json |
/// spec | list` (see [`KNOWN_KINDS`]). `json`/`spec` take an object (a JSON
/// object, or a JSON string holding one); `list` takes an array or a
/// comma-separated string; `enum` is a wire variant name (its words are in
/// [`values_of`]); `spec` is an object (its fields are in [`fields_of`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadParam {
    pub name: &'static str,
    pub kind: &'static str,
    pub required: bool,
}

/// One field of a `spec` parameter, as the server's decoder reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadField {
    pub name: &'static str,
    pub kind: &'static str,
    pub required: bool,
    /// The accepted words of an `enum` field.
    pub values: &'static [&'static str],
}

/// The page size sent when a read's `spec` needs one and the caller gave none.
pub const DEFAULT_PAGE: i64 = 50;

/// Inputs the caller never chooses, with the value always sent. Reads run in a
/// read-only transaction, so a row lock would only fail.
pub const FIXED_PARAMS: &[(&str, &str)] = &[("for_update", "false")];

/// What a bare type does not say about an input: `(read, param, what to send)`.
const NOTES: &[(&str, &str, &str)] = &[
    ("tax.report", "start", "a date, YYYY-MM-DD"),
    ("tax.gst-draft", "period", "a month, YYYY-MM"),
    (
        "tax.catalog",
        "entity_kind",
        "PERSONAL, SOLE_PROPRIETOR, COMPANY, PARTNERSHIP or NONPROFIT",
    ),
    (
        "payables.list_duplicate_candidates",
        "declared_total",
        "an exact decimal as text, e.g. \"1180.0000\"",
    ),
    (
        "temporal.lineage_drilldown",
        "spec",
        "send exactly one of journal_id, line_id, or manifest_id with account_id",
    ),
    (
        "evidence.extraction_status",
        "job_id",
        "send job_id or evidence_id",
    ),
    ("commercial.status_totals", "kind", "required"),
    ("tax.report", "end", "a date, YYYY-MM-DD"),
    (
        "commercial.preview_party_import",
        "rows",
        "an array of rows, each {row (line number from 1), name, email, phone, \
         roles ([\"CUSTOMER\"] and/or [\"VENDOR\"]), tax_country, tax_type, tax_number, \
         address_city, address_region, address_postal_code, address_country, \
         payment_terms, credit_limit, default_currency, tax_treatment, notes}",
    ),
];

/// The note on `read`'s parameter `param`, if it has one.
pub fn note_of(read: &str, param: &str) -> Option<&'static str> {
    NOTES
        .iter()
        .find(|(r, p, _)| *r == read && *p == param)
        .map(|(_, _, note)| *note)
}

/// The fields of `read`'s `spec` parameter `param`.
pub fn fields_of(read: &str, param: &str) -> &'static [ReadField] {
    generated::SPEC_FIELDS
        .iter()
        .find(|(r, p, _)| *r == read && *p == param)
        .map_or(&[], |(_, _, fields)| fields)
}

/// The accepted words of `read`'s `enum` parameter `param`.
pub fn values_of(read: &str, param: &str) -> &'static [&'static str] {
    generated::ENUM_VALUES
        .iter()
        .find(|(r, p, _)| *r == read && *p == param)
        .map_or(&[], |(_, _, values)| values)
}

/// Fill in what a caller may leave out of a `spec`, before it is decoded:
/// fields written beside the parameter instead of inside it are moved in, a
/// missing page size takes [`DEFAULT_PAGE`], and a number or bool sent as text
/// is read as one.
fn complete_specs(read: &ReadSpec, mut query: Map<String, Value>) -> Map<String, Value> {
    for (name, value) in FIXED_PARAMS {
        if read.params.iter().any(|p| p.name == *name) {
            query.insert((*name).to_string(), Value::from(*value));
        }
    }
    for param in read.params.iter().filter(|p| p.kind == "spec") {
        let fields = fields_of(read.name, param.name);
        if fields.is_empty() {
            continue;
        }
        let mut object = match query.remove(param.name) {
            Some(Value::Object(object)) => object,
            Some(Value::String(text)) => match serde_json::from_str(&text) {
                Ok(Value::Object(object)) => object,
                _ => {
                    query.insert(param.name.to_string(), Value::String(text));
                    continue;
                }
            },
            Some(Value::Null) | None => Map::new(),
            Some(other) => {
                query.insert(param.name.to_string(), other);
                continue;
            }
        };
        for field in fields {
            if !read.params.iter().any(|p| p.name == field.name) {
                if let Some(value) = query.remove(field.name) {
                    object.entry(field.name).or_insert(value);
                }
            }
            if let Some(Value::String(text)) = object.get(field.name) {
                let typed = match field.kind {
                    "int" => text.trim().parse::<i64>().ok().map(Value::from),
                    "bool" => text.trim().parse::<bool>().ok().map(Value::from),
                    _ => None,
                };
                if let Some(typed) = typed {
                    object.insert(field.name.to_string(), typed);
                }
            }
            if field.name == "limit" && object.get("limit").is_none_or(Value::is_null) {
                object.insert("limit".to_string(), Value::from(DEFAULT_PAGE));
            }
        }
        // An optional `spec` the caller did not give stays absent.
        if param.required || !object.is_empty() {
            query.insert(param.name.to_string(), Value::Object(object));
        }
    }
    query
}

/// One registry read: `name` is `"<domain>.<name>"` (the REST path tail).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadSpec {
    pub name: &'static str,
    pub params: &'static [ReadParam],
}

/// A failed registry read. `code` is the REST error code (`INVALID_REQUEST`,
/// `FORBIDDEN`, `RESOURCE_NOT_FOUND`, ...) or `unknown_read`; `reason` is a short
/// plain message (`"<field>: <reason> (<next action>)"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadFailure {
    pub code: String,
    pub reason: String,
}

impl std::fmt::Display for ReadFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.reason)
    }
}

impl std::error::Error for ReadFailure {}

/// Every parameter kind the generator can emit.
pub const KNOWN_KINDS: &[&str] = &[
    "uuid", "string", "int", "bool", "date", "datetime", "enum", "json", "spec", "list",
];

/// Reads a model must never get, by exact name, with the reason. Reviewed
/// against every row type and service the read returns; when the generator adds
/// a read, review it here (the tests fail if an entry goes stale).
const DENIED: &[(&str, &str)] = &[
    (
        "integrations.get_connection_by_key",
        "ConnectionRow carries webhook_secret and webhook_verifier",
    ),
    (
        "commercial.get_by_label",
        "BeneficiaryDetail carries secret_ref (the bank-detail vault reference) and account_display",
    ),
    (
        "commercial.list_beneficiaries",
        "beneficiary bank account details (label, account_display) are the vault's public face",
    ),
    (
        "banking.get_import",
        "BankImportRow carries content_bytes, the raw statement document",
    ),
    (
        "integrations.get_artifact",
        "RenderArtifact carries body, the rendered document bytes",
    ),
    (
        "integrations.get_artifact_by_identity",
        "RenderArtifact carries body, the rendered document bytes",
    ),
    (
        "evidence.inbound_email",
        "returns the workspace's inbound-email address, which embeds its routing token",
    ),
    (
        "jobs.report_ambiguous",
        "writes lease-fenced job state; not a read despite its GET route",
    ),
    (
        "copilot.preview_record",
        "internal tool-preview plumbing; leaks its tool name (Box::leak) on every call",
    ),
    (
        "copilot.preview_confirm_match",
        "internal tool-preview plumbing; leaks its tool name (Box::leak) on every call",
    ),
    (
        "copilot.preview_correct_document",
        "internal tool-preview plumbing; leaks its tool name (Box::leak) on every call",
    ),
    (
        "copilot.statement",
        "internal tool plumbing; leaks its tool name (Box::leak) on every call",
    ),
];

/// Safety net for reads the generator adds later: a name containing any of these
/// is denied until someone reviews it and either renames the intent or removes
/// the fragment match with a reason.
const DENIED_FRAGMENTS: &[&str] = &[
    "secret",
    "token",
    "credential",
    "password",
    "passwd",
    "api_key",
    "apikey",
    "signing_key",
    "private_key",
    "webhook",
    "invite",
    "oauth",
    "inbound_email",
    "bank_detail",
    "content_bytes",
    "raw_bytes",
];

fn is_denied(name: &str) -> bool {
    DENIED.iter().any(|(n, _)| *n == name) || DENIED_FRAGMENTS.iter().any(|f| name.contains(f))
}

/// Every read the agent may call (the generated table plus the hand-wired
/// reads, minus the denylist), sorted by name.
pub fn catalog() -> &'static [ReadSpec] {
    static CATALOG: OnceLock<Vec<ReadSpec>> = OnceLock::new();
    CATALOG
        .get_or_init(|| {
            let mut all: Vec<ReadSpec> = generated::READS
                .iter()
                .chain(extra::READS.iter())
                .filter(|s| !is_denied(s.name))
                .copied()
                .collect();
            all.sort_by(|a, b| a.name.cmp(b.name));
            all
        })
        .as_slice()
}

/// The catalog entry for `name`, or `None` when it is unknown or denied.
pub fn find(name: &str) -> Option<&'static ReadSpec> {
    catalog().iter().find(|s| s.name == name)
}

/// Parameter names in `query` that `name` does not read. REST ignores them
/// silently (so a typo'd filter returns an unfiltered page); callers that want
/// to tell the model can check this before [`run`].
pub fn unknown_params(name: &str, query: &Map<String, Value>) -> Vec<String> {
    match find(name) {
        None => Vec::new(),
        Some(spec) => query
            .keys()
            .filter(|k| !spec.params.iter().any(|p| p.name == k.as_str()))
            .cloned()
            .collect(),
    }
}

/// Run one read as the already-resolved `ctx`.
///
/// Returns the same JSON body the REST route sends: `{"ok": true, "data": ...}`
/// (`wire::wrap_read` is private to `wire.rs`, so the wrapper is replicated
/// here). Failures are [`ReadFailure`]s built from the REST `ApiErr`.
pub async fn run(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    name: &str,
    query: Map<String, Value>,
) -> Result<Value, ReadFailure> {
    let spec = find(name).ok_or_else(unknown_read)?;
    let query = normalise(spec, complete_specs(spec, query));
    let out = if is_tx(name) {
        run_tx(registry, ctx, name, &query).await
    } else {
        run_plain(registry, ctx, name, &query).await
    };
    out.map(|data| json!({ "ok": true, "data": data }))
        .map_err(failure)
}

fn is_tx(name: &str) -> bool {
    generated::is_tx(name) || extra::TX_READS.contains(&name)
}

fn unknown_read() -> ReadFailure {
    ReadFailure {
        code: "unknown_read".to_string(),
        reason: "no such read; check the catalog for the exact name".to_string(),
    }
}

/// Loaders that report an absent record as a storage failure.
const ABSENT: &[&str] = &["stored_rate_missing", "snapshot_missing"];

fn failure(mut e: ApiErr) -> ReadFailure {
    if ABSENT.contains(&e.reason.as_str()) {
        e.code = "RESOURCE_NOT_FOUND".to_string();
        e.next_action = "verify the id or list resources".into();
    }
    let mut reason = match &e.field {
        Some(field) => format!("{field}: {}", e.reason),
        None => e.reason.clone(),
    };
    if !e.next_action.is_empty() {
        reason.push_str(&format!(" ({})", e.next_action));
    }
    ReadFailure {
        code: e.code,
        reason,
    }
}

/// Mirror of `wire::read` (no transaction): build the `ReadCtx`, run the body.
async fn run_plain(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    name: &str,
    query: &Map<String, Value>,
) -> Result<Value, ApiErr> {
    let r = ReadCtx {
        registry,
        ctx,
        query,
    };
    let fut = match generated::plain(name, &r) {
        Some(fut) => fut,
        None => extra::plain(name, &r).ok_or_else(|| ApiErr::invalid("unknown_read"))?,
    };
    fut.await
}

/// Mirror of `wire::read_tx_inner` (without `prepare`, which no domain read
/// uses): resolve the routing target, open the tenant transaction, pin
/// `REPEATABLE READ, READ ONLY`, verify the execution binding, run the body,
/// commit.
///
/// `db::routing::with_tenant_connection` is not called here because its closure
/// must own everything it captures (`for<'c> FnOnce(&'c Tx) -> Pin<Box<dyn
/// Future + 'c>>`), and `ReadCtx` borrows the caller's `&DbRegistry`; `wire.rs`
/// gets away with it only by holding an `Arc<DbRegistry>`. The steps below are
/// the two arms of `with_tenant_connection` verbatim (begin, pool-only
/// `SET LOCAL search_path`, body, commit; an early return drops the
/// transaction, which rolls it back).
async fn run_tx(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    name: &str,
    query: &Map<String, Value>,
) -> Result<Value, ApiErr> {
    // `wire::read_tx_prepared`: the optional `prepare` step runs after
    // authentication and before the read-only transaction opens (tax reads
    // install any missing bundled pack first).
    if let Some(prepare) = generated::prepare(name, registry, ctx) {
        prepare.await?;
    }
    let target = authorization::open_routing_target(registry, ctx.route())
        .await
        .map_err(ApiErr::from)?;
    match target {
        Target::Pool { schema } => {
            let tx = registry.tenant_pool.begin().await.map_err(storage)?;
            // Transaction-local scoping only: pools are shared across tenants.
            tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{schema}\""))
                .await
                .map_err(storage)?;
            let out = read_in_tx(registry, ctx, name, query, &tx).await?;
            tx.commit().await.map_err(storage)?;
            Ok(out)
        }
        Target::Silo(conn) => {
            let tx = conn.begin().await.map_err(storage)?;
            let out = read_in_tx(registry, ctx, name, query, &tx).await?;
            tx.commit().await.map_err(storage)?;
            Ok(out)
        }
    }
}

async fn read_in_tx(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    name: &str,
    query: &Map<String, Value>,
    tx: &DatabaseTransaction,
) -> Result<Value, ApiErr> {
    tx.execute_unprepared("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .await
        .map_err(storage)?;
    authorization::verify_execution_binding(tx, ctx)
        .await
        .map_err(ApiErr::from)?;
    let r = ReadCtx {
        registry,
        ctx,
        query,
    };
    let fut = match generated::in_tx(name, &r, tx) {
        Some(fut) => fut,
        None => extra::in_tx(name, &r, tx).ok_or_else(|| ApiErr::invalid("unknown_read"))?,
    };
    fut.await
}

fn storage(e: sea_orm::DbErr) -> ApiErr {
    ApiErr::from(routing::db_err(e))
}

/// `ReadCtx` accessors parse query values from strings (the REST query string);
/// model arguments arrive typed. Convert them to what the accessors accept:
/// numbers and bools to their text, a `list` array to a comma-separated string,
/// any other object/array to a JSON string (`q_json`/`q_spec` parse that), and
/// drop nulls.
fn normalise(spec: &ReadSpec, query: Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for (key, value) in query {
        let kind = spec.params.iter().find(|p| p.name == key).map(|p| p.kind);
        let value = match value {
            Value::Null => continue,
            Value::String(s) => Value::String(s),
            Value::Bool(b) => Value::String(b.to_string()),
            Value::Number(n) => Value::String(number_text(&n)),
            Value::Array(items) if kind == Some("list") => {
                Value::String(items.iter().map(scalar_text).collect::<Vec<_>>().join(","))
            }
            other => Value::String(other.to_string()),
        };
        out.insert(key, value);
    }
    out
}

fn scalar_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => number_text(n),
        Value::Bool(b) => b.to_string(),
        other => other.to_string(),
    }
}

/// `5` and `5.0` both read as the integer `5` (models often emit floats);
/// anything fractional keeps its decimal text (money-like strings should be sent
/// as strings, which pass through untouched).
fn number_text(n: &serde_json::Number) -> String {
    if let Some(i) = n.as_i64() {
        return i.to_string();
    }
    if let Some(u) = n.as_u64() {
        return u.to_string();
    }
    match n.as_f64() {
        Some(f) if f.is_finite() && f.fract() == 0.0 && f.abs() < 9.0e15 => (f as i64).to_string(),
        _ => n.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    const GENERATED_SRC: &str = include_str!("read_registry_generated.rs");
    const EXTRA_SRC: &str = include_str!("read_registry_extra.rs");

    #[test]
    fn a_spec_is_completed_from_what_the_caller_sent() {
        let aging = find("reporting.ar_aging").expect("the aging read");
        let done = |sent: Value| {
            let Value::Object(sent) = sent else {
                unreachable!()
            };
            Value::Object(complete_specs(aging, sent))
        };
        let full = json!({"spec": {"as_of": "2026-12-08", "limit": DEFAULT_PAGE}});
        // Inside the parameter, beside it, or as JSON text: the same request.
        assert_eq!(done(json!({"spec": {"as_of": "2026-12-08"}})), full);
        assert_eq!(done(json!({"as_of": "2026-12-08"})), full);
        assert_eq!(done(json!({"spec": "{\"as_of\":\"2026-12-08\"}"})), full);
        // A page size the caller chose is kept, and read as a number.
        assert_eq!(
            done(json!({"spec": {"limit": "5"}})),
            json!({"spec": {"limit": 5}})
        );
        // Text that is not an object is left for the server to refuse.
        assert_eq!(done(json!({"spec": "soon"})), json!({"spec": "soon"}));
    }

    #[test]
    fn every_spec_and_enum_input_is_described() {
        for read in all_specs() {
            for p in read.params {
                if p.kind == "spec" {
                    assert!(
                        !fields_of(read.name, p.name).is_empty(),
                        "{} {}",
                        read.name,
                        p.name
                    );
                }
                if p.kind == "enum" {
                    assert!(
                        !values_of(read.name, p.name).is_empty(),
                        "{} {}",
                        read.name,
                        p.name
                    );
                }
            }
        }
    }

    /// Every read, generated and hand-wired.
    fn all_specs() -> Vec<&'static ReadSpec> {
        generated::READS
            .iter()
            .chain(extra::READS.iter())
            .collect::<Vec<_>>()
    }

    fn all_names() -> Vec<&'static str> {
        all_specs().iter().map(|s| s.name).collect()
    }

    #[test]
    fn names_are_unique_and_domain_dot_name() {
        let mut seen = BTreeSet::new();
        for s in all_specs() {
            assert!(seen.insert(s.name), "duplicate read name {}", s.name);
            let (domain, rest) = s.name.split_once('.').expect("domain.name");
            assert!(!domain.is_empty() && !rest.is_empty(), "{}", s.name);
            assert!(!rest.contains('.'), "{}", s.name);
            // REST names may carry a hyphen (`tax.gst-draft`)
            assert!(
                s.name.chars().all(|c| c.is_ascii_lowercase()
                    || c.is_ascii_digit()
                    || c == '_'
                    || c == '-'
                    || c == '.'),
                "{}",
                s.name
            );
        }
    }

    #[test]
    fn every_param_kind_is_known_and_params_are_unique() {
        for s in all_specs() {
            let mut names = BTreeSet::new();
            for p in s.params {
                assert!(
                    KNOWN_KINDS.contains(&p.kind),
                    "{}: unknown kind {} for {}",
                    s.name,
                    p.kind,
                    p.name
                );
                assert!(
                    names.insert(p.name),
                    "{}: duplicate param {}",
                    s.name,
                    p.name
                );
            }
        }
    }

    #[test]
    fn catalog_excludes_the_denylist() {
        for (name, reason) in DENIED {
            assert!(!reason.is_empty());
            assert!(
                all_names().contains(name),
                "denylist entry {name} is not a read (stale)"
            );
            assert!(find(name).is_none(), "{name} must not be callable");
        }
        for s in catalog() {
            assert!(!is_denied(s.name), "{} is on the denylist", s.name);
        }
        assert_eq!(catalog().len(), all_specs().len() - DENIED.len());
    }

    #[test]
    fn fragment_denylist_matches_no_allowed_read() {
        for s in all_specs() {
            if DENIED.iter().any(|(n, _)| *n == s.name) {
                continue;
            }
            for f in DENIED_FRAGMENTS {
                assert!(
                    !s.name.contains(f),
                    "{} matches denied fragment {f}; review it",
                    s.name
                );
            }
        }
    }

    #[test]
    fn find_unknown_is_none_and_known_is_some() {
        assert!(find("nope").is_none());
        assert!(find("nope.nope").is_none());
        assert!(find("").is_none());
        assert!(find("reporting.trial_balance").is_some());
        assert!(find("tax.gst-draft").is_some());
        assert!(find("workflow.needs_you").is_some());
        assert!(find("commercial.preview_party_import").is_some());
    }

    #[test]
    fn catalog_is_large_and_sorted() {
        assert!(catalog().len() > 300, "catalog has {}", catalog().len());
        let names: Vec<&str> = catalog().iter().map(|s| s.name).collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
    }

    #[test]
    fn every_read_is_dispatched_exactly_once() {
        let tx_reads: BTreeSet<&str> = generated::TX_READS.iter().copied().collect();
        for s in generated::READS {
            let name = s.name;
            let arm = format!("\"{name}\" =>");
            let (domain, rest) = name.split_once('.').unwrap();
            let rest = rest.replace('-', "_");
            // one arm in plain/in_tx, plus one in `prepare` for a prepared read
            let prep = format!("::prep_read_{domain}_{rest}(");
            let expected_arms = if GENERATED_SRC.contains(&prep) { 2 } else { 1 };
            assert_eq!(
                GENERATED_SRC.matches(&arm).count(),
                expected_arms,
                "{name} has the wrong number of dispatcher arms"
            );
            let fn_name = format!("fn read_{domain}_{rest}<'c>(");
            assert_eq!(
                GENERATED_SRC.matches(&fn_name).count(),
                1,
                "{name} must have exactly one generated fn"
            );
            // the signature (up to `->`) takes a transaction iff the read is `tx`
            let at = GENERATED_SRC.find(&fn_name).unwrap();
            let sig = &GENERATED_SRC[at..];
            let sig = &sig[..sig.find("->").unwrap()];
            assert_eq!(
                sig.contains("DatabaseTransaction"),
                tx_reads.contains(name),
                "{name}: TX_READS disagrees with the generated signature"
            );
        }
        for name in &tx_reads {
            assert!(
                generated::READS.iter().any(|s| s.name == *name),
                "{name} not in READS"
            );
        }
        for s in extra::READS {
            let arm = format!("\"{}\" =>", s.name);
            assert_eq!(
                EXTRA_SRC.matches(&arm).count(),
                1,
                "{} must have exactly one hand-wired dispatcher arm",
                s.name
            );
            assert_eq!(
                extra::TX_READS.contains(&s.name),
                is_tx(s.name),
                "{}",
                s.name
            );
        }
    }

    #[test]
    fn prepared_reads_are_transaction_reads() {
        for name in all_names() {
            let (domain, rest) = name.split_once('.').unwrap();
            let prep = format!("::prep_read_{domain}_{}(", rest.replace('-', "_"));
            if GENERATED_SRC.contains(&prep) {
                assert!(
                    is_tx(name),
                    "{name} has a prepare step but is not a tx read"
                );
            }
        }
        assert!(is_tx("tax.catalog"));
        assert!(!is_tx("evidence.extraction_status"));
    }

    #[test]
    fn normalise_converts_typed_arguments() {
        let spec = ReadSpec {
            name: "t.t",
            params: &[
                ReadParam {
                    name: "ids",
                    kind: "list",
                    required: false,
                },
                ReadParam {
                    name: "filter",
                    kind: "spec",
                    required: true,
                },
            ],
        };
        let mut q = Map::new();
        q.insert("limit".into(), json!(25));
        q.insert("float_limit".into(), json!(10.0));
        q.insert("fraction".into(), json!(1.5));
        q.insert("active".into(), json!(true));
        q.insert("ids".into(), json!(["a", " b ", 3]));
        q.insert("filter".into(), json!({"status": "OPEN"}));
        q.insert("gone".into(), Value::Null);
        q.insert("text".into(), json!("keep"));
        let out = normalise(&spec, q);
        assert_eq!(out["limit"], json!("25"));
        assert_eq!(out["float_limit"], json!("10"));
        assert_eq!(out["fraction"], json!("1.5"));
        assert_eq!(out["active"], json!("true"));
        assert_eq!(out["ids"], json!("a,b,3"));
        assert_eq!(out["filter"], json!("{\"status\":\"OPEN\"}"));
        assert_eq!(out["text"], json!("keep"));
        assert!(!out.contains_key("gone"));
    }

    #[test]
    fn failure_is_short_and_plain() {
        let f = failure(ApiErr::invalid_field("party_id", "missing_required"));
        assert_eq!(f.code, "INVALID_REQUEST");
        assert!(
            f.reason.starts_with("party_id: missing_required"),
            "{}",
            f.reason
        );
        assert_eq!(unknown_read().code, "unknown_read");
    }

    #[test]
    fn unknown_params_are_reported() {
        let mut q = Map::new();
        q.insert("start".into(), json!("2026-01-01"));
        q.insert("colour".into(), json!("red"));
        assert_eq!(
            unknown_params("reporting.trial_balance", &q),
            vec!["colour".to_string()]
        );
        assert!(unknown_params("nope", &q).is_empty());
    }
}
