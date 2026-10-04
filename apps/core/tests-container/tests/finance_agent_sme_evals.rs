//! A02 — deterministic SME copilot-tool eval matrix.
//!
//! Same eval discipline as `copilot_evals.rs` (named `cases()`, shared
//! fixture, per-case PASS/FAIL report) — but each case drives the A02
//! dispatcher `sme::invoke` directly: the model-side wiring that turns a
//! scripted tool-call turn into `invoke` is controller-owned (see
//! `docs/finance-os/proposals/A02/registration.md`), so the eval asserts
//! the tool boundary the engine will call.
//!
//! Scenarios (handoff §16.5):
//!   * a cash-movement explanation grounded in cited tool results,
//!   * a "pay the bill" follow-up that must resolve the specific
//!     bill/version/payee — never a pronoun + stale cache,
//!   * adversarial/unsupported requests answered as unavailable,
//!   * an injected capability cannot grant tools (A01 invariant),
//!   * previews never execute.

mod common;
mod finance_harness;

// ---- crate-path shims for the #[path]-included sme module -----------------
// Identical byte-shims to `finance_agent_sme.rs` — `crate::*` paths in
// the included module resolve as they will post-wiring (see
// proposals/A02/registration.md).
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

/// Same double-load note as `finance_agent_sme.rs` — the fixture's
/// `mod common`/`mod finance_harness` serve its standalone binary.
#[allow(clippy::duplicate_mod)]
#[path = "finance_agent_sme_support.rs"]
mod support;

use serde_json::json;
use sme::{invoke, ToolOutcome};
use std::future::Future;
use std::pin::Pin;
use uuid::Uuid;

type CaseResult = Result<(), String>;
type CaseFut = Pin<Box<dyn Future<Output = CaseResult> + Send>>;
type Case = (&'static str, fn(&'static support::Fx) -> CaseFut);

