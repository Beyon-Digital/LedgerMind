//! A02 — SME copilot tools: container proofs against real Postgres.
//!
//! The `#[path]`-included `sme` module under `support` is exercised end
//! to end: §16.1 contract declaration, mode/capability gates, read tools
//! returning bounded cited facts from the REAL C08/K03/domain services,
//! Act-mode previews producing P10 preview artifacts (typed diff +
//! bound-approval requirement) WITHOUT executing, and the typed
//! `Unavailable` answers for absent/stale resources. "Unavailable" is a
//! valid answer; invention is not.

mod common;
mod finance_harness;

// ---- crate-path shims for the #[path]-included sme module -----------------
// The included module writes `crate::db::*`, `crate::errors::*`,
// `crate::render::*`, `crate::finance::*` — these resolve here exactly
// as they will post-wiring (controller applies `pub mod sme;` under
// `finance::copilot`; see proposals/A02/registration.md).
mod db {
    pub use core_lib::db::*;
}
mod errors {
    pub use core_lib::errors::*;
}
mod render {
    pub use core_lib::render::*;
}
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
    pub mod commercial {
        pub use core_lib::finance::commercial::*;
    }
    pub mod evidence {
        pub use core_lib::finance::evidence::*;
    }
    pub mod posting {
        pub use core_lib::finance::posting::*;
    }
    pub mod receivables {
        pub use core_lib::finance::receivables::*;
    }
    pub mod payables {
        pub use core_lib::finance::payables::*;
    }
    pub mod settlements {
        pub use core_lib::finance::settlements::*;
    }
    pub mod reconciliation {
        pub use core_lib::finance::reconciliation::*;
    }
    pub mod reporting {
        pub use core_lib::finance::reporting::*;
    }
    pub mod workflow {
        pub use core_lib::finance::workflow::*;
    }
}

/// The A02 lane under test — byte-identical include.
#[allow(dead_code, unused_imports)]
#[path = "../../src/finance/copilot/sme/mod.rs"]
mod sme;

/// The shared fixture — it declares `mod common`/`mod finance_harness`
/// for its standalone compile; under this binary they're already at the
/// crate root (a deliberate double load the lint flags but rustc accepts).
#[allow(clippy::duplicate_mod)]
#[path = "finance_agent_sme_support.rs"]
mod support;

use serde_json::json;
use sme::{contract, invoke, SmeToolError, ToolOutcome, TOOL_VERSION};
use uuid::Uuid;

const FORBIDDEN: &str = "FORBIDDEN";
const FEATURE_UNAVAILABLE: &str = "FEATURE_UNAVAILABLE";

fn answer(out: &ToolOutcome) -> &sme::SmeAnswer {
    match out {
        ToolOutcome::Answer(a) => a,
        other => panic!("expected Answer, got {other:?}"),
    }
}

fn preview(out: &ToolOutcome) -> &sme::PreviewArtifact {
    match out {
        ToolOutcome::Preview(p) => p,
        other => panic!("expected Preview, got {other:?}"),
    }
}

fn unavailable(out: &ToolOutcome) -> (&str, &str) {
    match out {
        ToolOutcome::Unavailable { reference, reason } => (reference, reason),
        other => panic!("expected Unavailable, got {other:?}"),
    }
}

fn err_code(r: &Result<ToolOutcome, SmeToolError>) -> &str {
    r.as_ref().expect_err("must fail").code()
}

/// Every SmeFact carries a citation (C08/K03/service output handle) and
/// a source object naming the producing service — the §16.2 grounding
/// rule made mechanical.
fn assert_grounded(a: &sme::SmeAnswer) {
    assert!(!a.snapshot_at.is_empty(), "answer lacks snapshot_at");
    for f in &a.facts {
        assert!(f.citation.contains(':'), "uncited fact {}", f.kind);
        assert!(f.source["service"].as_str().is_some(), "{f:?}");
    }
}

// ---------------------------------------------------------------------------
// Read tools — bounded, cited, snapshot-pinned
// ---------------------------------------------------------------------------

