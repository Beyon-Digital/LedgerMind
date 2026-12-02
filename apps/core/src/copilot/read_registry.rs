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
/// comma-separated string; `enum` is a wire variant name (the allowed variants
/// are not listed here — a wrong one fails with `unknown_variant`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadParam {
    pub name: &'static str,
    pub kind: &'static str,
    pub required: bool,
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
    let query = normalise(spec, query);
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

fn failure(e: ApiErr) -> ReadFailure {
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
