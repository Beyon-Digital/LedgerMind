//! X05 real-Postgres proofs for the extension/country-pack lane
//! (handoff §15.5 + §19 + §25 acceptance: "Unavailable pack not
//! advertised; Unsupported effective dates block; No arbitrary module
//! SQL under application credentials" and §22 evidence rules).
//!
//! Proven here, against the real DB:
//! - an unregistered (unavailable) pack is never advertised — capability
//!   queries resolve `None` and the advertisement list only ever
//!   surfaces ACTIVATED + compatibility-passing packs;
//! - a REGISTERED-but-unactivated pack advertises nothing;
//! - manifest compatibility range is enforced against the running
//!   contract version — out-of-range fails activation and never
//!   partially loads (pack stays REGISTERED, zero ACTIVATED events);
//! - config rows with unsupported effective windows for the activation
//!   date block activation; unreviewed config rows block activation
//!   until `extensions.config.review` stamps reviewer/version metadata;
//! - capability gradation — SUBMISSION_ADAPTER / OFFICIAL_SUBMISSION
//!   capabilities refuse PRODUCTION scope without a provider +
//!   jurisdiction review, activate in SANDBOX, and advertise only as
//!   sandbox-scoped;
//! - every activation records reviewer principal + reviewed version +
//!   optional P09 evidence ref on both the pack row and the append-only
//!   activation event log;
//! - suspend removes advertisement; re-activation is a fresh reviewed
//!   event;
//! - the manifest schema is closed (unknown fields — including any
//!   `sql`, `native_*`, `executable`, `plugin` surface — are rejected),
//!   `ExtensionKind` has exactly TRUSTED_MODULE + COUNTRY_PACK, and a
//!   COUNTRY_PACK can declare no schema/migration ownership: there is
//!   no field that could grant arbitrary code or SQL execution under
//!   application DB credentials.
//!
//! `#[path]`-include of `src/finance/extensions/mod.rs` — identical
//! bytes to the post-wiring build. The tenant DDL applied is the
//! byte-identical `extensions::ddl::TENANT_DDL` proposed for
//! tenant_template.

mod common;
mod finance_harness;

// ---- crate-path shims for the #[path]-included module ---------------------
mod db {
    pub use core_lib::db::*;
}
mod errors {
    pub use core_lib::errors::*;
}
#[allow(unused_imports)]
mod finance {
    pub mod context {
        pub use core_lib::finance::context::*;
    }
    pub mod authorization {
        pub use core_lib::finance::authorization::*;
    }
    pub mod commands {
        pub use core_lib::finance::commands::*;
    }
    /// The included extensions tree sees itself through
    /// `crate::finance::extensions::*` — map that to the
    /// `#[path]`-included module below, like the post-wiring crate.
    pub mod extensions {
        #[allow(unused_imports)]
        pub use crate::extensions::*;
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/extensions/mod.rs"]
pub mod extensions;

use chrono::NaiveDate;
use sea_orm::{ConnectionTrait, Statement};
use serde_json::{json, Value};
use uuid::Uuid;

use core_lib::finance::authorization::{self, ResolvedExecutionContext};
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::context;

use core_lib::finance::identity;
use core_lib::workspaces::OWNER_SCOPES;
use finance_harness::fixtures::{FinanceHarness, TenantFixture};

use extensions::manifest::parse_manifest;
use extensions::service::{self, ActivateSpec, SuspendSpec};
use extensions::types::*;

fn skip() -> bool {
    std::env::var("SKIP_DOCKER_TESTS").is_ok()
}

struct Fx {
    harness: FinanceHarness,
    tenant: TenantFixture,
    owner: Uuid,
    owner_ctx: ResolvedExecutionContext,
    reader_ctx: ResolvedExecutionContext,
    denied_ctx: ResolvedExecutionContext,
}

async fn fixture(label: &str) -> Option<Fx> {
    let harness = FinanceHarness::boot(label).await?;
    let tenant = harness.pool_tenant(label).await;

    harness
        .registry
        .catalog
        .execute_unprepared(authorization::ddl::CATALOG_DDL)
        .await
        .expect("P05 catalog ddl");

    let pool = harness.pool_conn().await;
    pool.execute_unprepared(&format!(
        "INSERT INTO {} (base_currency,country,fiscal_year_start_month,business_type) \
         VALUES ('USD','US',1,'service')",
        tenant.table("workspace_preferences")
    ))
    .await
    .expect("workspace preferences seed");

    let owner = Uuid::new_v4();
    let reader = Uuid::new_v4();
    let denied = Uuid::new_v4();
    for user in [owner, reader, denied] {
        catalog_insert_user(&harness, user).await;
    }
    catalog_assign(
        &harness,
        owner,
        tenant.tenant_id,
        "COMPANY_OWNER",
        &scopes_sql(OWNER_SCOPES),
    )
    .await;
    // EXTERNAL_AUDITOR carries audit:read (reads allowed, writes deny).
    catalog_assign(
        &harness,
        reader,
        tenant.tenant_id,
        "EXTERNAL_AUDITOR",
        &scopes_sql(&["ledger:read"]),
    )
    .await;
    // DATA_ENTRY has neither policy:manage nor audit:read.
    catalog_assign(
        &harness,
        denied,
        tenant.tenant_id,
        "DATA_ENTRY",
        &scopes_sql(&["ledger:read", "ledger:write"]),
    )
    .await;

    let mapped = identity::map_existing_tenant(&harness.registry, tenant.tenant_id)
        .await
        .expect("map tenant");

    let ht = harness.begin_tx(&tenant).await;
    let book = context::provision_primary_book(&ht.tx, mapped.entity_id, "GL", "General ledger")
        .await
        .expect("primary book");
    for ddl in [
        core_lib::finance::commands::ddl::TENANT_DDL,
        extensions::ddl::TENANT_DDL,
    ] {
        ht.exec(ddl).await.expect("tenant ddl");
    }
    ht.commit().await.expect("fixture commit");

    let owner_ctx = resolve(&harness, &tenant, &owner, mapped.entity_id, book.id).await;
    let reader_ctx = resolve(&harness, &tenant, &reader, mapped.entity_id, book.id).await;
    let denied_ctx = resolve(&harness, &tenant, &denied, mapped.entity_id, book.id).await;

    Some(Fx {
        harness,
        tenant,
        owner,
        owner_ctx,
        reader_ctx,
        denied_ctx,
    })
}

async fn resolve(
    harness: &FinanceHarness,
    tenant: &TenantFixture,
    user: &Uuid,
    entity_id: Uuid,
    book_id: Uuid,
) -> authorization::ResolvedExecutionContext {
    authorization::resolve_rest(
        &harness.registry,
        &tenant.ctx(&user.to_string()),
        &authorization::RequestSelection {
            entity_id: Some(entity_id),
            book_id: Some(book_id),
            correlation_id: Some("corr-x05".into()),
            causation_id: None,
        },
    )
    .await
    .expect("resolve ctx")
}

async fn catalog_insert_user(h: &FinanceHarness, user: Uuid) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{user}','{user}@x05.test','!external-auth','','') \
             ON CONFLICT (id) DO NOTHING"
        ))
        .await
        .unwrap();
}