#[tokio::test]
async fn cash_movement_answers_cited_figures_and_deltas() {
    let Some(mut fx) = support::fixture("a02-cash").await else {
        return;
    };
    support::seed_domain(&mut fx).await;

    let out = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "analyze",
        "sme.cash_movement",
        &json!({"from": "2026-06-01", "to": "2026-06-30"}),
    )
    .await
    .expect("cash_movement");
    let a = answer(&out);
    assert_eq!(a.tool, "sme.cash_movement");
    assert!(a.read_cutoff.is_some(), "snapshot-pinned read_cutoff");
    assert_grounded(a);

    // The AR figure: 0 → 120.0000 across the window (deterministic calc).
    let delta = a
        .facts
        .iter()
        .find(|f| {
            f.kind == "movement_delta"
                && f.detail["key"] == json!("ar_outstanding")
                && f.currency.as_deref() == Some("USD")
        })
        .expect("ar_outstanding delta fact");
    assert!(
        delta.detail["from_amount"] == json!("0.0000") || delta.detail["from_amount"].is_null(),
        "from-figure absent or zero: {}",
        delta.detail["from_amount"]
    );
    assert_eq!(delta.detail["to_amount"], json!("120.0000"));
    assert_eq!(delta.detail["delta"], json!("120.0000"));

    // QUEUED bank lines surface as unmatched-group facts.
    assert!(
        a.facts
            .iter()
            .any(|f| f.kind == "unmatched_group" && f.currency.as_deref() == Some("USD")),
        "queued bank lines must surface"
    );
    // No 'to'-only probe — snapshot pinned to a single tx.
    assert!(!a.has_more);
}

#[tokio::test]
async fn aging_statements_and_status_reads_are_cited() {
    let Some(mut fx) = support::fixture("a02-reads").await else {
        return;
    };
    support::seed_domain(&mut fx).await;

    // ---- AR aging ----
    let out = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "ask",
        "sme.ar_aging",
        &json!({"as_of": "2026-06-30"}),
    )
    .await
    .unwrap();
    let a = answer(&out);
    assert_grounded(a);
    assert!(a
        .facts
        .iter()
        .any(|f| f.kind == "aging_row" && f.detail["open_item_id"] == json!(fx.invoice_item)));
    let total = a
        .facts
        .iter()
        .find(|f| f.kind == "aging_total" && f.currency.as_deref() == Some("USD"))
        .expect("USD total");
    assert_eq!(total.detail["total"], json!("120.0000"));

    // ---- AP aging ----
    let out = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "ask",
        "sme.ap_aging",
        &json!({"as_of": "2026-06-30", "party_id": fx.vendor_id}),
    )
    .await
    .unwrap();
    let a = answer(&out);
    assert!(a.facts.iter().any(|f| f.kind == "aging_row"
        && f.detail["open_item_id"] == json!(fx.bill_item)
        && f.detail["residual_as_of"] == json!("200.0000")));

    // ---- customer statement ----
    let out = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "analyze",
        "sme.customer_statement",
        &json!({"party_id": fx.customer_id, "from": "2026-06-01", "to": "2026-06-30"}),
    )
    .await
    .unwrap();
    let a = answer(&out);
    assert_grounded(a);
    // C08 statement math, verbatim: open residual 120 minus the held
    // advance receipt 25 → closing 95.
    assert!(
        a.facts.iter().any(|f| f.kind == "statement_summary"
            && f.detail["items_residual"] == json!("120.0000")
            && f.detail["settlements_held"] == json!("25.0000")
            && f.detail["closing_balance"] == json!("95.0000")),
        "statement summary 120 invoice - 25 held receipt: {a:?}"
    );
    assert!(a.facts.iter().any(|f| f.kind == "statement_line"));

    // ---- vendor statement ----
    let out = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "analyze",
        "sme.vendor_statement",
        &json!({"party_id": fx.vendor_id, "from": "2026-06-01", "to": "2026-06-30"}),
    )
    .await
    .unwrap();
    let a = answer(&out);
    assert!(a.facts.iter().any(|f| f.kind == "statement_line"
        && f.currency.as_deref() == Some("USD")
        && f.detail["amount"] == json!("200.0000")
        && f.detail["kind"] == json!("DOCUMENT_ISSUED")));

    // ---- unmatched bank items ----
    let out = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "ask",
        "sme.unmatched_bank_items",
        &json!({"bank_account_id": fx.bank_account_id,
                "from": "2026-06-01", "to": "2026-06-30"}),
    )
    .await
    .unwrap();
    let a = answer(&out);
    assert_grounded(a);
    assert!(
        a.facts
            .iter()
            .filter(|f| f.kind == "unmatched_bank_line")
            .count()
            >= 3,
        "the non-matching in-window lines remain QUEUED: {a:?}"
    );
    assert!(a
        .facts
        .iter()
        .all(|f| f.detail["recon_status"] == json!("QUEUED")));

    // ---- status lookups ----
    let out = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "ask",
        "sme.document_status",
        &json!({"header_id": fx.invoice_header}),
    )
    .await
    .unwrap();
    let a = answer(&out);
    assert!(a
        .facts
        .iter()
        .any(|f| f.kind == "document" && f.detail["status"] == json!("ISSUED")));
    assert!(a.facts.iter().any(|f| f.kind == "open_item"));

    let out = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "ask",
        "sme.bill_status",
        &json!({"bill_id": fx.bill_id}),
    )
    .await
    .unwrap();
    let a = answer(&out);
    assert!(a
        .facts
        .iter()
        .any(|f| f.kind == "bill" && f.detail["lifecycle"] == json!("POSTED")));
    assert!(a.facts.iter().any(|f| f.kind == "bill_event"));

    let out = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "ask",
        "sme.payment_status",
        &json!({"payment_id": fx.payment_id}),
    )
    .await
    .unwrap();
    let a = answer(&out);
    let pay = a
        .facts
        .iter()
        .find(|f| f.kind == "payment")
        .expect("payment fact");
    assert_eq!(pay.detail["kind"], json!("RECEIPT"));
    assert_eq!(pay.detail["amount"], json!("25.0000"));
    assert_eq!(pay.detail["lifecycle"], json!("RECORDED"));
    assert_eq!(pay.detail["unapplied_amount"], json!("25.0000"));
}

