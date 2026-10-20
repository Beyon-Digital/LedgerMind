//! HC06 `model_visible_finance_tools` (LM-PAR-05) — the advertised set
//! must be exactly the invocable set, proven through the REAL durable run
//! engine with a scripted provider, never a stubbed dispatcher (HC-T12).
//!
//! The `sme.*` lane registers under the one capability registry
//! (`capabilities()`), and `tools_for` applies the canonical capability
//! gate on top of perimeter scopes: a principal that cannot resolve on
//! the canonical lane (unactivated tenant, non-catalog user) sees no
//! `sme.*` tools, and a resolved principal sees only the contract rows
//! its capabilities + the mode permit. MCP `tools/list` reports the
//! identical per-context set — discovery, advertised model tools, MCP
//! schemas, and manual invocation draw from one gate.
//!
//! All proofs run against the shared A02 fixture (real catalog + tenant
//! schema, real domain rows) — no mocked services.

mod common;
mod finance_harness;

#[allow(clippy::duplicate_mod)]
#[path = "finance_copilot_support.rs"]
mod sup;

use core_lib::copilot::capabilities;
use core_lib::copilot::conversations::types::{event, RunMode, RunStatus, ToolEffect};
use core_lib::copilot::tools::{self, ToolSpec};
use core_lib::mcp;
use rig::completion::AssistantContent;
use serde_json::json;
use sup::{count_where, run_events};
use uuid::Uuid;

fn sme_names(specs: &[ToolSpec]) -> Vec<&'static str> {
    specs
        .iter()
        .filter(|s| s.name.starts_with("sme."))
        .map(|s| s.name)
        .collect()
}

/// The real durable run consumes the same saved tax revision and exact
/// preview as v2. Advisory tax assistance stages no mutation or filing.
#[tokio::test]
async fn durable_tax_run_reads_profile_and_previews_pinned_rules() {
    let Some(fx) = sup::sme_support::fixture("tax-profile-copilot").await else {
        return;
    };
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    let spec = serde_json::from_value(json!({
        "country":"GB", "entity_kind":"COMPANY", "period_start":"2026-01-01", "period_end":"2026-12-31",
        "plugin_id":"custom-rules", "plugin_version":"1", "expected_version":0,
        "source_refs":["test-fixture:percentage-only"],
        "custom_codes":[{"code":"EXAMPLE", "name":"Test fixture only", "jurisdiction":"GB", "inclusive":false,
            "components":[{"name":"Example", "rate":"7.125", "account_number":"2300"}]}]
    })).unwrap();
    core_lib::tax::profile::save_profile(
        &fx.harness.registry,
        &fx.owner_ctx,
        "tax-copilot-setup",
        spec,
    )
    .await
    .unwrap();
    let visible = capabilities::tools_for(&fx.harness.registry, RunMode::Analyze, &ctx).await;
    for tool in core_lib::tax::profile::copilot::TOOLS {
        assert!(visible
            .iter()
            .any(|s| s.name == *tool && s.effect == ToolEffect::ReadOnly));
    }
    let (_engine, run) = sup::drive(&fx, &ctx, vec![
        AssistantContent::tool_call("profile", "get_tax_profile", json!({})),
        AssistantContent::tool_call("preview", "preview_profile_tax", json!({
            "profile_version":1,"code":"EXAMPLE","amount":"100.0000","document_date":"2026-06-01"
        })),
        AssistantContent::text("The saved draft calculation requires review."),
    ], sup::req("analyze", "Read my saved tax context and preview the example rule.")).await;
    let run = sup::settle(&fx, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::Completed);
    let profile = sup::tool_call_result(&fx, run.id, "get_tax_profile")
        .await
        .unwrap();
    let preview = sup::tool_call_result(&fx, run.id, "preview_profile_tax")
        .await
        .unwrap();
    assert_eq!(profile["profile"]["entity_kind"], "COMPANY");
    assert_eq!(profile["profile"]["status"], "DRAFT");
    assert_eq!(profile["filing_available"], false);
    assert_eq!(preview["preview"]["calculation"]["tax_amount"], "7.1250");
    assert_eq!(
        preview["preview"]["snapshot_digest"],
        profile["profile"]["snapshot_digest"]
    );
    assert_eq!(preview["citation"], profile["citation"]);
    assert_eq!(
        count_where(&fx, "ai_write_proposals", &format!("run_id='{}'", run.id)).await,
        0
    );

    // Scope removal affects model visibility as well as direct invocation.
    let no_tax = sup::owner_tctx(&fx, &["copilot:write", "ledger:read"]);
    let visible = capabilities::tools_for(&fx.harness.registry, RunMode::Analyze, &no_tax).await;
    assert!(!visible
        .iter()
        .any(|s| core_lib::tax::profile::copilot::is_tool(s.name)));
    let invocation = tools::invoke(
        &fx.harness.registry,
        &no_tax,
        "get_tax_profile",
        json!({}),
        None,
        None,
    )
    .await
    .unwrap();
    assert!(!invocation.invoked);
}