async fn catalog_assign(h: &FinanceHarness, user: Uuid, tenant: Uuid, role: &str, scopes: &str) {
    h.registry
        .catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenant_assignments \
             (user_id,tenant_id,assigned_role,granted_scopes) \
             VALUES ('{user}','{tenant}','{role}',{scopes})"
        ))
        .await
        .unwrap();
}

fn scopes_sql(scopes: &[&str]) -> String {
    format!(
        "ARRAY[{}]::text[]",
        scopes
            .iter()
            .map(|s| format!("'{s}'"))
            .collect::<Vec<_>>()
            .join(",")
    )
}

// ---- manifest fixtures -----------------------------------------------------

/// A valid reviewed country-pack manifest (jurisdiction IN, one TAX_RATE
/// row effective 2026-01-01 onward, a CALCULATION_SUPPORT capability).
fn country_manifest() -> Value {
    json!({
        "manifest_version": 1,
        "pack_id": "in-gst",
        "kind": "COUNTRY_PACK",
        "version": "2026.1",
        "display_name": "India GST pack",
        "jurisdiction": "IN",
        "capabilities": [{
            "key": "tax.calculate.in",
            "level": "CALCULATION_SUPPORT",
            "effect_types": ["TAX_COMPUTED"],
            "required_scopes": ["tax:read"],
            "input_schema": {"type": "object", "required": ["document"]},
            "output_schema": {"type": "object"},
            "accounting_adapters": ["tax.materialize"],
        }],
        "schema_ownership": [],
        "migration_ownership": [],
        "resources": {
            "max_rows_per_read": 500,
            "max_payload_bytes": 65536,
            "max_eval_ms": 5000,
        },
        "tests": ["in_gst_standard_rates"],
        "provenance": {
            "source_refs": [{
                "label": "CBIC rate notification",
                "uri": "https://cbic.gov.in/rates",
                "accessed_on": "2026-09-30",
            }],
        },
        "compatibility": {"min_contract_version": 1, "max_contract_version": 4},
        "config_rows": [{
            "row_key": "gst-std-18",
            "row_kind": "TAX_RATE",
            "jurisdiction": "IN",
            "effective_from": "2026-01-01",
            "effective_to": null,
            "payload": {"rate": "18.0000"},
            "source_ref": "cbic:rate-notification-01/2026",
            "reviewed_version": "2026.1",
        }],
    })
}

/// A valid trusted-module manifest (no config rows, no jurisdiction).
fn module_manifest() -> Value {
    json!({
        "manifest_version": 1,
        "pack_id": "psp-connectors",
        "kind": "TRUSTED_MODULE",
        "version": "1.0.0",
        "display_name": "Sandbox PSP connectors",
        "module_entry": "finance.integrations.payments",
        "capabilities": [{
            "key": "psp.dispatch",
            "level": "SUBMISSION_ADAPTER",
            "effect_types": ["PAYMENT_DISPATCH"],
            "required_scopes": ["payment:release"],
            "input_schema": {"type": "object"},
            "output_schema": {"type": "object"},
            "accounting_adapters": [],
        }],
        "schema_ownership": ["provider_connections", "provider_dispatches"],
        "migration_ownership": ["m20261003_000133"],
        "resources": {
            "max_rows_per_read": 200,
            "max_payload_bytes": 32768,
            "max_eval_ms": 1000,
        },
        "tests": ["psp_sandbox_round_trip"],
        "provenance": {
            "source_refs": [{
                "label": "K04 connector contracts",
                "uri": "docs/finance-os/proposals/K04",
                "accessed_on": "2026-10-03",
            }],
        },
        "compatibility": {"min_contract_version": 1, "max_contract_version": 4},
    })
}