#[tokio::test]
async fn read_tools_bound_pages_and_replay_cursors() {
    let Some(mut fx) = support::fixture("a02-bounds").await else {
        return;
    };
    support::seed_domain(&mut fx).await;

    // open_items: exactly the one AR open item exists — bounded, closed.
    let out = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "ask",
        "sme.open_items",
        &json!({"side": "AR", "limit": 100}),
    )
    .await
    .unwrap();
    let a = answer(&out);
    assert_eq!(a.facts.len(), 1);
    assert!(!a.has_more);
    assert_eq!(a.facts[0].detail["open_item_id"], json!(fx.invoice_item));
    assert_eq!(a.facts[0].detail["open_amount"], json!("120.0000"));

    // unmatched_bank_items: 4 in-window QUEUED lines — limit=2 pages,
    // cursor replay returns the disjoint tail.
    let out1 = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "ask",
        "sme.unmatched_bank_items",
        &json!({"bank_account_id": fx.bank_account_id,
                "from": "2026-06-01", "to": "2026-06-30", "limit": 2}),
    )
    .await
    .unwrap();
    let page1 = answer(&out1);
    assert_eq!(page1.facts.len(), 2);
    assert!(page1.has_more);
    let cursor = page1.next_cursor.clone().expect("cursor");
    let out2 = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "ask",
        "sme.unmatched_bank_items",
        &json!({"bank_account_id": fx.bank_account_id,
                "from": "2026-06-01", "to": "2026-06-30",
                "limit": 2, "cursor": cursor}),
    )
    .await
    .unwrap();
    let page2 = answer(&out2);
    assert_eq!(page2.facts.len(), 2);
    assert!(!page2.has_more);
    let ids1: Vec<&str> = page1
        .facts
        .iter()
        .map(|f| f.detail["bank_line_id"].as_str().unwrap())
        .collect();
    for f in &page2.facts {
        assert!(!ids1.contains(&f.detail["bank_line_id"].as_str().unwrap()));
    }
}