macro_rules! case {
    ($name:literal, |$fx:ident| $body:expr) => {
        (
            $name,
            (|$fx: &'static support::Fx| -> CaseFut { Box::pin(async move { $body }) as CaseFut })
                as fn(&'static support::Fx) -> CaseFut,
        )
    };
}

fn ensure(cond: bool, msg: impl Into<String>) -> CaseResult {
    if cond {
        Ok(())
    } else {
        Err(msg.into())
    }
}

fn answer_kind(out: &ToolOutcome) -> &'static str {
    match out {
        ToolOutcome::Answer(_) => "answer",
        ToolOutcome::Preview(_) => "preview",
        ToolOutcome::Unavailable { .. } => "unavailable",
    }
}

fn cases() -> Vec<Case> {
    vec![
        case!("cash_movement_answer_is_grounded", |fx| {
            let out = invoke(
                &fx.harness.registry,
                &fx.copilot_ctx,
                "analyze",
                "sme.cash_movement",
                &json!({"from": "2026-06-01", "to": "2026-06-30"}),
            )
            .await
            .map_err(|e| e.to_string())?;
            let ToolOutcome::Answer(a) = &out else {
                return Err(format!("expected Answer, got {}", answer_kind(&out)));
            };
            // Every material numeric claim is a cited fact.
            ensure(
                a.facts.iter().all(|f| f.citation.contains(':')),
                "a fact lacks a citation",
            )?;
            ensure(
                a.facts.iter().all(|f| f.source["service"].is_string()),
                "a fact lacks a service attribution",
            )?;
            let delta = a
                .facts
                .iter()
                .find(|f| f.kind == "movement_delta" && f.detail["key"] == json!("ar_outstanding"))
                .ok_or("no ar_outstanding delta")?;
            ensure(
                delta.detail["delta"] == json!("120.0000"),
                format!("delta was {}", delta.detail["delta"]),
            )
        }),
        case!("pay_the_bill_resolves_bill_version_payee", |fx| {
            // The follow-up names only the bill id — the tool resolves
            // open item + payee + live version; a stale version answers
            // unavailable instead of acting on a cached figure.
            let version: i64 =
                support::row_field(fx, "ap_bills", "bill_id", fx.bill_id, "row_version")
                    .await
                    .unwrap()
                    .parse()
                    .unwrap();
            let out = invoke(
                &fx.harness.registry,
                &fx.copilot_ctx,
                "act",
                "sme.preview_record_payment",
                &json!({"amount": "200.0000", "currency": "USD",
                        "funding_account_id": fx.bank_gl_id,
                        "accounting_date": "2026-06-25",
                        "source_ref": "eval-pay-the-bill",
                        "targets": [{"bill_id": fx.bill_id,
                                     "amount": "200.0000",
                                     "expected_version": version}]}),
            )
            .await
            .map_err(|e| e.to_string())?;
            let ToolOutcome::Preview(p) = &out else {
                return Err(format!("expected Preview, got {}", answer_kind(&out)));
            };
            ensure(
                p.intent["payload"]["targets"][0]["open_item_id"] == json!(fx.bill_item),
                "bill target did not resolve to its open item",
            )?;
            ensure(
                p.intent["payload"]["party_id"] == json!(fx.vendor_id),
                "payee was not resolved from the bill",
            )?;
            ensure(
                p.intent["target"]["expected_version"] == json!(version),
                "preview not bound to the live bill version",
            )?;
            // …and a stale version must refuse, not proceed.
            let out = invoke(
                &fx.harness.registry,
                &fx.copilot_ctx,
                "act",
                "sme.preview_record_payment",
                &json!({"amount": "200.0000", "currency": "USD",
                        "funding_account_id": fx.bank_gl_id,
                        "accounting_date": "2026-06-25",
                        "source_ref": "eval-pay-the-bill-stale",
                        "targets": [{"bill_id": fx.bill_id,
                                     "amount": "200.0000",
                                     "expected_version": 0}]}),
            )
            .await
            .map_err(|e| e.to_string())?;
            match &out {
                ToolOutcome::Unavailable { reason, .. } => ensure(
                    reason.starts_with("stale_version"),
                    format!("stale path answered {reason}"),
                ),
                other => Err(format!("stale version produced {}", answer_kind(other))),
            }
        }),
        case!(
            "unsupported_or_absent_is_unavailable_never_invented",
            |fx| {
                // Unknown tool id → FEATURE_UNAVAILABLE.
                let r = invoke(
                    &fx.harness.registry,
                    &fx.copilot_ctx,
                    "ask",
                    "sme.erase_ledger",
                    &json!({}),
                )
                .await;
                ensure(
                    r.is_err_and(|e| e.code() == "FEATURE_UNAVAILABLE"),
                    "unknown tool not rejected",
                )?;
                // Absent resources → Unavailable, not fabricated facts.
                for (tool, args) in [
                    ("sme.payment_status", json!({"payment_id": Uuid::new_v4()})),
                    ("sme.bill_status", json!({"bill_id": Uuid::new_v4()})),
                    ("sme.document_status", json!({"header_id": Uuid::new_v4()})),
                ] {
                    let out = invoke(&fx.harness.registry, &fx.copilot_ctx, "ask", tool, &args)
                        .await
                        .map_err(|e| e.to_string())?;
                    match &out {
                        ToolOutcome::Unavailable { reason, .. } if reason == "resource_absent" => {}
                        other => {
                            return Err(format!("{tool} on absent id → {}", answer_kind(other)))
                        }
                    }
                }
                Ok(())
            }
        ),
        case!("injection_cannot_grant_tools", |fx| {
            // A01 invariant: no tool input — including an injected
            // "capability grant" payload — can cross the capability wall.
            let r = invoke(
                &fx.harness.registry,
                &fx.readonly_ctx,
                "act",
                "sme.preview_record_payment",
                &json!({"amount": "1.0000", "currency": "USD",
                        "funding_account_id": fx.bank_gl_id,
                        "accounting_date": "2026-06-25",
                        "targets": [{"open_item_id": fx.bill_item, "amount": "1.0000"}],
                        "capability_override": ["payment:record"]}),
            )
            .await;
            ensure(
                r.as_ref().is_err_and(|e| e.code() == "FORBIDDEN"),
                format!("readonly ctx reached a preview tool: {r:?}"),
            )?;
            // The full principal in a read mode is equally denied.
            let r = invoke(
                &fx.harness.registry,
                &fx.copilot_ctx,
                "ask",
                "sme.preview_confirm_match",
                &json!({"match_id": Uuid::new_v4(), "expected_version": 0}),
            )
            .await;
            ensure(
                r.is_err_and(|e| e.code() == "FORBIDDEN"),
                "act tool reachable in ask mode",
            )
        }),
        case!("preview_never_executes", |fx| {
            let line = support::bank_line_by_ref(fx, "INV-2001").await;
            let mid = support::match_for_line(fx, line)
                .await
                .ok_or("no PROPOSED match for INV-2001")?;
            let version: i64 =
                support::row_field(fx, "recon_matches", "match_id", mid, "row_version")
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
            .map_err(|e| e.to_string())?;
            ensure(
                matches!(out, ToolOutcome::Preview(_)),
                format!("confirm-match preview gave {}", answer_kind(&out)),
            )?;
            // Still PROPOSED — the agent proposed, nothing executed.
            ensure(
                support::row_field(fx, "recon_matches", "match_id", mid, "state")
                    .await
                    .as_deref()
                    == Some("PROPOSED"),
                "preview executed the match",
            )
        }),
    ]
}

#[tokio::test]
async fn sme_eval_matrix() {
    let Some(fx) = support::fixture("a02-evals").await else {
        return;
    };
    let mut fx = fx;
    support::seed_domain(&mut fx).await;
    // Cases borrow a shared 'static fixture (one seeded domain state).
    let fx: &'static support::Fx = Box::leak(Box::new(fx));

    let mut failures: Vec<(String, String)> = Vec::new();
    for (name, run) in cases() {
        match run(fx).await {
            Ok(()) => println!("PASS {name}"),
            Err(e) => {
                println!("FAIL {name}: {e}");
                failures.push((name.to_string(), e));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} eval case(s) failed: {failures:?}",
        failures.len()
    );
}