/// A submission-class country pack (e-invoicing style).
fn submission_manifest() -> Value {
    let mut m = country_manifest();
    m["pack_id"] = json!("in-einvoice");
    m["capabilities"] = json!([{
        "key": "einvoice.submit.in",
        "level": "SUBMISSION_ADAPTER",
        "effect_types": ["EINVOICE_SUBMIT"],
        "required_scopes": ["tax:write"],
        "input_schema": {"type": "object"},
        "output_schema": {"type": "object"},
        "accounting_adapters": ["reporting.line_map"],
    }]);
    m["config_rows"] = json!([{
        "row_key": "irn-schema-v1",
        "row_kind": "PAYMENT_FILE",
        "jurisdiction": "IN",
        "effective_from": "2026-01-01",
        "effective_to": null,
        "payload": {"schema": "IRN-1"},
        "source_ref": "gst:einvoice-schema-v1",
        "reviewed_version": "2026.1",
    }]);
    m
}

fn activate_spec(pack_id: &str, scope: ActivationScope, as_of: &str) -> ActivateSpec {
    ActivateSpec {
        pack_id: pack_id.to_string(),
        pack_version: "2026.1".to_string(),
        scope,
        as_of: NaiveDate::parse_from_str(as_of, "%Y-%m-%d").unwrap(),
        reviewed_version: "2026.1".to_string(),
        evidence_ref: None,
        provider_review: None,
    }
}

// ---- assertions ------------------------------------------------------------

fn committed_result(exec: &Execution) -> &Value {
    match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => receipt
            .result
            .as_ref()
            .expect("receipt carries a result payload"),
    }
}

fn denied(exec: &Execution) -> (String, String) {
    match exec {
        Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. } => (
            receipt.error_code.clone().unwrap_or_default(),
            receipt.error_reason.clone().unwrap_or_default(),
        ),
    }
}

async fn scalar(fx: &Fx, sql: &str, col: &str) -> Option<String> {
    fx.harness
        .pool_conn()
        .await
        .query_one(Statement::from_string(
            sea_orm::DbBackend::Postgres,
            sql.to_string(),
        ))
        .await
        .expect("query")
        .and_then(|r| r.try_get::<Option<String>>("", col).ok().flatten())
}

fn table(fx: &Fx, name: &str) -> String {
    fx.tenant.table(name)
}

// ---- pure manifest-schema tests (no DB needed) ------------------------------

/// §15.5 — a well-formed data-only country pack validates and produces a
/// typed manifest.
#[test]
fn x05_manifest_accepts_valid_country_pack() {
    let m = parse_manifest(&country_manifest()).expect("valid manifest");
    assert_eq!(m.pack_id, "in-gst");
    assert_eq!(m.kind, ExtensionKind::CountryPack);
    assert_eq!(m.jurisdiction.as_deref(), Some("IN"));
    assert_eq!(m.capabilities.len(), 1);
    assert_eq!(m.capabilities[0].level, CapabilityLevel::CalculationSupport);
    assert_eq!(m.config_rows.len(), 1);
}

/// §15.5 — the manifest is a CLOSED schema: unknown fields at every level
/// are rejected. Any `sql`, `native_*`, `executable`, or `plugin` surface
/// is therefore structurally impossible — there is no field that could
/// carry arbitrary code or SQL under application DB credentials.
#[test]
fn x05_manifest_denies_unknown_fields_at_every_level() {
    for (path, inject) in [
        ("root", json!("SELECT 1")),
        ("capabilities", json!("native_module")),
        ("config_rows", json!("raw_sql")),
        ("resources", json!("run_shell")),
        ("provenance", json!("load_path")),
        ("compatibility", json!("exec")),
    ] {
        let mut m = country_manifest();
        let probe = match path {
            "root" => &mut m,
            "capabilities" => &mut m["capabilities"][0],
            "config_rows" => &mut m["config_rows"][0],
            "resources" => &mut m["resources"],
            "provenance" => &mut m["provenance"],
            _ => &mut m["compatibility"],
        };
        probe
            .as_object_mut()
            .unwrap()
            .insert("sql_migration".to_string(), inject.clone());
        probe
            .as_object_mut()
            .unwrap()
            .insert("native_library".to_string(), json!("evil.so"));
        let err = parse_manifest(&m).expect_err(&format!("{path} must reject"));
        assert_eq!(err.code(), "FORBIDDEN", "{path}");
        assert!(
            err.reason().contains("manifest_unknown_field")
                || err.reason().contains("manifest_field"),
            "{path}: {}",
            err.reason()
        );
    }
}

/// §15.5/§19 — only TRUSTED_MODULE and COUNTRY_PACK exist. Any other
/// `kind` — native plugins, third-party SQL bundles, MCP-registered
/// tools — is refused: the trust tiers are the only activation paths.
#[test]
fn x05_manifest_rejects_untrusted_kinds() {
    for kind in [
        "NATIVE_PLUGIN",
        "THIRD_PARTY_SQL",
        "WASM_MODULE",
        "MCP_TOOL",
        "SHELL_SCRIPT",
        "DYNAMIC_LIBRARY",
    ] {
        let mut m = country_manifest();
        m["kind"] = json!(kind);
        let err = parse_manifest(&m).expect_err(kind);
        assert_eq!(err.code(), "FORBIDDEN");
        assert!(err.reason().contains("untrusted_kind"), "{kind}");
    }
}