#[tokio::test]
async fn gates_unknown_tools_modes_capabilities_and_args() {
    let Some(mut fx) = support::fixture("a02-gates").await else {
        return;
    };
    support::seed_domain(&mut fx).await;

    // Unknown tool id → FEATURE_UNAVAILABLE, never invented.
    let r = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "ask",
        "sme.delete_everything",
        &json!({}),
    )
    .await;
    assert_eq!(err_code(&r), FEATURE_UNAVAILABLE);
    assert!(err_code_contains(&r, "unknown_tool"));

    // Mode gates both directions.
    let r = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "act",
        "sme.ar_aging",
        &json!({"as_of": "2026-06-30"}),
    )
    .await;
    assert_eq!(err_code(&r), FORBIDDEN);
    let r = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "ask",
        "sme.preview_confirm_match",
        &json!({"match_id": Uuid::new_v4(), "expected_version": 0}),
    )
    .await;
    assert_eq!(err_code(&r), FORBIDDEN);

    // Capability gate — the read-only principal cannot reach preview
    // tools; args cannot smuggle a grant.
    let r = invoke(
        &fx.harness.registry,
        &fx.readonly_ctx,
        "act",
        "sme.preview_record_payment",
        &json!({"amount": "1.0000", "currency": "USD",
                "funding_account_id": fx.bank_gl_id,
                "accounting_date": "2026-06-25",
                "targets": [{"open_item_id": fx.bill_item, "amount": "1.0000"}],
                "grant_capability": "payment:record"}),
    )
    .await;
    assert_eq!(err_code(&r), FORBIDDEN);

    // Unknown/missing arg guards.
    let r = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "ask",
        "sme.ar_aging",
        &json!({"as_of": "2026-06-30", "unrelated": 1}),
    )
    .await;
    assert_eq!(err_code(&r), FORBIDDEN);
    let r = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "ask",
        "sme.ar_aging",
        &json!({}),
    )
    .await;
    assert_eq!(err_code(&r), FORBIDDEN);
    // Page bound — contract caps at MAX_PAGE.
    let r = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "ask",
        "sme.ar_aging",
        &json!({"as_of": "2026-06-30", "limit": 5000}),
    )
    .await;
    assert_eq!(err_code(&r), FORBIDDEN);

    // Every contract's declared inputs are exactly the dispatcher's.
    let t = contract("sme.ar_aging").unwrap();
    assert_eq!(t.version, TOOL_VERSION);
    assert_eq!(t.effect, sme::EffectClass::Read);
}

fn err_code_contains(r: &Result<ToolOutcome, SmeToolError>, needle: &str) -> bool {
    r.as_ref().expect_err("err").reason().contains(needle)
}

// ---------------------------------------------------------------------------
// Previews — typed diff + bound approval, never executing
// ---------------------------------------------------------------------------