// ---------------------------------------------------------------------------
// Advertised == invocable (per-context canonical gate)
// ---------------------------------------------------------------------------

/// A resolved owner principal on an activated tenant sees the `sme.*`
/// reads in Ask/Analyze and the previews in Act — and nothing beyond the
/// contract's capability gate.
#[tokio::test]
async fn sme_advertised_for_capable_principal() {
    let Some(mut fx) = sup::sme_support::fixture("hc06-adv").await else {
        return;
    };
    sup::sme_support::seed_domain(&mut fx).await;
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);

    let analyze = capabilities::tools_for(&fx.harness.registry, RunMode::Analyze, &ctx).await;
    let advertised = sme_names(&analyze);
    for tool in [
        "sme.ar_aging",
        "sme.cash_movement",
        "sme.open_items",
        "sme.document_status",
    ] {
        assert!(advertised.contains(&tool), "{tool} not advertised");
    }
    // Act mode additionally advertises the preview contracts.
    let act = capabilities::tools_for(&fx.harness.registry, RunMode::Act, &ctx).await;
    assert!(
        sme_names(&act).contains(&"sme.preview_record_payment"),
        "act mode missing preview tools"
    );
    // Ask drops every mutating spec — nothing non-read-only may surface.
    let ask = capabilities::tools_for(&fx.harness.registry, RunMode::Ask, &ctx).await;
    assert!(
        ask.iter().all(|s| s.effect == ToolEffect::ReadOnly),
        "ask mode advertised a mutation"
    );
    // The capabilities discovery report agrees with the invocable union.
    let report = capabilities::report_scoped(&fx.harness.registry, &ctx).await;
    let sme_domain = report
        .domains
        .iter()
        .find(|d| d.domain == "sme")
        .expect("sme domain");
    assert!(
        sme_domain.tools.iter().any(|t| t == "sme.ar_aging"),
        "discovery report missing sme reads: {:?}",
        sme_domain.tools
    );
}

/// Unactivated tenant → canonical lane absent → every sme.* tool stays
/// unadvertised (the LM-PAR-05 fail-closed half) and a direct invoke is
/// denied at the authorization fence.
#[tokio::test]
async fn sme_absent_on_unactivated_tenant() {
    let Some(mut fx) = sup::sme_support::fixture("hc06-unact").await else {
        return;
    };
    sup::sme_support::seed_domain(&mut fx).await;
    // NO activation — the tenant stays on the legacy lane.
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);
    for mode in [RunMode::Ask, RunMode::Analyze, RunMode::Act] {
        let specs = capabilities::tools_for(&fx.harness.registry, mode, &ctx).await;
        assert!(
            sme_names(&specs).is_empty(),
            "{mode:?} advertised sme tools on a legacy tenant"
        );
    }
    let inv = tools::invoke(
        &fx.harness.registry,
        &ctx,
        "sme.ar_aging",
        json!({"as_of": "2026-06-30"}),
        None,
        None,
    )
    .await
    .unwrap();
    // Manual invocation agrees with the advertised set: the same
    // canonical-lane gate advertisement uses now refuses the call —
    // `authorization_denied`, never facts.
    let result = inv.result.as_ref().expect("invocation result");
    assert_eq!(
        result.get("authorization_denied"),
        Some(&json!(true)),
        "legacy tenant invoke was not refused: {inv:?}"
    );
    let facts_len = result
        .get("facts")
        .and_then(|f| f.as_array())
        .map(|f| f.len())
        .unwrap_or(0);
    assert_eq!(facts_len, 0, "legacy tenant received sme facts: {inv:?}");
}