/// §15.5 — data-only packs own no schema and no migrations; a
/// COUNTRY_PACK declaring schema or migration ownership is refused.
#[test]
fn x05_manifest_rejects_country_pack_schema_ownership() {
    let mut m = country_manifest();
    m["schema_ownership"] = json!(["chart_of_accounts"]);
    let err = parse_manifest(&m).expect_err("schema ownership refused");
    assert!(
        err.reason().contains("schema_ownership"),
        "{}",
        err.reason()
    );

    let mut m = country_manifest();
    m["migration_ownership"] = json!(["m20261003_999999"]);
    let err = parse_manifest(&m).expect_err("migration ownership refused");
    assert!(
        err.reason().contains("migration_ownership"),
        "{}",
        err.reason()
    );
}

/// Validation: unknown levels, inverted effective windows, malformed
/// dates, empty capability lists, out-of-domain resources all refuse.
#[test]
fn x05_manifest_rejects_malformed_fields() {
    // Unknown capability level.
    let mut m = country_manifest();
    m["capabilities"][0]["level"] = json!("ROOT_ACCESS");
    assert!(parse_manifest(&m).is_err());

    // Inverted effective window on a config row.
    let mut m = country_manifest();
    m["config_rows"][0]["effective_from"] = json!("2027-01-01");
    m["config_rows"][0]["effective_to"] = json!("2026-01-01");
    assert!(parse_manifest(&m).is_err());

    // Malformed date.
    let mut m = country_manifest();
    m["config_rows"][0]["effective_from"] = json!("2026-13-40");
    assert!(parse_manifest(&m).is_err());

    // Empty capability list.
    let mut m = country_manifest();
    m["capabilities"] = json!([]);
    assert!(parse_manifest(&m).is_err());

    // A row without a source reference is unprovenanced data.
    let mut m = country_manifest();
    m["config_rows"][0]["source_ref"] = json!("");
    assert!(parse_manifest(&m).is_err());

    // Compatibility range must be sane.
    let mut m = country_manifest();
    m["compatibility"] = json!({"min_contract_version": 3, "max_contract_version": 2});
    assert!(parse_manifest(&m).is_err());

    // Resources out of bounds.
    let mut m = country_manifest();
    m["resources"]["max_rows_per_read"] = json!(100000);
    assert!(parse_manifest(&m).is_err());
}

// ---- DB proofs --------------------------------------------------------------

/// Register persists the manifest, its config rows, and a REGISTERED
/// activation event — but advertises nothing (registration ≠ activation).
#[tokio::test]
async fn x05_register_persists_manifest_and_event() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("x05-register").await else {
        return;
    };

    let exec = service::register_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-reg-1",
        service::RegisterSpec {
            manifest: country_manifest(),
        },
    )
    .await
    .expect("register");
    let result = committed_result(&exec);
    assert_eq!(result["state"], "REGISTERED");
    assert_eq!(result["config_rows"], 1);
    assert_eq!(result["manifest_hash"].as_str().unwrap().len(), 64);

    // Registry row persisted.
    let state = scalar(
        &fx,
        &format!(
            "SELECT state::text AS v FROM {} WHERE pack_id = 'in-gst' AND pack_version = '2026.1'",
            table(&fx, "extension_packs")
        ),
        "v",
    )
    .await;
    assert_eq!(state.as_deref(), Some("REGISTERED"));

    // Config row landed with reviewer metadata from the writer principal.
    let reviewed_by = scalar(
        &fx,
        &format!(
            "SELECT reviewed_by::text AS v FROM {} \
             WHERE pack_id = 'in-gst' AND row_key = 'gst-std-18'",
            table(&fx, "extension_pack_config_rows")
        ),
        "v",
    )
    .await;
    assert_eq!(reviewed_by.as_deref(), Some(fx.owner.to_string().as_str()));

    // REGISTERED event recorded.
    let events = scalar(
        &fx,
        &format!(
            "SELECT COUNT(*)::text AS v FROM {} \
             WHERE pack_id = 'in-gst' AND event = 'REGISTERED'",
            table(&fx, "extension_activations")
        ),
        "v",
    )
    .await;
    assert_eq!(events.as_deref(), Some("1"));

    // Nothing advertised yet — registration is not activation.
    let caps = service::list_capabilities(
        &fx.harness.registry,
        &fx.reader_ctx,
        ActivationScope::Sandbox,
    )
    .await
    .expect("list");
    assert!(caps.is_empty(), "registered pack must not advertise");
}

/// §25 acceptance — an unavailable/uninstalled pack is never advertised:
/// capability resolution returns None for unregistered keys, and the
/// advertisement list never fabricates capabilities.
#[tokio::test]
async fn x05_unavailable_pack_never_advertised() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("x05-unavail").await else {
        return;
    };

    let caps = service::list_capabilities(
        &fx.harness.registry,
        &fx.reader_ctx,
        ActivationScope::Production,
    )
    .await
    .expect("list");
    assert!(caps.is_empty());

    for key in ["tax.calculate.in", "einvoice.submit.in", "nothing.at.all"] {
        let resolved = service::capability_for(
            &fx.harness.registry,
            &fx.reader_ctx,
            key,
            ActivationScope::Production,
        )
        .await
        .expect("resolve");
        assert!(resolved.is_none(), "{key} must not resolve");
    }

    // Reading an unregistered pack is a clean not-found, not a phantom row.
    let err = service::get_pack(&fx.harness.registry, &fx.reader_ctx, "ghost-pack", "9.9")
        .await
        .expect_err("missing pack");
    assert_eq!(err.code(), "RESOURCE_NOT_FOUND");
}