#[tokio::test]
async fn preview_record_payment_resolves_bill_and_never_executes() {
    let Some(mut fx) = support::fixture("a02-pay").await else {
        return;
    };
    support::seed_domain(&mut fx).await;
    let bill_version: i64 =
        support::row_field(&fx, "ap_bills", "bill_id", fx.bill_id, "row_version")
            .await
            .unwrap()
            .parse()
            .unwrap();

    // "pay the bill" — the follow-up resolves bill → open item → payee →
    // version, all inside one serializable preflight.
    let out = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "act",
        "sme.preview_record_payment",
        &json!({"amount": "200.0000", "currency": "USD",
                "funding_account_id": fx.bank_gl_id,
                "accounting_date": "2026-06-25",
                "source_ref": "a02-pay-1",
                "targets": [{"bill_id": fx.bill_id,
                             "amount": "200.0000",
                             "expected_version": bill_version}]}),
    )
    .await
    .expect("preview payment");
    let p = preview(&out);
    assert_eq!(p.status, "VALID");
    assert_eq!(p.intent["command_type"], json!("payments.payment.record"));
    assert_eq!(p.intent["payload"]["party_id"], json!(fx.vendor_id));
    assert_eq!(p.intent["payload"]["kind"], json!("PAYMENT"));
    assert_eq!(
        p.intent["payload"]["targets"][0]["open_item_id"],
        json!(fx.bill_item)
    );
    let diff = &p.plan["extra"]["diff"][0];
    assert_eq!(diff["open_item_id"], json!(fx.bill_item));
    assert_eq!(diff["residual_before"], json!("200.0000"));
    assert_eq!(diff["residual_after"], json!("0.0000"));
    assert!(!p.bound_digest.is_empty());
    assert_eq!(p.intent["target"]["kind"], json!("ap_bills"));
    assert_eq!(p.intent["target"]["expected_version"], json!(bill_version));

    // NON-EXECUTION: no payment row, bill untouched, open item intact.
    assert_eq!(
        support::count_where(&fx, "payment_records", "WHERE source_ref = 'a02-pay-1'").await,
        0,
        "preview must not record the payment"
    );
    assert_eq!(
        support::row_field(&fx, "ap_bills", "bill_id", fx.bill_id, "lifecycle").await,
        Some("POSTED".into())
    );
    assert_eq!(
        support::row_field(
            &fx,
            "ap_open_items",
            "open_item_id",
            fx.bill_item,
            "open_amount"
        )
        .await,
        Some("200.0000".into())
    );

    // Dedupe — same resolved material under a DIFFERENT idempotency key
    // collides on the deterministic preview identity.
    let out = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "act",
        "sme.preview_record_payment",
        &json!({"amount": "200.0000", "currency": "USD",
                "funding_account_id": fx.bank_gl_id,
                "accounting_date": "2026-06-25",
                "source_ref": "a02-pay-1",
                "idempotency_key": "a02-pay-dedupe",
                "targets": [{"bill_id": fx.bill_id,
                             "amount": "200.0000",
                             "expected_version": bill_version}]}),
    )
    .await
    .unwrap();
    let p2 = preview(&out);
    assert_eq!(
        p2.preview_id, p.preview_id,
        "deterministic preview identity"
    );
    assert_eq!(p2.bound_digest, p.bound_digest);
    assert!(p2.deduplicated);

    // Stale version — the no-stale-cache rule answers Unavailable.
    let out = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "act",
        "sme.preview_record_payment",
        &json!({"amount": "200.0000", "currency": "USD",
                "funding_account_id": fx.bank_gl_id,
                "accounting_date": "2026-06-25",
                "source_ref": "a02-pay-2",
                "targets": [{"bill_id": fx.bill_id,
                             "amount": "200.0000",
                             "expected_version": 0}]}),
    )
    .await
    .unwrap();
    let (r, reason) = unavailable(&out);
    assert!(reason.starts_with("stale_version"), "{r}:{reason}");
    assert_eq!(r, format!("bill:{}", fx.bill_id));
}

#[tokio::test]
async fn preview_confirm_match_binds_version_without_executing() {
    let Some(mut fx) = support::fixture("a02-match").await else {
        return;
    };
    support::seed_domain(&mut fx).await;
    let line = support::bank_line_by_ref(&fx, "INV-2001").await;
    let mid = support::match_for_line(&fx, line)
        .await
        .expect("a PROPOSED ONE_TO_ONE match must exist");
    let version: i64 = support::row_field(&fx, "recon_matches", "match_id", mid, "row_version")
        .await
        .unwrap()
        .parse()
        .unwrap();

    let out = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "act",
        "sme.preview_confirm_match",
        &json!({"match_id": mid, "expected_version": version}),
    )
    .await
    .expect("preview confirm");
    let p = preview(&out);
    assert_eq!(p.status, "VALID");
    assert_eq!(p.intent["command_type"], json!("recon.match.confirm"));
    assert_eq!(p.intent["payload"]["match_id"], json!(mid));
    assert_eq!(p.intent["target"]["kind"], json!("recon_matches"));
    assert_eq!(p.intent["target"]["expected_version"], json!(version));
    assert_eq!(
        p.plan["extra"]["diff"][0]["state_before"],
        json!("PROPOSED")
    );
    assert_eq!(
        p.plan["extra"]["diff"][0]["state_after"],
        json!("CONFIRMED")
    );

    // Non-executing: the match row is still PROPOSED.
    assert_eq!(
        support::row_field(&fx, "recon_matches", "match_id", mid, "state").await,
        Some("PROPOSED".into())
    );

    // Stale expected version → typed Unavailable (never executes).
    let out = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "act",
        "sme.preview_confirm_match",
        &json!({"match_id": mid, "expected_version": 0}),
    )
    .await
    .unwrap();
    let (r, reason) = unavailable(&out);
    assert!(reason.starts_with("stale_version"), "{r}:{reason}");

    // A match id in another entity's scope answers absent, not leaked.
    let out = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "act",
        "sme.preview_confirm_match",
        &json!({"match_id": Uuid::new_v4(), "expected_version": 0}),
    )
    .await
    .unwrap();
    let (_, reason) = unavailable(&out);
    assert_eq!(reason, "resource_absent");
}