/// A catalog user with no ACTIVE membership resolves nothing → sme
/// tools neither advertised nor invocable; an EXTERNAL_AUDITOR holding
/// only `ledger:read` sees the reads but never the Act-mode previews.
#[tokio::test]
async fn sme_gated_by_membership_and_capability() {
    let Some(mut fx) = sup::sme_support::fixture("hc06-gate").await else {
        return;
    };
    sup::sme_support::seed_domain(&mut fx).await;
    sup::activate(&fx).await;

    // Stranger: catalog user, no entity_memberships row.
    let stranger = sup::stranger_user(&fx).await;
    let sctx = sup::member_tctx(&fx, stranger, sup::OWNER_SCOPES);
    let specs = capabilities::tools_for(&fx.harness.registry, RunMode::Analyze, &sctx).await;
    assert!(sme_names(&specs).is_empty(), "non-member saw sme tools");

    // Auditor: membership exists, capabilities exclude write/preview.
    let auditor = sup::member_user(&fx, "EXTERNAL_AUDITOR", &["ledger:read"]).await;
    let actx = sup::member_tctx(&fx, auditor, &["ledger:read"]);
    let analyze = capabilities::tools_for(&fx.harness.registry, RunMode::Analyze, &actx).await;
    assert!(
        sme_names(&analyze).contains(&"sme.ar_aging"),
        "auditor (party.read) should see reads"
    );
    let act = capabilities::tools_for(&fx.harness.registry, RunMode::Act, &actx).await;
    assert!(
        sme_names(&act)
            .iter()
            .all(|n| !n.starts_with("sme.preview_")),
        "auditor saw a preview tool: {:?}",
        sme_names(&act)
    );
    // The perimeter scope alone never suffices: strip ledger:read.
    let naked = sup::member_tctx(&fx, auditor, &[]);
    let none = capabilities::tools_for(&fx.harness.registry, RunMode::Analyze, &naked).await;
    assert!(sme_names(&none).is_empty());
}

// ---------------------------------------------------------------------------
// Durable run: scripted provider, real engine, sourced facts (HC-T12)
// ---------------------------------------------------------------------------

/// Analyze run through the REAL `RunnerEngine` + scripted provider:
/// `sme.ar_aging` is advertised, dispatched, and its cited facts ride
/// the durable transcript to the next model turn. Conversation,
/// messages, tool calls, and the event stream all persist.
#[tokio::test]
async fn durable_analyze_run_executes_sme_read_with_cited_facts() {
    let Some(mut fx) = sup::sme_support::fixture("hc06-run").await else {
        return;
    };
    sup::sme_support::seed_domain(&mut fx).await;
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);

    let (_engine, run) = sup::drive(
        &fx,
        &ctx,
        vec![
            AssistantContent::tool_call(
                "call-ar",
                "sme.ar_aging",
                json!({"as_of": "2026-06-30", "party_id": fx.customer_id.to_string()}),
            ),
            AssistantContent::text("AR aging attached."),
        ],
        sup::req("analyze", "what is outstanding from Customer Corp?"),
    )
    .await;
    let run = sup::settle(&fx, &ctx, run.id).await;
    assert_eq!(run.status, RunStatus::Completed, "run: {run:?}");

    let events = run_events(&fx, &ctx, run.id).await;
    assert!(
        events.iter().any(|t| t == event::TOOL_COMPLETED),
        "{events:?}"
    );
    assert!(
        !events.iter().any(|t| t == event::TOOL_DENIED),
        "{events:?}"
    );
    // Read-only: no write proposal was ever staged.
    assert_eq!(
        count_where(&fx, "ai_write_proposals", &format!("run_id = '{}'", run.id)).await,
        0
    );

    // The tool result is durable: a persisted ai_tool_calls row whose
    // result carries sourced facts the next model turn consumed.
    let result = sup::tool_call_result(&fx, run.id, "sme.ar_aging")
        .await
        .expect("tool_call row");
    assert_eq!(result["status"]["success"], json!(true), "{result}");
    let facts = result["facts"].as_array().expect("facts array");
    assert!(!facts.is_empty(), "no facts returned: {result}");
    for fact in facts {
        assert!(
            fact["citation"].as_str().unwrap_or("").contains(':'),
            "{fact}"
        );
        assert!(fact["source"].is_object(), "{fact}");
    }
    // Transcript persists: the user + assistant turns are durable rows.
    let messages = core_lib::copilot::conversations::store::list_messages(
        &fx.harness.registry,
        &ctx,
        run.conversation_id,
        50,
    )
    .await
    .unwrap();
    assert!(messages.len() >= 2, "transcript not durable: {messages:?}");

    // ── Resume after interruption: a queued run left stranded is picked
    // up by the recovery plan and completes under a fresh engine.
    let convo2 = core_lib::copilot::conversations::store::create_conversation(
        &fx.harness.registry,
        &ctx,
        None,
    )
    .await
    .unwrap();
    let stranded = Uuid::new_v4();
    sup::exec_sql(
        &fx,
        format!(
            "INSERT INTO {} (id, conversation_id, status, mode, provider_id, \
             step_budget, tool_call_budget, proposed_by_user_id, started_at, updated_at) \
             VALUES ('{stranded}', '{}', 'queued', 'ask', 'mock', 16, 8, '{}', \
             NOW() - INTERVAL '2 hours', NOW() - INTERVAL '1 hour'); \
             INSERT INTO {} (id, conversation_id, run_id, role, content) \
             VALUES ('{}', '{}', '{stranded}', 'user', \
             '{{\"type\":\"text\",\"text\":\"resume the run\"}}'::jsonb)",
            fx.tenant.table("ai_runs"),
            convo2.id,
            ctx.user_id,
            fx.tenant.table("ai_messages"),
            Uuid::new_v4(),
            convo2.id
        ),
    )
    .await;
    let plan = core_lib::copilot::conversations::store::recover_after_boot(
        &fx.harness.registry,
        &ctx,
        chrono::Utc::now(),
    )
    .await
    .unwrap();
    assert!(
        plan.queued.iter().any(|(id, _)| *id == stranded),
        "queued run missed"
    );
    let engine2 = sup::scripted_engine(&fx, vec![AssistantContent::text("resumed")]).await;
    engine2.execute(&ctx, stranded).await;
    let resumed = sup::settle(&fx, &ctx, stranded).await;
    assert!(
        resumed.status.is_terminal(),
        "resumed run still live: {:?}",
        resumed.status
    );
}