/// §25 acceptance — a pack whose compatibility range excludes the running
/// contract version fails activation and never partially loads.
#[tokio::test]
async fn x05_compat_out_of_range_blocks_activation() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("x05-compat").await else {
        return;
    };

    let mut m = country_manifest();
    m["compatibility"] = json!({"min_contract_version": 2, "max_contract_version": 9});
    service::register_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-compat-reg",
        service::RegisterSpec { manifest: m },
    )
    .await
    .expect("register (compat range is not a register-time gate)");

    let exec = service::activate_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-compat-act",
        activate_spec("in-gst", ActivationScope::Production, "2026-10-03"),
    )
    .await
    .expect("denial is a recorded outcome");
    let (code, reason) = denied(&exec);
    assert_eq!(code, "FEATURE_UNAVAILABLE");
    assert!(reason.contains("compat_out_of_range"), "{reason}");

    // Never partially loaded: still REGISTERED, no ACTIVATED event,
    // nothing advertised.
    let state = scalar(
        &fx,
        &format!(
            "SELECT state::text AS v FROM {} \
             WHERE pack_id = 'in-gst' AND pack_version = '2026.1'",
            table(&fx, "extension_packs")
        ),
        "v",
    )
    .await;
    assert_eq!(state.as_deref(), Some("REGISTERED"));
    let activated = scalar(
        &fx,
        &format!(
            "SELECT COUNT(*)::text AS v FROM {} \
             WHERE pack_id = 'in-gst' AND event = 'ACTIVATED'",
            table(&fx, "extension_activations")
        ),
        "v",
    )
    .await;
    assert_eq!(activated.as_deref(), Some("0"));
    let caps = service::list_capabilities(
        &fx.harness.registry,
        &fx.reader_ctx,
        ActivationScope::Production,
    )
    .await
    .expect("list");
    assert!(caps.is_empty());
}

/// §15.5 — an unreviewed config row blocks activation until the reviewed
/// event stamps reviewer + version metadata on it.
#[tokio::test]
async fn x05_unreviewed_config_blocks_then_review_unlocks() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("x05-review").await else {
        return;
    };

    // Same manifest minus the reviewed_version on the config row.
    let mut m = country_manifest();
    m["config_rows"][0]
        .as_object_mut()
        .unwrap()
        .remove("reviewed_version");
    service::register_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-rev-reg",
        service::RegisterSpec { manifest: m },
    )
    .await
    .expect("register");

    let exec = service::activate_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-rev-act1",
        activate_spec("in-gst", ActivationScope::Production, "2026-10-03"),
    )
    .await
    .expect("activate denied");
    let (code, reason) = denied(&exec);
    assert_eq!(code, "FEATURE_UNAVAILABLE");
    assert!(reason.contains("unreviewed_config"), "{reason}");

    // The reviewed event: config.review stamps the reviewer.
    let exec = service::review_config(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-rev-review",
        service::ReviewConfigSpec {
            pack_id: "in-gst".into(),
            pack_version: "2026.1".into(),
            rows: vec![ConfigRowRef {
                row_key: "gst-std-18".into(),
                effective_from: NaiveDate::parse_from_str("2026-01-01", "%Y-%m-%d").unwrap(),
            }],
            reviewed_version: "2026.1".into(),
        },
    )
    .await
    .expect("review");
    assert_eq!(committed_result(&exec)["reviewed"], 1);

    let by = scalar(
        &fx,
        &format!(
            "SELECT reviewed_by::text AS v FROM {} \
             WHERE pack_id = 'in-gst' AND row_key = 'gst-std-18'",
            table(&fx, "extension_pack_config_rows")
        ),
        "v",
    )
    .await;
    assert_eq!(by.as_deref(), Some(fx.owner.to_string().as_str()));

    // Activation now passes and is advertised.
    let exec = service::activate_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-rev-act2",
        activate_spec("in-gst", ActivationScope::Production, "2026-10-03"),
    )
    .await
    .expect("activate");
    assert_eq!(committed_result(&exec)["state"], "ACTIVATED");
}

/// §25 acceptance — config rows whose effective windows do not cover the
/// activation date are unsupported and block activation.
#[tokio::test]
async fn x05_unsupported_effective_dates_block_activation() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("x05-dates").await else {
        return;
    };

    // All rows expired before the activation as_of.
    let mut m = country_manifest();
    m["config_rows"][0]["effective_from"] = json!("2020-01-01");
    m["config_rows"][0]["effective_to"] = json!("2021-01-01");
    service::register_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-dates-reg",
        service::RegisterSpec { manifest: m },
    )
    .await
    .expect("register");

    let exec = service::activate_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-dates-act",
        activate_spec("in-gst", ActivationScope::Sandbox, "2026-10-03"),
    )
    .await
    .expect("activate denied");
    let (code, reason) = denied(&exec);
    assert_eq!(code, "FEATURE_UNAVAILABLE");
    assert!(reason.contains("unsupported_effective_dates"), "{reason}");

    // An as_of inside the row's window would have been supported — prove
    // the check is about coverage, not the calendar.
    let exec = service::activate_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-dates-act2",
        activate_spec("in-gst", ActivationScope::Sandbox, "2020-06-01"),
    )
    .await
    .expect("activate inside window");
    assert_eq!(committed_result(&exec)["state"], "ACTIVATED");
    assert_eq!(committed_result(&exec)["scope"], "SANDBOX");
}