#[tokio::test]
async fn preview_correct_document_binds_original_and_never_executes() {
    let Some(mut fx) = support::fixture("a02-correct").await else {
        return;
    };
    support::seed_domain(&mut fx).await;
    let version: i64 = support::row_field(
        &fx,
        "commercial_headers_v2",
        "header_id",
        fx.invoice_header,
        "row_version",
    )
    .await
    .unwrap()
    .parse()
    .unwrap();

    let out = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "act",
        "sme.preview_correct_document",
        &json!({"original_header_id": fx.invoice_header,
                "expected_original_version": version,
                "reason": "wrong amount",
                "accounting_date": "2026-06-26"}),
    )
    .await
    .expect("preview correct");
    let p = preview(&out);
    assert_eq!(p.status, "VALID");
    assert_eq!(
        p.intent["command_type"],
        json!("commercial.document.correct")
    );
    assert_eq!(
        p.plan["extra"]["diff"][0]["correction_kind"],
        json!("CREDIT_NOTE")
    );
    assert_eq!(
        p.plan["extra"]["diff"][0]["original_header_id"],
        json!(fx.invoice_header)
    );
    assert_eq!(p.intent["target"]["kind"], json!("commercial_headers_v2"));

    // Non-executing: the original is still ISSUED with no correction child.
    assert_eq!(
        support::row_field(
            &fx,
            "commercial_headers_v2",
            "header_id",
            fx.invoice_header,
            "status"
        )
        .await,
        Some("ISSUED".into())
    );
    assert_eq!(
        support::count_where(
            &fx,
            "commercial_headers_v2",
            &format!("WHERE original_header_id = '{}'", fx.invoice_header)
        )
        .await,
        0
    );

    // A DRAFT original is not correctable — typed Unavailable.
    let out = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "act",
        "sme.preview_correct_document",
        &json!({"original_header_id": fx.draft_header,
                "expected_original_version": 0,
                "accounting_date": "2026-06-26"}),
    )
    .await
    .unwrap();
    let (_, reason) = unavailable(&out);
    assert!(reason.starts_with("state_unexpected"), "{reason}");

    // Stale original version → typed Unavailable.
    let out = invoke(
        &fx.harness.registry,
        &fx.copilot_ctx,
        "act",
        "sme.preview_correct_document",
        &json!({"original_header_id": fx.invoice_header,
                "expected_original_version": 0,
                "accounting_date": "2026-06-26"}),
    )
    .await
    .unwrap();
    let (_, reason) = unavailable(&out);
    assert!(reason.starts_with("stale_version"), "{reason}");
}

#[tokio::test]
async fn unavailable_is_a_valid_answer() {
    let Some(mut fx) = support::fixture("a02-unavail").await else {
        return;
    };
    support::seed_domain(&mut fx).await;

    for (tool, args) in [
        ("sme.bill_status", json!({"bill_id": Uuid::new_v4()})),
        ("sme.payment_status", json!({"payment_id": Uuid::new_v4()})),
        ("sme.document_status", json!({"header_id": Uuid::new_v4()})),
    ] {
        let out = invoke(&fx.harness.registry, &fx.copilot_ctx, "ask", tool, &args)
            .await
            .unwrap();
        let (_, reason) = unavailable(&out);
        assert_eq!(reason, "resource_absent", "{tool}");
    }
}