/// MCP surface agreement: `tools/list` reports exactly the per-context
/// Act-mode set the run engine advertises, and `tools/call` dispatches
/// through the same fence — a denied call is a structured denial, never
/// a phantom success.
#[tokio::test]
async fn mcp_tools_list_matches_invocable_set() {
    let Some(mut fx) = sup::sme_support::fixture("hc06-mcp").await else {
        return;
    };
    sup::sme_support::seed_domain(&mut fx).await;
    sup::activate(&fx).await;
    let ctx = sup::owner_tctx(&fx, sup::OWNER_SCOPES);

    let list = mcp::dispatch(
        &fx.harness.registry,
        &ctx,
        None,
        &json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
    )
    .await;
    let mcp_names: Vec<String> = match list {
        mcp::Outcome::Response(v) => v["result"]["tools"]
            .as_array()
            .expect("tools array")
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect(),
        mcp::Outcome::Ignored => panic!("tools/list ignored"),
    };
    // MCP has no run mode — it advertises the union over every mode,
    // exactly what `invocable_for` reports (and what tools/call may run).
    let engine_set: Vec<String> = capabilities::invocable_for(&fx.harness.registry, &ctx)
        .await
        .iter()
        .map(|s| s.name.to_string())
        .collect();
    assert_eq!(
        mcp_names, engine_set,
        "MCP list must equal the invocable set"
    );
    // The union covers ask/analyze-only reads like sme.ar_aging — an
    // Act-only comparison would drop them and disagree with tools/call.
    assert!(mcp_names.iter().any(|n| n == "sme.ar_aging"));

    // tools/call executes the same path: sme read returns facts.
    let call = mcp::dispatch(
        &fx.harness.registry,
        &ctx,
        None,
        &json!({"jsonrpc":"2.0","id":2,"method":"tools/call",
                "params":{"name":"sme.ar_aging",
                          "arguments":{"as_of":"2026-06-30",
                                       "party_id":fx.customer_id.to_string()}}}),
    )
    .await;
    match call {
        mcp::Outcome::Response(v) => {
            assert_eq!(v["result"]["isError"], json!(false), "{v}");
            let text = v["result"]["content"][0]["text"].as_str().unwrap();
            assert!(text.contains("\"citation\""), "{text}");
        }
        mcp::Outcome::Ignored => panic!("tools/call ignored"),
    }

    // Denial agrees too: an auditor calling an Act-only preview gets a
    // structured denial through the same channel.
    let auditor = sup::member_user(&fx, "EXTERNAL_AUDITOR", &["ledger:read"]).await;
    let actx = sup::member_tctx(&fx, auditor, &["ledger:read"]);
    let denied = mcp::dispatch(
        &fx.harness.registry,
        &actx,
        None,
        &json!({"jsonrpc":"2.0","id":3,"method":"tools/call",
                "params":{"name":"sme.preview_record_payment","arguments":{}}}),
    )
    .await;
    match denied {
        mcp::Outcome::Response(v) => {
            assert_eq!(v["result"]["isError"], json!(true), "{v}");
        }
        mcp::Outcome::Ignored => panic!("tools/call ignored"),
    }
    // And the auditor's tools/list omits it.
    let auditor_list = mcp::dispatch(
        &fx.harness.registry,
        &actx,
        None,
        &json!({"jsonrpc":"2.0","id":4,"method":"tools/list"}),
    )
    .await;
    match auditor_list {
        mcp::Outcome::Response(v) => {
            let names: Vec<&str> = v["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t["name"].as_str().unwrap())
                .collect();
            assert!(
                !names.iter().any(|n| n.starts_with("sme.preview_")),
                "auditor listed previews: {names:?}"
            );
        }
        mcp::Outcome::Ignored => panic!("tools/list ignored"),
    }
}