/// §15.5 gradation — submission-class capabilities refuse PRODUCTION
/// scope until provider+jurisdiction review; SANDBOX is always allowed
/// and advertises only as sandbox.
#[tokio::test]
async fn x05_capability_gradation_sandbox_vs_production() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("x05-gradation").await else {
        return;
    };

    service::register_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-grad-reg",
        service::RegisterSpec {
            manifest: submission_manifest(),
        },
    )
    .await
    .expect("register");

    // PRODUCTION without a provider review → denied.
    let exec = service::activate_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-grad-act1",
        activate_spec("in-einvoice", ActivationScope::Production, "2026-10-03"),
    )
    .await
    .expect("activate denied");
    let (code, reason) = denied(&exec);
    assert_eq!(code, "FEATURE_UNAVAILABLE");
    assert!(reason.contains("provider_review_required"), "{reason}");

    // SANDBOX activates.
    let exec = service::activate_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-grad-act2",
        activate_spec("in-einvoice", ActivationScope::Sandbox, "2026-10-03"),
    )
    .await
    .expect("sandbox activate");
    assert_eq!(committed_result(&exec)["state"], "ACTIVATED");

    // Advertised in SANDBOX queries only.
    let prod = service::capability_for(
        &fx.harness.registry,
        &fx.reader_ctx,
        "einvoice.submit.in",
        ActivationScope::Production,
    )
    .await
    .expect("resolve prod");
    assert!(
        prod.is_none(),
        "sandbox-activated must not serve production"
    );
    let sand = service::capability_for(
        &fx.harness.registry,
        &fx.reader_ctx,
        "einvoice.submit.in",
        ActivationScope::Sandbox,
    )
    .await
    .expect("resolve sandbox");
    let sand = sand.expect("sandbox resolution");
    assert_eq!(sand["level"], "SUBMISSION_ADAPTER");
    assert_eq!(sand["activation_scope"], "SANDBOX");
}

/// Provider + jurisdiction review unlocks PRODUCTION for a submission
/// adapter; a review for the wrong jurisdiction does not.
#[tokio::test]
async fn x05_provider_review_unlocks_production() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("x05-provider").await else {
        return;
    };

    service::register_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-prov-reg",
        service::RegisterSpec {
            manifest: submission_manifest(),
        },
    )
    .await
    .expect("register");

    // Wrong-jurisdiction review never unlocks.
    let mut spec = activate_spec("in-einvoice", ActivationScope::Production, "2026-10-03");
    spec.provider_review = Some(ProviderReviewSpec {
        jurisdiction: "DE".into(),
        accepted: true,
        reviewer_version: "2026.1".into(),
        detail: None,
    });
    let exec = service::activate_pack(&fx.harness.registry, &fx.owner_ctx, "x05-prov-act1", spec)
        .await
        .expect("activate denied");
    let (_, reason) = denied(&exec);
    assert!(reason.contains("provider_review_required"), "{reason}");

    // Matching jurisdiction + accepted → PRODUCTION granted.
    let mut spec = activate_spec("in-einvoice", ActivationScope::Production, "2026-10-03");
    spec.provider_review = Some(ProviderReviewSpec {
        jurisdiction: "IN".into(),
        accepted: true,
        reviewer_version: "2026.1".into(),
        detail: Some("IRN sandbox accepted".into()),
    });
    spec.evidence_ref = Some("evidence:einvoice-review-2026-09".into());
    let exec = service::activate_pack(&fx.harness.registry, &fx.owner_ctx, "x05-prov-act2", spec)
        .await
        .expect("activate");
    let result = committed_result(&exec);
    assert_eq!(result["state"], "ACTIVATED");
    assert_eq!(result["scope"], "PRODUCTION");
    assert_eq!(result["level_ceiling"], "SUBMISSION_ADAPTER");

    // Now resolves in production.
    let resolved = service::capability_for(
        &fx.harness.registry,
        &fx.reader_ctx,
        "einvoice.submit.in",
        ActivationScope::Production,
    )
    .await
    .expect("resolve");
    assert!(resolved.is_some());
}

/// Suspend removes the pack from advertisement; re-activation is a new
/// reviewed event (provenance chain preserved).
#[tokio::test]
async fn x05_suspend_stops_advertisement() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("x05-suspend").await else {
        return;
    };

    service::register_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-susp-reg",
        service::RegisterSpec {
            manifest: country_manifest(),
        },
    )
    .await
    .expect("register");
    service::activate_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-susp-act",
        activate_spec("in-gst", ActivationScope::Production, "2026-10-03"),
    )
    .await
    .expect("activate");

    let exec = service::suspend_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-susp-1",
        SuspendSpec {
            pack_id: "in-gst".into(),
            pack_version: "2026.1".into(),
            reason: "jurisdiction rate superseded".into(),
        },
    )
    .await
    .expect("suspend");
    assert_eq!(committed_result(&exec)["state"], "SUSPENDED");

    // Gone from both environments.
    for env in [ActivationScope::Sandbox, ActivationScope::Production] {
        let caps = service::list_capabilities(&fx.harness.registry, &fx.reader_ctx, env)
            .await
            .expect("list");
        assert!(caps.is_empty());
    }

    // Event log shows the reviewed history.
    let events =
        service::list_activations(&fx.harness.registry, &fx.reader_ctx, "in-gst", "2026.1")
            .await
            .expect("activations");
    let kinds: Vec<&str> = events
        .iter()
        .map(|e| e["event"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["REGISTERED", "ACTIVATED", "SUSPENDED"]);

    // Re-activation is a fresh reviewed event and re-advertises.
    service::activate_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-susp-act2",
        activate_spec("in-gst", ActivationScope::Production, "2026-10-03"),
    )
    .await
    .expect("re-activate");
    let resolved = service::capability_for(
        &fx.harness.registry,
        &fx.reader_ctx,
        "tax.calculate.in",
        ActivationScope::Production,
    )
    .await
    .expect("resolve");
    assert!(resolved.is_some());
}

/// Re-registering the same (pack_id, pack_version) with a different
/// manifest is an IDEMPOTENCY_CONFLICT; the same manifest is a no-op.
#[tokio::test]
async fn x05_manifest_drift_conflicts() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("x05-drift").await else {
        return;
    };

    service::register_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-drift-reg1",
        service::RegisterSpec {
            manifest: country_manifest(),
        },
    )
    .await
    .expect("register");

    // Identical manifest → changed:false.
    let exec = service::register_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-drift-reg2",
        service::RegisterSpec {
            manifest: country_manifest(),
        },
    )
    .await
    .expect("re-register");
    assert_eq!(committed_result(&exec)["changed"], false);

    // Different bytes under the same identity → conflict.
    let mut drifted = country_manifest();
    drifted["display_name"] = json!("India GST pack (drifted)");
    let exec = service::register_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-drift-reg3",
        service::RegisterSpec { manifest: drifted },
    )
    .await
    .expect("drift denied");
    let (code, reason) = denied(&exec);
    assert_eq!(code, "IDEMPOTENCY_CONFLICT");
    assert!(reason.contains("manifest_drift"), "{reason}");
}

/// TRUSTED_MODULE manifests register + activate with no config rows;
/// an unknown module_entry is refused — the compile-time allowlist is
/// the trust boundary for compiled modules.
#[tokio::test]
async fn x05_trusted_module_round_trip() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("x05-module").await else {
        return;
    };

    service::register_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-mod-reg",
        service::RegisterSpec {
            manifest: module_manifest(),
        },
    )
    .await
    .expect("register module");

    // Submission-adapter module: sandbox without provider review.
    let mut spec = activate_spec("psp-connectors", ActivationScope::Sandbox, "2026-10-03");
    spec.pack_version = "1.0.0".into();
    spec.reviewed_version = "1.0.0".into();
    let exec = service::activate_pack(&fx.harness.registry, &fx.owner_ctx, "x05-mod-act", spec)
        .await
        .expect("activate");
    assert_eq!(committed_result(&exec)["state"], "ACTIVATED");

    let resolved = service::capability_for(
        &fx.harness.registry,
        &fx.reader_ctx,
        "psp.dispatch",
        ActivationScope::Sandbox,
    )
    .await
    .expect("resolve");
    assert_eq!(resolved.unwrap()["pack_id"], "psp-connectors");

    // Unknown compiled module → refused at register.
    let mut bad = module_manifest();
    bad["pack_id"] = json!("evil-module");
    bad["module_entry"] = json!("std::process::Command");
    let err = service::register_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-mod-bad",
        service::RegisterSpec { manifest: bad },
    )
    .await
    .expect_err("untrusted module refused");
    assert_eq!(err.code(), "FORBIDDEN");
    assert!(
        err.reason().contains("untrusted_module"),
        "{}",
        err.reason()
    );
}

/// Every activation records reviewer principal + reviewed version +
/// evidence ref on the pack row and the append-only event log (§15.5
/// provenance; P09 evidence refs carried opaquely).
#[tokio::test]
async fn x05_activation_records_reviewer_provenance() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("x05-prov2").await else {
        return;
    };

    service::register_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-prov2-reg",
        service::RegisterSpec {
            manifest: country_manifest(),
        },
    )
    .await
    .expect("register");

    let mut spec = activate_spec("in-gst", ActivationScope::Production, "2026-10-03");
    spec.evidence_ref = Some("evidence:pack-review-9".into());
    service::activate_pack(&fx.harness.registry, &fx.owner_ctx, "x05-prov2-act", spec)
        .await
        .expect("activate");

    let reviewed_by = scalar(
        &fx,
        &format!(
            "SELECT reviewed_by::text AS v FROM {} \
             WHERE pack_id = 'in-gst' AND pack_version = '2026.1'",
            table(&fx, "extension_packs")
        ),
        "v",
    )
    .await;
    assert_eq!(reviewed_by.as_deref(), Some(fx.owner.to_string().as_str()));
    let evidence = scalar(
        &fx,
        &format!(
            "SELECT evidence_ref::text AS v FROM {} \
             WHERE pack_id = 'in-gst' AND event = 'ACTIVATED'",
            table(&fx, "extension_activations")
        ),
        "v",
    )
    .await;
    assert_eq!(evidence.as_deref(), Some("evidence:pack-review-9"));
    let reviewer_version = scalar(
        &fx,
        &format!(
            "SELECT reviewed_version::text AS v FROM {} \
             WHERE pack_id = 'in-gst' AND event = 'ACTIVATED'",
            table(&fx, "extension_activations")
        ),
        "v",
    )
    .await;
    assert_eq!(reviewer_version.as_deref(), Some("2026.1"));

    // The advertised capability carries the manifest's declared
    // constraints back out (effect ceiling, scopes, resources).
    let cap = service::capability_for(
        &fx.harness.registry,
        &fx.reader_ctx,
        "tax.calculate.in",
        ActivationScope::Production,
    )
    .await
    .expect("resolve")
    .expect("capability");
    assert_eq!(cap["level"], "CALCULATION_SUPPORT");
    assert_eq!(cap["effect_types"], json!(["TAX_COMPUTED"]));
    assert_eq!(cap["required_scopes"], json!(["tax:read"]));
    assert_eq!(cap["pack_version"], "2026.1");
}

/// Capability gates: DATA_ENTRY (no policy:manage, no audit:read) cannot
/// register or read; EXTERNAL_AUDITOR reads but cannot mutate the
/// registry.
#[tokio::test]
async fn x05_capability_gating() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("x05-gating").await else {
        return;
    };

    let err = service::register_pack(
        &fx.harness.registry,
        &fx.denied_ctx,
        "x05-gate-reg",
        service::RegisterSpec {
            manifest: country_manifest(),
        },
    )
    .await
    .expect_err("denied principal cannot register");
    assert_eq!(err.code(), "FORBIDDEN");

    let err = service::list_packs(&fx.harness.registry, &fx.denied_ctx)
        .await
        .expect_err("denied principal cannot read");
    assert_eq!(err.code(), "FORBIDDEN");

    let err = service::review_config(
        &fx.harness.registry,
        &fx.reader_ctx,
        "x05-gate-rev",
        service::ReviewConfigSpec {
            pack_id: "in-gst".into(),
            pack_version: "2026.1".into(),
            rows: vec![],
            reviewed_version: "2026.1".into(),
        },
    )
    .await
    .expect_err("auditor cannot review");
    assert_eq!(err.code(), "FORBIDDEN");
}

/// `config.append` adds a later effective-dated row (a reviewed 2027
/// rate); activation as_of coverage follows the union of windows.
#[tokio::test]
async fn x05_append_config_extends_effective_window() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("x05-append").await else {
        return;
    };

    // Pack effective only for 2026.
    let mut m = country_manifest();
    m["config_rows"][0]["effective_to"] = json!("2026-12-31");
    service::register_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-app-reg",
        service::RegisterSpec { manifest: m },
    )
    .await
    .expect("register");

    // as_of 2027 is currently unsupported.
    let exec = service::activate_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-app-act1",
        activate_spec("in-gst", ActivationScope::Sandbox, "2027-02-01"),
    )
    .await
    .expect("denied");
    assert!(denied(&exec).1.contains("unsupported_effective_dates"));

    // Append the reviewed 2027 window — data-only evolution.
    let exec = service::append_config(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-app-add",
        service::AppendConfigSpec {
            pack_id: "in-gst".into(),
            pack_version: "2026.1".into(),
            rows: vec![ConfigRowSpec {
                row_key: "gst-std-18".into(),
                row_kind: ConfigRowKind::TaxRate,
                jurisdiction: "IN".into(),
                effective_from: NaiveDate::parse_from_str("2027-01-01", "%Y-%m-%d").unwrap(),
                effective_to: None,
                payload: json!({"rate": "18.0000"}),
                source_ref: "cbic:rate-notification-02/2026".into(),
                reviewed_version: Some("2026.1".into()),
            }],
        },
    )
    .await
    .expect("append");
    assert_eq!(committed_result(&exec)["appended"], 1);

    let exec = service::activate_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-app-act2",
        activate_spec("in-gst", ActivationScope::Sandbox, "2027-02-01"),
    )
    .await
    .expect("activate");
    assert_eq!(committed_result(&exec)["state"], "ACTIVATED");

    // Both rows visible on the pack.
    let detail = service::get_pack(&fx.harness.registry, &fx.reader_ctx, "in-gst", "2026.1")
        .await
        .expect("get");
    assert_eq!(detail["config_rows"].as_array().unwrap().len(), 2);
}

/// Two versions of the same pack cannot both be ACTIVATED — the
/// single-active-version invariant is enforced in code and by a partial
/// unique index (advertisement would otherwise be ambiguous).
#[tokio::test]
async fn x05_single_active_version_per_pack() {
    if skip() {
        return;
    }
    let Some(fx) = fixture("x05-versions").await else {
        return;
    };

    service::register_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-ver-reg1",
        service::RegisterSpec {
            manifest: country_manifest(),
        },
    )
    .await
    .expect("register v1");

    let mut v2 = country_manifest();
    v2["version"] = json!("2026.2");
    v2["config_rows"][0]["reviewed_version"] = json!("2026.2");
    service::register_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-ver-reg2",
        service::RegisterSpec { manifest: v2 },
    )
    .await
    .expect("register v2");

    service::activate_pack(
        &fx.harness.registry,
        &fx.owner_ctx,
        "x05-ver-act1",
        activate_spec("in-gst", ActivationScope::Production, "2026-10-03"),
    )
    .await
    .expect("activate v1");

    let mut spec = activate_spec("in-gst", ActivationScope::Production, "2026-10-03");
    spec.pack_version = "2026.2".into();
    spec.reviewed_version = "2026.2".into();
    let exec = service::activate_pack(&fx.harness.registry, &fx.owner_ctx, "x05-ver-act2", spec)
        .await
        .expect("second version denied");
    let (_, reason) = denied(&exec);
    assert!(reason.contains("another_version_active"), "{reason}");

    // v2 resolves nothing while v1 holds the active slot.
    let caps = service::list_capabilities(
        &fx.harness.registry,
        &fx.reader_ctx,
        ActivationScope::Production,
    )
    .await
    .expect("list");
    assert_eq!(caps.len(), 1);
    assert_eq!(caps[0]["pack_version"], "2026.1");
}
