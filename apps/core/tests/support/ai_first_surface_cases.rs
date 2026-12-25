//! Shared proofs for Done for you, undo and "Looks right" (roadmap phase 3d,
//! requirements 1.1 to 1.8), for Needs you (3e) and for the AI activity log
//! (3f, requirements 6.1 to 6.6) and for Coming up and the autonomy settings
//! (3g, requirements 4.1 to 4.5 and 5.1 to 5.6) and for in-app notifications
//! (3h, requirements 8.1 to 8.5), `.kiro/specs/ai-first-surface/`.
//! Included by BOTH
//! `tests/ai_first_surface_db.rs` (any Postgres, no Docker; it runs Properties
//! 11, 13 and 15 as proptests) and `tests-container/tests/ai_first_surface.rs`
//! (Docker suite; it runs the same case functions over a fixed corpus, and the
//! draft and dispute compensators on the full SME fixture).
//!
//! Every case drives the real thing against a tenant provisioned from the real
//! migrations: the AI write goes through `act_gate::submit_journal` under the
//! "Routine on its own" preset (so the approval, its POLICY step, the recorded
//! decision and the consumed receipt are the gate's own), and Undo and
//! "Looks right" are the public `activity` functions.

#![allow(dead_code)]

#[path = "journal_reverse_cases.rs"]
pub mod jr;

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use core_lib::auth::TenantContext;
use core_lib::copilot::conversations::fanout::Fanout;
use core_lib::copilot::conversations::record_context;
use core_lib::copilot::conversations::runner::{RunnerEngine, StartRunRequest};
use core_lib::copilot::conversations::store as conv_store;
use core_lib::copilot::conversations::types::{ContextRef, RunMode, TriggerKind};
use core_lib::copilot::engine::{CopilotFailure, SUGGESTION_TYPE_JOURNAL_ENTRY};
use core_lib::copilot::models::Suggestion;
use core_lib::copilot::store as copilot_store;
use core_lib::copilot::suggestions;
use core_lib::db::DbRegistry;
use core_lib::finance::authorization::{self, ResolvedExecutionContext};
use core_lib::finance::commands::error::CommandError;
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::copilot::act_gate::{self, ActVerdict, Origin};
use core_lib::finance::copilot::activity::{
    self, Cursor, Filter, Position as LogPosition, Scan, CHANNELS,
};
use core_lib::finance::copilot::presets;
use core_lib::finance::reporting::coming_up::{self, Clock};
use core_lib::finance::workflow::autonomy::{self, ApplyPreset};
use core_lib::finance::workflow::inbox;
use core_lib::finance::workflow::needs_you::{self, Position};
use core_lib::finance::workflow::service as workflow_service;
use core_lib::finance::workflow::types::{
    ApprovalStepDecision, NewApproval, NewPolicyRule, NewPolicySet, PolicyEffect,
};
use core_lib::render::format_money;
use core_lib::workspaces::OWNER_SCOPES;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseBackend, Statement, TransactionTrait};
use serde_json::{json, Value as Json};
use uuid::Uuid;

pub use jr::{date, OPEN_A, OPEN_B};

/// The Routine cap, in whole currency units. Journals of at most this many
/// ten-thousandths of a unit (`CAP_UNITS`) post on their own; larger ones wait.
pub const CAP: &str = "1000.0000";
pub const CAP_UNITS: u64 = 10_000_000;

/// One person with their resolved context and the token context the AI lane
/// resolves from.
pub struct Member {
    pub user: Uuid,
    pub ctx: ResolvedExecutionContext,
    pub tctx: TenantContext,
}

/// Who calls: the owner and a finance manager can adjust journals, a clerk
/// cannot, and `Blind` is another member whose token holds no `ledger:read`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    Owner,
    Manager,
    Clerk,
    Blind,
}

pub struct World {
    pub env: jr::Env,
    pub owner: Member,
    pub manager: Member,
    pub clerk: Member,
    pub blind: Member,
    /// Approvals the AI gate let through on its own, in the order written.
    pub done: Mutex<Vec<Uuid>>,
    /// A service principal of the workspace, registered on first use.
    pub worker: tokio::sync::OnceCell<ResolvedExecutionContext>,
}

impl World {
    pub fn member(&self, who: Who) -> &Member {
        match who {
            Who::Owner => &self.owner,
            Who::Manager => &self.manager,
            Who::Clerk => &self.clerk,
            Who::Blind => &self.blind,
        }
    }
}

fn tctx_for(env: &jr::Env, user: Uuid, scopes: &[&str]) -> TenantContext {
    TenantContext {
        user_id: user.to_string(),
        tenant_id: env.ctx.tenant_id().to_string(),
        schema_name: env.schema.clone(),
        scopes: scopes.iter().map(|s| s.to_string()).collect(),
    }
}

async fn member(reg: &DbRegistry, env: &jr::Env, user: Uuid, token: &[&str]) -> Member {
    let tctx = tctx_for(env, user, token);
    let ctx = resolve(reg, env, &tctx).await;
    Member { user, ctx, tctx }
}

async fn resolve(
    reg: &DbRegistry,
    env: &jr::Env,
    tctx: &TenantContext,
) -> ResolvedExecutionContext {
    authorization::resolve_rest(
        reg,
        tctx,
        &authorization::RequestSelection {
            entity_id: Some(env.entity_id),
            book_id: Some(env.book_id),
            correlation_id: Some("ai-first-surface".into()),
            causation_id: None,
        },
    )
    .await
    .expect("context resolves")
}

/// Let unused claims lapse, as they would with time, so a long run of cases is
/// not stopped by the bound on issued claims per principal.
pub async fn let_unused_claims_lapse(reg: &DbRegistry) {
    reg.catalog
        .execute_unprepared(
            "UPDATE global_catalog.authorization_claims SET state = 'EXPIRED' \
             WHERE state = 'ISSUED'",
        )
        .await
        .expect("claims lapse");
}

/// Provision one tenant: the journal-reversal fixture (chart, calendar, owner,
/// clerk), the canonical lane switched on, a finance manager, a member whose
/// token carries no read scope, and the Routine preset with a cap of 1000.
pub async fn provision(reg: &DbRegistry, tenant_id: Uuid, schema: &str) -> World {
    let env = jr::provision_env(reg, tenant_id, schema).await;
    reg.tenant_pool
        .execute_unprepared(&format!(
            "UPDATE \"{schema}\".legal_entity_profile SET migration_state = 'ACTIVE'"
        ))
        .await
        .expect("activate the canonical lane");

    let owner_user = env.ctx.principal().id();
    let clerk_user = env.clerk.principal().id();
    let manager_user = Uuid::new_v4();
    let blind_user = Uuid::new_v4();
    let scopes = OWNER_SCOPES
        .iter()
        .map(|s| format!("'{s}'"))
        .collect::<Vec<_>>()
        .join(",");
    for (user, first) in [(manager_user, "Mara"), (blind_user, "Bo")] {
        reg.catalog
            .execute_unprepared(&format!(
                "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
                 VALUES ('{user}','{user}@surface.test','!external-auth','{first}','Member')"
            ))
            .await
            .expect("member user");
        reg.catalog
            .execute_unprepared(&format!(
                "INSERT INTO global_catalog.entity_memberships (entity_id,user_id,role,granted_scopes) \
                 VALUES ('{}','{user}','FINANCE_MANAGER',ARRAY[{scopes}]::text[])",
                env.entity_id
            ))
            .await
            .expect("member membership");
    }

    let owner = member(reg, &env, owner_user, OWNER_SCOPES).await;
    let manager = member(reg, &env, manager_user, OWNER_SCOPES).await;
    let clerk = member(reg, &env, clerk_user, OWNER_SCOPES).await;
    // A member of the workspace whose token carries no read scope.
    let blind = member(reg, &env, blind_user, &["copilot:write"]).await;
    assert!(
        !blind.ctx.has_scope("ledger:read"),
        "the blind member must not hold ledger:read"
    );
    assert!(owner.ctx.has_capability("journal:adjust"));
    assert!(manager.ctx.has_capability("journal:adjust"));
    assert!(!clerk.ctx.has_capability("journal:adjust"));

    let world = World {
        env,
        owner,
        manager,
        clerk,
        blind,
        done: Mutex::new(Vec::new()),
        worker: tokio::sync::OnceCell::new(),
    };
    install_policy(
        reg,
        &world,
        presets::routine_on_its_own(CAP, "USD").expect("preset"),
    )
    .await;
    world
}

pub async fn install_policy(
    reg: &DbRegistry,
    world: &World,
    set: core_lib::finance::workflow::types::NewPolicySet,
) {
    let exec = workflow_service::upsert_policy_set(
        reg,
        &world.owner.ctx,
        &format!("policy-{}", Uuid::new_v4()),
        set,
    )
    .await
    .expect("policy set installs");
    let (Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. }) = exec;
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
}

// ---------------------------------------------------------------------------
// database helpers
// ---------------------------------------------------------------------------

async fn json_rows(reg: &DbRegistry, sql: &str) -> Vec<Json> {
    let wrapped = format!("SELECT to_jsonb(t)::text AS j FROM ({sql}) t");
    let rows = reg
        .tenant_pool
        .query_all(Statement::from_string(DatabaseBackend::Postgres, wrapped))
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
    rows.iter()
        .map(|r| serde_json::from_str(&r.try_get::<String>("", "j").unwrap()).unwrap())
        .collect()
}

pub async fn count(reg: &DbRegistry, world: &World, table_and_where: &str) -> i64 {
    let s = &world.env.schema;
    json_rows(
        reg,
        &format!("SELECT COUNT(*) AS n FROM \"{s}\".{table_and_where}"),
    )
    .await[0]["n"]
        .as_i64()
        .unwrap()
}

/// Everything an undo or a review could touch, taken together, so a refused
/// attempt can be proven to have written nothing.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Snapshot {
    journals: i64,
    lines: i64,
    events: i64,
    followups: i64,
    undo_receipts: i64,
    ack_receipts: i64,
    compensator_receipts: i64,
}

pub async fn snapshot(reg: &DbRegistry, world: &World) -> Snapshot {
    Snapshot {
        journals: count(reg, world, "book_journals").await,
        lines: count(reg, world, "book_journal_lines").await,
        events: count(reg, world, "events").await,
        followups: count(reg, world, "ai_activity_followups").await,
        undo_receipts: count(
            reg,
            world,
            "command_receipts WHERE operation = 'agent.activity.undo'",
        )
        .await,
        ack_receipts: count(
            reg,
            world,
            "command_receipts WHERE operation = 'agent.activity.acknowledge'",
        )
        .await,
        compensator_receipts: count(
            reg,
            world,
            "command_receipts WHERE operation = 'journal.reverse'",
        )
        .await,
    }
}

/// The original's header and lines as stored: byte-identical before and after
/// means nothing rewrote them.
async fn stored(reg: &DbRegistry, world: &World, journal_id: Uuid) -> String {
    let s = &world.env.schema;
    let header = json_rows(
        reg,
        &format!("SELECT * FROM \"{s}\".book_journals WHERE id = '{journal_id}'"),
    )
    .await;
    let lines = json_rows(
        reg,
        &format!(
            "SELECT * FROM \"{s}\".book_journal_lines WHERE journal_id = '{journal_id}' ORDER BY ordinal"
        ),
    )
    .await;
    json!({"header": header, "lines": lines}).to_string()
}

async fn reversals_of(reg: &DbRegistry, world: &World, journal_id: Uuid) -> Vec<Uuid> {
    let s = &world.env.schema;
    json_rows(
        reg,
        &format!("SELECT id FROM \"{s}\".book_journals WHERE reversal_of = '{journal_id}'"),
    )
    .await
    .iter()
    .map(|r| Uuid::parse_str(r["id"].as_str().unwrap()).unwrap())
    .collect()
}

async fn followups_of(reg: &DbRegistry, world: &World, approval_id: Uuid) -> Vec<(String, Uuid)> {
    let s = &world.env.schema;
    json_rows(
        reg,
        &format!(
            "SELECT kind, actor_user_id FROM \"{s}\".ai_activity_followups \
             WHERE approval_id = '{approval_id}' ORDER BY kind"
        ),
    )
    .await
    .iter()
    .map(|r| {
        (
            r["kind"].as_str().unwrap().to_string(),
            Uuid::parse_str(r["actor_user_id"].as_str().unwrap()).unwrap(),
        )
    })
    .collect()
}

// ---------------------------------------------------------------------------
// the AI writes
// ---------------------------------------------------------------------------

/// How a generated AI write ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Under the cap, over REST or MCP: the policy decides, nobody clicks.
    AllowedByPolicy(Channel),
    /// Under the cap but a person's click decided it (a chat proposal).
    ApprovedByPerson,
    /// Over the cap: waits for a person.
    Held,
    /// Dated in a closed period: refused by policy.
    Refused,
    /// An account that does not exist: stopped before any approval.
    Failed,
    /// A person's own approval request that borrows the AI marker and the
    /// policy decider, with nobody to decide it by policy.
    Forged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Rest,
    Mcp,
}

/// A journal payload. Every call gets its own description: identical live
/// requests share one approval by design, and each write here is its own attempt.
pub fn payload(units: u64, on: &str, debit: &str, credit: &str) -> Json {
    let amount = format_money(&Decimal::new(units as i64, 4));
    json!({
        "description": format!("copilot gate journal {}", Uuid::new_v4()),
        "value_date": on,
        "lines": [
            {"account_number": debit, "debit": amount, "credit": "0.0000"},
            {"account_number": credit, "debit": "0.0000", "credit": amount}
        ]
    })
}

/// What a gate dispatch left behind.
#[derive(Debug, Clone)]
pub struct Written {
    pub approval_id: Uuid,
    pub journal_id: Uuid,
    pub units: u64,
}

/// One AI journal that the policy allows on its own, through the real gate.
pub async fn write(
    reg: &DbRegistry,
    world: &World,
    units: u64,
    channel: Channel,
    on: &str,
) -> Written {
    let units = units.clamp(1, CAP_UNITS);
    let out = act_gate::submit_journal(
        reg,
        &world.owner.tctx,
        "submit_journal_entry",
        &payload(units, on, "1000", "4000"),
        None,
        match channel {
            Channel::Rest => Origin::Rest,
            Channel::Mcp => Origin::Mcp,
        },
    )
    .await
    .expect("the gate runs");
    assert_eq!(out.verdict, ActVerdict::Committed, "{out:?}");
    let approval_id = out.approval_id.expect("an approval");
    let journal_id =
        core_lib::finance::posting::journal_identity(&out.command_id.expect("a command"));
    world.done.lock().unwrap().push(approval_id);
    Written {
        approval_id,
        journal_id,
        units,
    }
}

/// One AI journal carrying a tax snapshot, which the policy allows on its own.
pub async fn write_taxed(reg: &DbRegistry, world: &World, units: u64) -> Written {
    let units = units.clamp(1, CAP_UNITS);
    let mut body = payload(units, OPEN_A, "1000", "4000");
    body["lines"][0]["tax"] = json!({"code": "GST18", "rate": "18.0000", "role": "TAX_PAYABLE"});
    let out = act_gate::submit_journal(
        reg,
        &world.owner.tctx,
        "post_taxed_entry",
        &body,
        None,
        Origin::Rest,
    )
    .await
    .expect("the gate runs");
    assert_eq!(out.verdict, ActVerdict::Committed, "{out:?}");
    let approval_id = out.approval_id.expect("an approval");
    let journal_id =
        core_lib::finance::posting::journal_identity(&out.command_id.expect("a command"));
    world.done.lock().unwrap().push(approval_id);
    Written {
        approval_id,
        journal_id,
        units,
    }
}

/// Run one generated outcome. Returns the approval it left, if any, and whether
/// the read must list it.
pub async fn run_outcome(
    reg: &DbRegistry,
    world: &World,
    outcome: Outcome,
    units: u64,
) -> (Option<Uuid>, bool) {
    let owner = &world.owner.tctx;
    match outcome {
        Outcome::AllowedByPolicy(channel) => {
            let w = write(reg, world, units, channel, OPEN_A).await;
            (Some(w.approval_id), true)
        }
        Outcome::ApprovedByPerson => {
            let out = act_gate::submit_journal(
                reg,
                owner,
                "submit_journal_entry",
                &payload(units.clamp(1, CAP_UNITS), OPEN_A, "1000", "4000"),
                Some(Uuid::new_v4()),
                Origin::Human,
            )
            .await
            .expect("the gate runs");
            assert_eq!(out.verdict, ActVerdict::Committed, "{out:?}");
            (out.approval_id, false)
        }
        Outcome::Held => {
            let out = act_gate::submit_journal(
                reg,
                owner,
                "submit_journal_entry",
                &payload(CAP_UNITS + 1 + units % 1_000, OPEN_A, "1000", "4000"),
                None,
                Origin::Rest,
            )
            .await
            .expect("the gate runs");
            assert_eq!(out.verdict, ActVerdict::Held, "{out:?}");
            (out.approval_id, false)
        }
        Outcome::Refused => {
            let out = act_gate::submit_journal(
                reg,
                owner,
                "submit_journal_entry",
                &payload(units.clamp(1, CAP_UNITS), jr::CLOSED_DATE, "1000", "4000"),
                None,
                Origin::Mcp,
            )
            .await
            .expect("the gate runs");
            assert_eq!(out.verdict, ActVerdict::Denied, "{out:?}");
            (out.approval_id, false)
        }
        Outcome::Failed => {
            let out = act_gate::submit_journal(
                reg,
                owner,
                "submit_journal_entry",
                &payload(units.clamp(1, CAP_UNITS), OPEN_A, "9999", "4000"),
                None,
                Origin::Rest,
            )
            .await
            .expect("the gate runs");
            assert_ne!(out.verdict, ActVerdict::Committed, "{out:?}");
            (out.approval_id, false)
        }
        Outcome::Forged => {
            let approval = forged_approval(reg, world).await;
            (Some(approval), false)
        }
    }
}

/// A person's own approval request carrying the AI reference and a policy
/// decider, then approved by a person: neither marker is the gate's record.
async fn forged_approval(reg: &DbRegistry, world: &World) -> Uuid {
    use core_lib::finance::workflow::types::NewApproval;
    let nonce = Uuid::new_v4().as_u128() as i64 & 0x7fff_ffff_ffff;
    let digest = format!("{:064x}", Uuid::new_v4().as_u128());
    let exec = workflow_service::request_approval(
        reg,
        &world.owner.ctx,
        &format!("forged-{}", Uuid::new_v4()),
        NewApproval {
            operation: "journal.post".into(),
            contract_version: 1,
            bound_digest: digest,
            source_kind: None,
            source_id: None,
            source_version: None,
            amount: Some("1.0000".into()),
            currency: Some("USD".into()),
            beneficiary_id: None,
            beneficiary_revision: None,
            policy_versions: json!({"policy_decision_id": Uuid::new_v4().to_string()}),
            approver_spec: json!({"kind": "any_member", "quorum": 1, "sod": "none", "decider": "policy"}),
            ttl_secs: Some(600),
            impact_preview: json!({}),
            proposal_ref: Some(format!("copilot:{}", Uuid::new_v4())),
            request_nonce: nonce.max(1),
            create_work_item: false,
            book_id: Some(world.env.book_id),
        },
    )
    .await
    .expect("the forged request is accepted as an ordinary request");
    let (Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. }) = exec;
    Uuid::parse_str(
        receipt.result.as_ref().unwrap()["approval_id"]
            .as_str()
            .unwrap(),
    )
    .unwrap()
}

// ---------------------------------------------------------------------------
// the read
// ---------------------------------------------------------------------------

pub async fn page(
    reg: &DbRegistry,
    world: &World,
    who: Who,
    limit: usize,
    cursor: Option<Cursor>,
) -> Json {
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        world.env.schema
    ))
    .await
    .expect("search_path");
    let out = activity::done_for_you(&tx, reg, &world.member(who).ctx, limit, cursor)
        .await
        .expect("done_for_you reads");
    tx.commit().await.expect("commit");
    out
}

/// Every item the read lists for `who`, paging with `limit`, newest first.
pub async fn list_all(reg: &DbRegistry, world: &World, who: Who, limit: usize) -> (Vec<Json>, i64) {
    let mut items = Vec::new();
    let mut cursor = None;
    loop {
        let out = page(reg, world, who, limit, cursor).await;
        items.extend(out["items"].as_array().unwrap().iter().cloned());
        match out["next_cursor"].as_str() {
            Some(raw) => cursor = Some(Cursor::parse(raw).expect("a cursor the read wrote")),
            None => return (items, out["unreviewed"].as_i64().unwrap()),
        }
    }
}

fn ids_of(items: &[Json]) -> Vec<Uuid> {
    items
        .iter()
        .map(|i| Uuid::parse_str(i["approval_id"].as_str().unwrap()).unwrap())
        .collect()
}

// ---------------------------------------------------------------------------
// Property 11: done-for-you membership
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct MembershipCase {
    pub steps: Vec<(Outcome, u64)>,
    pub page: usize,
}

/// An approval is listed iff it is an AI approval decided by a POLICY step and
/// consumed by a succeeded receipt. Over generated outcomes (policy-allowed over
/// REST and MCP, approved by a person, held, refused, failed, and a forged
/// request that borrows the markers), the read lists exactly the policy-allowed
/// ones, accumulated across cases, newest first, with no gap or duplicate under
/// any page size, and a member who cannot read the ledger sees nothing.
pub async fn p11_membership(reg: &DbRegistry, world: &World, case: &MembershipCase) {
    let before = snapshot(reg, world).await;
    let mut wanted_now = Vec::new();
    for (outcome, units) in &case.steps {
        let (approval, listed) = run_outcome(reg, world, *outcome, *units).await;
        if listed {
            wanted_now.push(approval.expect("an approval"));
        }
    }
    let expected: BTreeSet<Uuid> = world.done.lock().unwrap().iter().copied().collect();
    let (items, _) = list_all(reg, world, Who::Owner, case.page).await;
    let listed = ids_of(&items);
    let distinct: BTreeSet<Uuid> = listed.iter().copied().collect();
    assert_eq!(
        listed.len(),
        distinct.len(),
        "a duplicate across pages: {listed:?}"
    );
    assert_eq!(
        distinct, expected,
        "the read lists exactly the policy-allowed writes"
    );
    assert!(wanted_now.iter().all(|a| distinct.contains(a)));
    let at: Vec<&str> = items
        .iter()
        .map(|i| i["requested_at"].as_str().unwrap())
        .collect();
    assert!(at.windows(2).all(|w| w[0] >= w[1]), "newest first: {at:?}");
    for item in &items {
        assert_eq!(item["state"], json!("done"), "{item}");
        assert_eq!(
            item["rule"]["outcome_words"],
            json!("Done on its own"),
            "{item}"
        );
        assert!(
            item["readable"]["headline"]
                .as_str()
                .is_some_and(|h| !h.is_empty()),
            "{item}"
        );
        assert!(
            matches!(item["channel"].as_str(), Some("REST" | "MCP")),
            "{item}"
        );
        assert_eq!(item["undo"]["available"], json!(true), "{item}");
    }
    // The same page size does not change the answer.
    let (again, _) = list_all(reg, world, Who::Owner, 1).await;
    assert_eq!(ids_of(&again), listed);
    let (nothing, count) = list_all(reg, world, Who::Blind, 5).await;
    assert!(
        nothing.is_empty() && count == 0,
        "a member with no read scope sees nothing"
    );
    // Listing writes nothing.
    let after = snapshot(reg, world).await;
    assert_eq!(after.followups, before.followups);
    let posted = case
        .steps
        .iter()
        .filter(|(o, _)| matches!(o, Outcome::AllowedByPolicy(_) | Outcome::ApprovedByPerson))
        .count();
    assert_eq!(after.journals - before.journals, posted as i64);
}

// ---------------------------------------------------------------------------
// Property 13: undo once, by state
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    Default,
    OpenB,
    Closed,
    Uncovered,
}

impl When {
    fn date(self) -> Option<core_lib::finance::context::AccountingDate> {
        match self {
            When::Default => None,
            When::OpenB => Some(date(OPEN_B)),
            When::Closed => Some(date(jr::CLOSED_DATE)),
            When::Uncovered => Some(date(jr::UNCOVERED_DATE)),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Call {
    pub who: Who,
    pub when: When,
    /// Calls that share a slot share an idempotency key.
    pub slot: usize,
}

#[derive(Debug, Clone)]
pub struct UndoCase {
    pub units: u64,
    pub tax: bool,
    /// A person reversed the journal themselves before any undo.
    pub separately: bool,
    pub calls: Vec<Call>,
}

pub async fn undo_call(
    reg: &DbRegistry,
    world: &World,
    who: Who,
    key: &str,
    approval_id: Uuid,
    when: When,
) -> Result<(bool, Json), CommandError> {
    let_unused_claims_lapse(reg).await;
    let execution =
        activity::undo(reg, &world.member(who).ctx, key, approval_id, when.date()).await?;
    Ok(match execution {
        Execution::Committed { receipt, .. } => (false, receipt.result.expect("a result")),
        Execution::Replay { receipt, .. } => (true, receipt.result.expect("a result")),
    })
}

/// What the rules say an undo call does, from the model alone.
#[derive(Debug)]
enum Expect {
    Refused,
    Replay(Json),
    Done,
    Already,
}

struct Model {
    compensated: bool,
    by_undo: bool,
    receipts: HashMap<usize, (Who, When, Json)>,
    tax: bool,
}

impl Model {
    fn expect(&self, call: &Call) -> Expect {
        if let Some((who, when, first)) = self.receipts.get(&call.slot) {
            return if *who == call.who && *when == call.when {
                Expect::Replay(first.clone())
            } else {
                Expect::Refused
            };
        }
        if call.who == Who::Blind {
            return Expect::Refused;
        }
        if self.compensated {
            return Expect::Already;
        }
        if call.who == Who::Clerk || self.tax || matches!(call.when, When::Closed | When::Uncovered)
        {
            return Expect::Refused;
        }
        Expect::Done
    }
}

/// Undo is once, by the state of the records. For generated interleavings of
/// undo calls by generated members with generated keys and dates (refused dates
/// followed by retries, a key reused by the same or another member, a journal a
/// person already reversed, a journal that carries tax): there is at most one
/// compensating effect per approval; an UNDONE follow-up exists only if the
/// record is compensated by an undo; every call after compensation under a new
/// key answers "already undone" and writes nothing; a refused attempt writes
/// nothing; a member without the compensator's capability changes nothing; and
/// the original's rows are byte-identical throughout.
pub async fn p13_undo_once(reg: &DbRegistry, world: &World, case: &UndoCase) {
    let w = if case.tax {
        write_taxed(reg, world, case.units).await
    } else {
        write(reg, world, case.units, Channel::Rest, OPEN_A).await
    };
    let tag = Uuid::new_v4().simple().to_string();
    let original = stored(reg, world, w.journal_id).await;
    let mut model = Model {
        compensated: false,
        by_undo: false,
        receipts: HashMap::new(),
        tax: case.tax,
    };
    if case.separately && !case.tax {
        let_unused_claims_lapse(reg).await;
        jr::reverse(
            reg,
            &world.owner.ctx,
            &format!("manual-{tag}"),
            w.journal_id,
            None,
            None,
        )
        .await
        .expect("a person reverses the journal themselves");
        model.compensated = true;
    }
    let mut ever_undone_by: Option<Uuid> = None;
    for (i, call) in case.calls.iter().enumerate() {
        let key = format!("undo-{tag}-{}", call.slot);
        let before = snapshot(reg, world).await;
        let expected = model.expect(call);
        let got = undo_call(reg, world, call.who, &key, w.approval_id, call.when).await;
        let after = snapshot(reg, world).await;
        let context = format!("call {i} {call:?} expected {expected:?}: {got:?}");
        match expected {
            Expect::Refused => {
                got.as_ref().expect_err(&context);
                assert_eq!(after, before, "a refused attempt writes nothing: {context}");
            }
            Expect::Replay(first) => {
                let (replayed, result) = got.as_ref().unwrap_or_else(|e| panic!("{context}: {e}"));
                assert!(*replayed, "{context}");
                assert_eq!(result, &first, "{context}");
                assert_eq!(after, before, "a replay writes nothing: {context}");
            }
            Expect::Already => {
                let (replayed, result) = got.as_ref().unwrap_or_else(|e| panic!("{context}: {e}"));
                assert!(!replayed, "{context}");
                assert_eq!(result["already"], json!(true), "{context}");
                let state = if model.by_undo {
                    "undone"
                } else {
                    "reversed_separately"
                };
                assert_eq!(result["state"], json!(state), "{context}");
                assert_eq!(after.journals, before.journals, "{context}");
                assert_eq!(after.lines, before.lines, "{context}");
                assert_eq!(after.events, before.events, "{context}");
                assert_eq!(after.followups, before.followups, "{context}");
                assert_eq!(
                    after.compensator_receipts, before.compensator_receipts,
                    "{context}"
                );
                model
                    .receipts
                    .insert(call.slot, (call.who, call.when, result.clone()));
            }
            Expect::Done => {
                let (replayed, result) = got.as_ref().unwrap_or_else(|e| panic!("{context}: {e}"));
                assert!(!replayed, "{context}");
                assert_eq!(result["already"], json!(false), "{context}");
                assert_eq!(result["state"], json!("undone"), "{context}");
                assert_eq!(
                    result["by"],
                    json!(world.member(call.who).user.to_string()),
                    "{context}"
                );
                assert_eq!(after.journals - before.journals, 1, "{context}");
                assert_eq!(after.followups - before.followups, 1, "{context}");
                assert_eq!(
                    after.compensator_receipts - before.compensator_receipts,
                    1,
                    "{context}"
                );
                model.compensated = true;
                model.by_undo = true;
                ever_undone_by = Some(world.member(call.who).user);
                model
                    .receipts
                    .insert(call.slot, (call.who, call.when, result.clone()));
            }
        }
        // The invariants hold after every call.
        let reversals = reversals_of(reg, world, w.journal_id).await;
        assert_eq!(reversals.len(), usize::from(model.compensated), "{context}");
        let follow = followups_of(reg, world, w.approval_id).await;
        match ever_undone_by {
            Some(user) => assert_eq!(follow, vec![("UNDONE".to_string(), user)], "{context}"),
            None => assert!(follow.is_empty(), "{context}: {follow:?}"),
        }
        assert_eq!(
            stored(reg, world, w.journal_id).await,
            original,
            "{context}"
        );
    }

    // The read tells the same story from the records.
    let (items, _) = list_all(reg, world, Who::Owner, 200).await;
    let item = items
        .iter()
        .find(|i| i["approval_id"] == json!(w.approval_id.to_string()))
        .expect("the write is still listed");
    let state = match (model.compensated, model.by_undo) {
        (false, _) => "done",
        (true, true) => "undone",
        (true, false) => "reversed_separately",
    };
    assert_eq!(item["state"], json!(state), "{item}");
    assert_eq!(
        item["undo"]["available"],
        json!(!model.compensated && !case.tax),
        "{item}"
    );
    if model.by_undo {
        let reversal = reversals_of(reg, world, w.journal_id).await;
        assert_eq!(
            item["undone"]["record"]["id"],
            json!(reversal[0].to_string()),
            "{item}"
        );
        assert_eq!(
            item["undone"]["by"]["user_id"],
            json!(ever_undone_by.unwrap().to_string())
        );
    }
    if case.tax {
        assert_eq!(
            item["undo"]["reason"],
            json!("journal_carries_tax"),
            "{item}"
        );
    }
}

// ---------------------------------------------------------------------------
// Property 15: "Looks right" is append-only and once
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct AckCall {
    pub who: Who,
    pub slot: usize,
    pub target: usize,
}

#[derive(Debug, Clone)]
pub struct AckCase {
    pub writes: usize,
    pub calls: Vec<AckCall>,
}

pub async fn ack_call(
    reg: &DbRegistry,
    world: &World,
    who: Who,
    key: &str,
    approval_id: Uuid,
) -> Result<(bool, Json), CommandError> {
    let execution = activity::acknowledge(reg, &world.member(who).ctx, key, approval_id).await?;
    Ok(match execution {
        Execution::Committed { receipt, .. } => (false, receipt.result.expect("a result")),
        Execution::Replay { receipt, .. } => (true, receipt.result.expect("a result")),
    })
}

/// For generated sequences of acknowledge calls by generated members with
/// generated keys (a key reused by the same or another member, a call by a
/// member who cannot read the ledger): exactly one REVIEWED row exists per
/// approval, with the first caller as actor; later calls change nothing and
/// report the first; the unreviewed count drops by one per reviewed item and
/// the item stays listed; and the stored follow-up cannot be updated or
/// deleted.
pub async fn p15_acknowledge_once(reg: &DbRegistry, world: &World, case: &AckCase) {
    let writes: Vec<Written> = {
        let mut out = Vec::new();
        for i in 0..case.writes.max(1) {
            out.push(write(reg, world, 1_000 + i as u64, Channel::Mcp, OPEN_A).await);
        }
        out
    };
    let tag = Uuid::new_v4().simple().to_string();
    let mut reviewers: HashMap<usize, Who> = HashMap::new();
    let mut receipts: HashMap<usize, (Who, usize, Json)> = HashMap::new();
    let (_, unreviewed_before) = list_all(reg, world, Who::Owner, 50).await;
    for (i, call) in case.calls.iter().enumerate() {
        let target = call.target % writes.len();
        let approval = writes[target].approval_id;
        let key = format!("ack-{tag}-{}", call.slot);
        let before = snapshot(reg, world).await;
        let got = ack_call(reg, world, call.who, &key, approval).await;
        let after = snapshot(reg, world).await;
        let context = format!("call {i} {call:?}: {got:?}");
        if let Some((who, was, first)) = receipts.get(&call.slot) {
            if *who == call.who && *was == target {
                let (replayed, result) = got.as_ref().unwrap_or_else(|e| panic!("{context}: {e}"));
                assert!(*replayed, "{context}");
                assert_eq!(result, first, "{context}");
            } else {
                got.as_ref().expect_err(&context);
            }
            assert_eq!(after, before, "{context}");
        } else if call.who == Who::Blind {
            let err = got.as_ref().expect_err(&context);
            assert_eq!(err.code(), "RESOURCE_NOT_FOUND", "{context}");
            assert_eq!(after, before, "{context}");
        } else {
            let (replayed, result) = got.as_ref().unwrap_or_else(|e| panic!("{context}: {e}"));
            assert!(!replayed, "{context}");
            let first = !reviewers.contains_key(&target);
            assert_eq!(result["already"], json!(!first), "{context}");
            let reviewer = *reviewers.entry(target).or_insert(call.who);
            assert_eq!(
                result["by"],
                json!(world.member(reviewer).user.to_string()),
                "{context}"
            );
            assert_eq!(
                after.followups - before.followups,
                i64::from(first),
                "{context}"
            );
            assert_eq!(after.journals, before.journals, "{context}");
            receipts.insert(call.slot, (call.who, target, result.clone()));
        }
    }
    for (target, written) in writes.iter().enumerate() {
        let follow = followups_of(reg, world, written.approval_id).await;
        match reviewers.get(&target) {
            Some(who) => assert_eq!(
                follow,
                vec![("REVIEWED".to_string(), world.member(*who).user)]
            ),
            None => assert!(follow.is_empty(), "{follow:?}"),
        }
    }
    // Reviewed items stay listed, as reviewed, and leave the unreviewed count.
    let (items, unreviewed) = list_all(reg, world, Who::Manager, 50).await;
    let reviewed_now: BTreeSet<Uuid> = reviewers.keys().map(|t| writes[*t].approval_id).collect();
    for item in &items {
        let id = Uuid::parse_str(item["approval_id"].as_str().unwrap()).unwrap();
        if reviewed_now.contains(&id) {
            assert_eq!(item["state"], json!("reviewed"), "{item}");
            assert!(item["reviewed"]["by"]["user_id"].is_string(), "{item}");
        }
    }
    assert_eq!(unreviewed, unreviewed_before - reviewed_now.len() as i64);
    // The row is append-only: neither an update nor a delete gets through.
    if let Some(first) = writes
        .iter()
        .find(|w| reviewed_now.contains(&w.approval_id))
    {
        let s = &world.env.schema;
        for sql in [
            format!(
                "UPDATE \"{s}\".ai_activity_followups SET actor_user_id = actor_user_id \
                 WHERE approval_id = '{}'",
                first.approval_id
            ),
            format!(
                "DELETE FROM \"{s}\".ai_activity_followups WHERE approval_id = '{}'",
                first.approval_id
            ),
        ] {
            let err = reg
                .tenant_pool
                .execute_unprepared(&sql)
                .await
                .expect_err("the follow-up is append-only");
            assert!(err.to_string().contains("append_only_violation"), "{err}");
        }
    }
}

// ---------------------------------------------------------------------------
// examples that are not properties
// ---------------------------------------------------------------------------

pub fn corpus_membership() -> Vec<MembershipCase> {
    let every = [
        Outcome::AllowedByPolicy(Channel::Rest),
        Outcome::AllowedByPolicy(Channel::Mcp),
        Outcome::ApprovedByPerson,
        Outcome::Held,
        Outcome::Refused,
        Outcome::Failed,
        Outcome::Forged,
    ];
    let mut cases: Vec<MembershipCase> = every
        .iter()
        .enumerate()
        .map(|(i, o)| MembershipCase {
            steps: vec![(*o, 1_000 + i as u64)],
            page: 1 + i,
        })
        .collect();
    cases.push(MembershipCase {
        steps: every.iter().map(|o| (*o, 25_000)).collect(),
        page: 2,
    });
    cases
}

pub fn corpus_undo() -> Vec<UndoCase> {
    let call = |who, when, slot| Call { who, when, slot };
    vec![
        // A person undoes it; a second person and a repeat are told it is done.
        UndoCase {
            units: 12_345,
            tax: false,
            separately: false,
            calls: vec![
                call(Who::Owner, When::Default, 0),
                call(Who::Manager, When::Default, 1),
                call(Who::Owner, When::Default, 0),
                call(Who::Clerk, When::OpenB, 2),
                call(Who::Blind, When::Default, 3),
            ],
        },
        // A refused date is retried under a new key; a clerk cannot undo.
        UndoCase {
            units: 99,
            tax: false,
            separately: false,
            calls: vec![
                call(Who::Clerk, When::Default, 0),
                call(Who::Manager, When::Closed, 1),
                call(Who::Manager, When::Uncovered, 2),
                call(Who::Manager, When::OpenB, 3),
                call(Who::Owner, When::Default, 4),
                call(Who::Owner, When::OpenB, 3),
            ],
        },
        // A person reversed it themselves: it reads "reversed separately".
        UndoCase {
            units: 4_000_000,
            tax: false,
            separately: true,
            calls: vec![
                call(Who::Owner, When::Default, 0),
                call(Who::Clerk, When::Default, 1),
                call(Who::Blind, When::Default, 2),
            ],
        },
        // A journal that carries tax is not undone here.
        UndoCase {
            units: 500,
            tax: true,
            separately: false,
            calls: vec![
                call(Who::Owner, When::Default, 0),
                call(Who::Manager, When::OpenB, 1),
            ],
        },
        // A key reused by another person is refused and changes nothing.
        UndoCase {
            units: 77,
            tax: false,
            separately: false,
            calls: vec![
                call(Who::Owner, When::Default, 0),
                call(Who::Manager, When::Default, 0),
                call(Who::Owner, When::OpenB, 0),
            ],
        },
    ]
}

pub fn corpus_ack() -> Vec<AckCase> {
    let call = |who, slot, target| AckCall { who, slot, target };
    vec![
        AckCase {
            writes: 2,
            calls: vec![
                call(Who::Owner, 0, 0),
                call(Who::Manager, 1, 0),
                call(Who::Manager, 2, 1),
                call(Who::Owner, 0, 0),
                call(Who::Blind, 3, 1),
                call(Who::Clerk, 0, 1),
                call(Who::Clerk, 4, 1),
            ],
        },
        AckCase {
            writes: 1,
            calls: vec![
                call(Who::Blind, 0, 0),
                call(Who::Clerk, 1, 0),
                call(Who::Owner, 2, 0),
            ],
        },
    ]
}

/// A service principal is refused as a non-person by both commands, even when
/// its membership grants every scope, and nothing is written.
pub async fn a_service_principal_cannot_undo_or_acknowledge(reg: &DbRegistry, world: &World) {
    let w = write(reg, world, 321, Channel::Rest, OPEN_A).await;
    let principal = core_lib::finance::identity::register_service_principal(
        reg,
        world.owner.user,
        world.env.entity_id,
        "surface-worker",
        &["ledger:read".into(), "ledger:write".into()],
        "vault://kv/test/surface-worker",
        None,
    )
    .await
    .expect("service principal");
    let worker = authorization::adapters::resolve_worker(
        reg,
        principal.id,
        world.owner.ctx.tenant_id(),
        &authorization::RequestSelection {
            entity_id: Some(world.env.entity_id),
            book_id: Some(world.env.book_id),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("worker resolves");
    assert!(matches!(
        worker.principal(),
        authorization::Principal::ServicePrincipal(_)
    ));
    let before = snapshot(reg, world).await;
    let err = activity::undo(reg, &worker, "worker-undo", w.approval_id, None)
        .await
        .expect_err("a service principal cannot undo");
    assert_eq!((err.code(), err.reason()), ("FORBIDDEN", "person_required"));
    let err = activity::acknowledge(reg, &worker, "worker-ack", w.approval_id)
        .await
        .expect_err("a service principal cannot acknowledge");
    assert_eq!((err.code(), err.reason()), ("FORBIDDEN", "person_required"));
    assert_eq!(snapshot(reg, world).await, before);
    assert!(followups_of(reg, world, w.approval_id).await.is_empty());
}

/// A person cannot make an item read "Undone" by borrowing another person's
/// key: the second call is refused, the follow-up is the first person's, and
/// the compensating record is untouched.
pub async fn a_borrowed_key_changes_nothing(reg: &DbRegistry, world: &World) {
    let w = write(reg, world, 654, Channel::Mcp, OPEN_A).await;
    let key = format!("borrowed-{}", Uuid::new_v4());
    let (_, first) = undo_call(reg, world, Who::Owner, &key, w.approval_id, When::Default)
        .await
        .expect("the owner undoes it");
    assert_eq!(first["already"], json!(false));
    let before = snapshot(reg, world).await;
    for who in [Who::Manager, Who::Clerk] {
        let err = undo_call(reg, world, who, &key, w.approval_id, When::Default)
            .await
            .expect_err("another person's key is refused");
        assert_eq!(err.code(), "FORBIDDEN", "{err:?}");
        assert_eq!(err.reason(), "cross_actor_receipt", "{err:?}");
    }
    assert_eq!(snapshot(reg, world).await, before);
    let follow = followups_of(reg, world, w.approval_id).await;
    assert_eq!(follow, vec![("UNDONE".to_string(), world.owner.user)]);
    // Acknowledging with the same key is a different operation: no clash.
    let (_, acked) = ack_call(reg, world, Who::Manager, &key, w.approval_id)
        .await
        .expect("a review under the same text is its own command");
    assert_eq!(acked["already"], json!(false));
}

/// A crash between the compensator and the follow-up: the record is
/// compensated, the item reads "Reversed separately", nothing is lost, and a
/// retry with the same key completes the follow-up so it reads "Undone". The
/// fault is an INSERT trigger on the follow-up table that raises, dropped
/// before the retry.
pub async fn a_failure_between_the_compensator_and_the_follow_up_is_completed_by_a_retry(
    reg: &DbRegistry,
    world: &World,
) {
    let s = &world.env.schema;
    let w = write(reg, world, 888, Channel::Rest, OPEN_A).await;
    reg.tenant_pool
        .execute_unprepared(&format!(
            "CREATE OR REPLACE FUNCTION \"{s}\".inject_followup_fault() RETURNS trigger \
             LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'injected_followup_fault'; END $$; \
             CREATE TRIGGER inject_followup_fault BEFORE INSERT ON \"{s}\".ai_activity_followups \
             FOR EACH ROW EXECUTE FUNCTION \"{s}\".inject_followup_fault();"
        ))
        .await
        .expect("fault installed");
    let key = format!("crash-{}", Uuid::new_v4());
    let err = undo_call(reg, world, Who::Owner, &key, w.approval_id, When::Default)
        .await
        .expect_err("the follow-up fails");
    assert!(
        err.to_string().contains("injected_followup_fault"),
        "{err:?}"
    );
    reg.tenant_pool
        .execute_unprepared(&format!(
            "DROP TRIGGER inject_followup_fault ON \"{s}\".ai_activity_followups; \
             DROP FUNCTION \"{s}\".inject_followup_fault();"
        ))
        .await
        .expect("fault removed");

    // The journal is reversed, once; the read says so without claiming "Undone".
    assert_eq!(reversals_of(reg, world, w.journal_id).await.len(), 1);
    assert!(followups_of(reg, world, w.approval_id).await.is_empty());
    let (items, _) = list_all(reg, world, Who::Owner, 200).await;
    let item = items
        .iter()
        .find(|i| i["approval_id"] == json!(w.approval_id.to_string()))
        .expect("listed");
    assert_eq!(item["state"], json!("reversed_separately"), "{item}");
    assert_eq!(item["undo"]["available"], json!(false), "{item}");

    // Another person's click now only reports it, and writes nothing.
    let before = snapshot(reg, world).await;
    let (_, other) = undo_call(
        reg,
        world,
        Who::Manager,
        &format!("other-{key}"),
        w.approval_id,
        When::Default,
    )
    .await
    .expect("already");
    assert_eq!(other["already"], json!(true));
    assert_eq!(other["state"], json!("reversed_separately"));
    assert_eq!(snapshot(reg, world).await.followups, before.followups);

    // A retry with the first key completes the record of the undo.
    let (replayed, done) = undo_call(reg, world, Who::Owner, &key, w.approval_id, When::Default)
        .await
        .expect("the retry completes");
    assert!(!replayed);
    assert_eq!(done["already"], json!(false), "{done}");
    assert_eq!(done["state"], json!("undone"), "{done}");
    assert_eq!(reversals_of(reg, world, w.journal_id).await.len(), 1);
    assert_eq!(
        followups_of(reg, world, w.approval_id).await,
        vec![("UNDONE".to_string(), world.owner.user)]
    );
    let (items, _) = list_all(reg, world, Who::Owner, 200).await;
    let item = items
        .iter()
        .find(|i| i["approval_id"] == json!(w.approval_id.to_string()))
        .expect("listed");
    assert_eq!(item["state"], json!("undone"), "{item}");
    assert_eq!(
        item["undone"]["by"]["user_id"],
        json!(world.owner.user.to_string())
    );
    // And the retry is itself replayable.
    let (replayed, again) = undo_call(reg, world, Who::Owner, &key, w.approval_id, When::Default)
        .await
        .expect("replay");
    assert!(replayed);
    assert_eq!(again, done);
}

/// "Looks right" is a permanent write, so seeing an item is not enough: a
/// member whose token holds `ledger:read` but not `ledger:write` (an external
/// auditor, a narrowed token) is refused with the scope named and nothing is
/// written, while the same person with the write scope can review it, and the
/// refused attempt did not use up the item's one review.
pub async fn looks_right_needs_write_authority(reg: &DbRegistry, world: &World) {
    let w = write(reg, world, 777, Channel::Mcp, OPEN_A).await;
    let reader = member(reg, &world.env, world.manager.user, &["ledger:read"]).await;
    assert!(reader.ctx.has_scope("ledger:read") && !reader.ctx.has_scope("ledger:write"));
    let before = snapshot(reg, world).await;
    let err = activity::acknowledge(reg, &reader.ctx, "reader-ack", w.approval_id)
        .await
        .expect_err("a read-only member cannot review");
    assert_eq!(
        (err.code(), err.reason()),
        ("FORBIDDEN", "scope:ledger:write")
    );
    assert_eq!(snapshot(reg, world).await, before);
    assert!(followups_of(reg, world, w.approval_id).await.is_empty());
    let (_, reviewed) = ack_call(reg, world, Who::Manager, "writer-ack", w.approval_id)
        .await
        .expect("the same person with write authority reviews it");
    assert_eq!(reviewed["already"], json!(false), "{reviewed}");
    assert_eq!(
        followups_of(reg, world, w.approval_id).await,
        vec![("REVIEWED".to_string(), world.manager.user)]
    );
}

/// Undo takes effect once however many people click at the same moment. Several
/// members undo the same item at once, each under their own key, round after
/// round: every call succeeds (the losers of the race to the reversal-once
/// index are told it is already undone, never refused), exactly one answers
/// "done" and that is the one the `UNDONE` follow-up names, there is one
/// reversing journal, and the original's rows are untouched.
pub async fn concurrent_undo_takes_effect_once(reg: &DbRegistry, world: &World) {
    for round in 0..8 {
        let w = write(reg, world, 2_000 + round, Channel::Mcp, OPEN_A).await;
        let before = stored(reg, world, w.journal_id).await;
        let tag = Uuid::new_v4().simple().to_string();
        // Claims lapse before the clicks, not during them: a lapse mid-flight
        // would expire another caller's claim and make the race about claims.
        let_unused_claims_lapse(reg).await;
        let click = |who: Who, i: usize| {
            let key = format!("race-{tag}-{i}");
            async move {
                let got = activity::undo(reg, &world.member(who).ctx, &key, w.approval_id, None)
                    .await
                    .map(|execution| match execution {
                        Execution::Committed { receipt, .. }
                        | Execution::Replay { receipt, .. } => receipt.result.expect("a result"),
                    });
                (who, got)
            }
        };
        let (a, b, c, d) = tokio::join!(
            click(Who::Owner, 0),
            click(Who::Manager, 1),
            click(Who::Owner, 2),
            click(Who::Manager, 3)
        );
        let results = [a, b, c, d];
        let mut done = Vec::new();
        for (who, got) in results {
            let result = got.unwrap_or_else(|e| panic!("round {round}: {who:?}: {e}"));
            if result["already"] == json!(false) {
                done.push(who);
            }
        }
        assert_eq!(done.len(), 1, "round {round}: {done:?}");
        assert_eq!(reversals_of(reg, world, w.journal_id).await.len(), 1);
        assert_eq!(
            followups_of(reg, world, w.approval_id).await,
            vec![("UNDONE".to_string(), world.member(done[0]).user)],
            "round {round}"
        );
        assert_eq!(stored(reg, world, w.journal_id).await, before);
    }
}

/// What is not done for you cannot be undone or acknowledged: an unknown id, a
/// held write, a person's own approval and a forged one are all "not found",
/// and nothing is written.
pub async fn what_is_not_done_for_you_is_not_found(reg: &DbRegistry, world: &World) {
    let before = snapshot(reg, world).await;
    let mut ids = vec![Uuid::new_v4()];
    for outcome in [Outcome::Held, Outcome::ApprovedByPerson, Outcome::Forged] {
        let (approval, _) = run_outcome(reg, world, outcome, 1_000).await;
        ids.extend(approval);
    }
    let after_writes = snapshot(reg, world).await;
    for id in ids {
        let err = undo_call(
            reg,
            world,
            Who::Owner,
            &format!("nf-{id}"),
            id,
            When::Default,
        )
        .await
        .expect_err("not done for you");
        assert_eq!(err.code(), "RESOURCE_NOT_FOUND", "{id}: {err:?}");
        let err = ack_call(reg, world, Who::Owner, &format!("nf-{id}"), id)
            .await
            .expect_err("not done for you");
        assert_eq!(err.code(), "RESOURCE_NOT_FOUND", "{id}: {err:?}");
    }
    assert_eq!(snapshot(reg, world).await, after_writes);
    assert!(after_writes.journals >= before.journals);
}

// ===========================================================================
// Needs you, the held-approval guard and the suggestion lifecycle (roadmap
// phase 3e, requirements 2.1 to 2.10)
// ===========================================================================

/// One page of Needs you for `who`, read as that member in a read transaction.
pub async fn needs_you_page(
    reg: &DbRegistry,
    world: &World,
    who: Who,
    limit: usize,
    cursor: Option<Position>,
) -> Json {
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        world.env.schema
    ))
    .await
    .expect("search_path");
    let out = needs_you::needs_you(&tx, reg, &world.member(who).ctx, limit, cursor)
        .await
        .expect("needs_you reads");
    tx.commit().await.expect("commit");
    out
}

/// Every item Needs you lists for `who`, paging with `limit`, and the count.
pub async fn needs_you_all(
    reg: &DbRegistry,
    world: &World,
    who: Who,
    limit: usize,
) -> (Vec<Json>, i64) {
    let mut items = Vec::new();
    let mut cursor = None;
    loop {
        let out = needs_you_page(reg, world, who, limit, cursor).await;
        items.extend(out["items"].as_array().unwrap().iter().cloned());
        match out["next_cursor"].as_str() {
            Some(raw) => cursor = Some(Position::parse(raw).expect("a cursor the read wrote")),
            None => return (items, out["count"].as_i64().unwrap()),
        }
    }
}

fn item_for<'a>(items: &'a [Json], key: &str) -> Option<&'a Json> {
    items.iter().find(|i| i["key"] == json!(key))
}

// ---------------------------------------------------------------------------
// Property 9: held AI approvals are not approvable
// ---------------------------------------------------------------------------

/// How an AI write came to be held for a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    /// Over the Routine cap, over REST.
    Rest,
    /// Over the Routine cap, over MCP.
    Mcp,
    /// A person's own chat click under a separation-of-duties rule: the
    /// requester cannot decide it, so it is held for someone else.
    ChatSod,
}

#[derive(Debug, Clone)]
pub struct HeldCase {
    pub holds: Vec<(Held, u64)>,
    pub deciders: Vec<Who>,
}

/// A set under which a journal needs a person other than the requester.
fn separation_of_duties_policy() -> NewPolicySet {
    NewPolicySet {
        name: presets::review_everything().name,
        description: None,
        default_effect: PolicyEffect::RequireApproval,
        rules: vec![NewPolicyRule {
            rule_key: "journals-need-another-person".into(),
            name: "A journal needs a person other than the requester".into(),
            ordinal: 1,
            effect: PolicyEffect::RequireApproval,
            condition: json!([{"op": "command_in", "values": ["journal.post"]}]),
            approval_spec: Some(json!({"quorum": 1, "sod": "requester_neq_approver"})),
        }],
        activate: true,
    }
}

/// A set under which every journal needs an approver who can adjust journals.
fn adjusters_only_policy() -> NewPolicySet {
    NewPolicySet {
        name: presets::review_everything().name,
        description: None,
        default_effect: PolicyEffect::RequireApproval,
        rules: vec![NewPolicyRule {
            rule_key: "journals-need-an-adjuster".into(),
            name: "A journal needs a person who can adjust journals".into(),
            ordinal: 1,
            effect: PolicyEffect::RequireApproval,
            condition: json!([{"op": "command_in", "values": ["journal.post"]}]),
            approval_spec: Some(
                json!({"kind": "capability", "capability": "journal:adjust", "quorum": 1, "sod": "none"}),
            ),
        }],
        activate: true,
    }
}

async fn restore_routine(reg: &DbRegistry, world: &World) {
    install_policy(
        reg,
        world,
        presets::routine_on_its_own(CAP, "USD").expect("preset"),
    )
    .await;
}

/// One held AI approval, through the real gate.
async fn hold(reg: &DbRegistry, world: &World, kind: Held, units: u64) -> Uuid {
    let owner = &world.owner.tctx;
    let_unused_claims_lapse(reg).await;
    let out = match kind {
        Held::Rest | Held::Mcp => act_gate::submit_journal(
            reg,
            owner,
            "submit_journal_entry",
            &payload(CAP_UNITS + 1 + units % 1_000, OPEN_A, "1000", "4000"),
            None,
            if kind == Held::Rest {
                Origin::Rest
            } else {
                Origin::Mcp
            },
        )
        .await
        .expect("the gate runs"),
        Held::ChatSod => {
            install_policy(reg, world, separation_of_duties_policy()).await;
            let out = act_gate::submit_journal(
                reg,
                owner,
                "submit_journal_entry",
                &payload(units.clamp(1, CAP_UNITS), OPEN_A, "1000", "4000"),
                Some(Uuid::new_v4()),
                Origin::Human,
            )
            .await
            .expect("the gate runs");
            restore_routine(reg, world).await;
            out
        }
    };
    assert_eq!(out.verdict, ActVerdict::Held, "{kind:?}: {out:?}");
    out.approval_id.expect("a held write has an approval")
}

/// What a refused APPROVE must leave untouched: the approval's state and
/// version, its steps, and every command receipt.
async fn approval_facts(reg: &DbRegistry, world: &World, id: Uuid) -> Json {
    let s = &world.env.schema;
    json_rows(
        reg,
        &format!(
            "SELECT a.state::text AS state, a.row_version, a.decided_at, \
                    (SELECT COUNT(*) FROM \"{s}\".approval_steps x WHERE x.approval_id = a.approval_id) AS steps, \
                    (SELECT COUNT(*) FROM \"{s}\".command_receipts) AS receipts, \
                    (SELECT COUNT(*) FROM \"{s}\".events) AS events \
             FROM \"{s}\".approvals a WHERE a.approval_id = '{id}'"
        ),
    )
    .await
    .remove(0)
}

fn decide_key(tag: &str) -> String {
    format!("p9-{tag}-{}", Uuid::new_v4())
}

/// Property 9: for generated held AI approvals (REST, MCP, and a chat click held
/// by separation of duties) and generated deciders, `workflow.approval.decide`
/// with APPROVE is refused `FORBIDDEN ai_write_has_no_executor` and the
/// approval, its steps, the receipts and the ledger are unchanged; Needs you
/// lists the approval once, as Reject only (or, for the requester under a
/// separation-of-duties rule, with nothing to decide), never with an Approve;
/// and REJECT by a person who may decide it succeeds.
pub async fn p9_held_ai_approvals_are_not_approvable(
    reg: &DbRegistry,
    world: &World,
    case: &HeldCase,
) {
    let mut held = Vec::new();
    for (kind, units) in &case.holds {
        held.push((*kind, hold(reg, world, *kind, *units).await));
    }
    for (kind, id) in &held {
        let row = approval_facts(reg, world, *id).await;
        assert_eq!(row["state"], json!("REQUESTED"), "{kind:?}");
        let facts = &json_rows(
            reg,
            &format!(
                "SELECT approver_spec, proposal_ref, work_item_id FROM \"{}\".approvals WHERE approval_id = '{id}'",
                world.env.schema
            ),
        )
        .await[0];
        assert!(
            facts["proposal_ref"]
                .as_str()
                .is_some_and(|r| r.starts_with("copilot:")),
            "{facts}"
        );
        if *kind == Held::ChatSod {
            assert_eq!(
                facts["approver_spec"]["sod"],
                json!("requester_neq_approver"),
                "the chat hold is a separation-of-duties hold: {facts}"
            );
        }
        let work_item = facts["work_item_id"]
            .as_str()
            .expect("a held write has a work item");

        for who in &case.deciders {
            let member = world.member(*who);
            let before = approval_facts(reg, world, *id).await;
            let err = workflow_service::decide_approval_command(
                reg,
                &member.ctx,
                &decide_key("approve"),
                *id,
                ApprovalStepDecision::Approve,
                None,
            )
            .await
            .expect_err("a held AI approval cannot be approved");
            assert_eq!(
                (err.code(), err.reason()),
                ("FORBIDDEN", "ai_write_has_no_executor"),
                "{kind:?} by {who:?}"
            );
            assert_eq!(
                approval_facts(reg, world, *id).await,
                before,
                "{kind:?} by {who:?}: a refused APPROVE wrote something"
            );

            let (items, _) = needs_you_all(reg, world, *who, 7).await;
            let key = format!("approval:{id}");
            let rows: Vec<&Json> = items.iter().filter(|i| i["key"] == json!(key)).collect();
            if *who == Who::Blind {
                // No `ledger:read`: the activity log's visibility rule decides
                // the whole row (requirement 6.4), so the held journal, its
                // lines and its rule are not shown to this member at all.
                assert!(rows.is_empty(), "{kind:?}: shown without ledger:read");
                assert!(item_for(&items, &format!("work_item:{work_item}")).is_none());
                continue;
            }
            assert_eq!(rows.len(), 1, "{kind:?} by {who:?}: listed once");
            let decide = &rows[0]["decide"];
            let requester_under_sod = *kind == Held::ChatSod && *who == Who::Owner;
            if requester_under_sod {
                assert_eq!(decide["kind"], json!("none"), "{decide}");
                assert_eq!(decide["why"], json!(needs_you::SOD_WHY));
            } else {
                assert_eq!(decide["kind"], json!("reject_only"), "{decide}");
                assert_eq!(decide["why"], json!(needs_you::HELD_AI_WHY));
                assert_eq!(decide["reject"]["via"], json!("workflow.approval.decide"));
                assert_eq!(decide["reject"]["id"], json!(id.to_string()));
                assert_eq!(
                    decide["ask_copilot"],
                    json!({"kind": "ai_action", "id": id.to_string()}),
                    "{decide}"
                );
            }
            assert!(
                item_for(&items, &format!("work_item:{work_item}")).is_none(),
                "the work item is the approval's row, not a second one"
            );
            assert_eq!(rows[0]["waiting_reason"]["code"], json!("policy_hold"));
        }
    }
    // REJECT keeps working for a person who may decide it, and the item leaves.
    for (kind, id) in &held {
        let done = workflow_service::decide_approval_command(
            reg,
            &world.manager.ctx,
            &decide_key("reject"),
            *id,
            ApprovalStepDecision::Reject,
            Some("not now".into()),
        )
        .await
        .unwrap_or_else(|e| panic!("{kind:?}: a person can reject a held AI write: {e}"));
        let (Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. }) = done;
        assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{kind:?}: {receipt:?}");
        assert_eq!(
            approval_facts(reg, world, *id).await["state"],
            json!("REJECTED")
        );
        for who in &case.deciders {
            let (items, _) = needs_you_all(reg, world, *who, 50).await;
            assert!(
                item_for(&items, &format!("approval:{id}")).is_none(),
                "a rejected approval leaves Needs you"
            );
        }
    }
}

pub fn corpus_held() -> Vec<HeldCase> {
    vec![
        HeldCase {
            holds: vec![(Held::Rest, 10), (Held::Mcp, 20)],
            deciders: vec![Who::Owner, Who::Manager, Who::Clerk, Who::Blind],
        },
        HeldCase {
            holds: vec![(Held::ChatSod, 5_000)],
            deciders: vec![Who::Owner, Who::Manager, Who::Clerk, Who::Blind],
        },
        HeldCase {
            holds: vec![(Held::Mcp, 999), (Held::ChatSod, 1), (Held::Rest, 3)],
            deciders: vec![Who::Manager, Who::Owner],
        },
    ]
}

/// An approval that is not an AI write is still approved and rejected over the
/// command exactly as before, and one that only borrows the AI reference is made
/// un-approvable, never approvable: the guard only ever refuses.
pub async fn the_guard_leaves_ordinary_approvals_alone(reg: &DbRegistry, world: &World) {
    let request = |proposal_ref: Option<String>| NewApproval {
        operation: "journal.post".into(),
        contract_version: 1,
        bound_digest: format!("{:064x}", Uuid::new_v4().as_u128()),
        source_kind: None,
        source_id: None,
        source_version: None,
        amount: Some("1.0000".into()),
        currency: Some("USD".into()),
        beneficiary_id: None,
        beneficiary_revision: None,
        policy_versions: json!({}),
        approver_spec: json!({"kind": "any_member", "quorum": 1, "sod": "none"}),
        ttl_secs: Some(600),
        impact_preview: json!({}),
        proposal_ref,
        request_nonce: (Uuid::new_v4().as_u128() as i64 & 0x7fff_ffff_ffff).max(1),
        create_work_item: false,
        book_id: Some(world.env.book_id),
    };
    let made = |exec: Execution| {
        let (Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. }) = exec;
        Uuid::parse_str(
            receipt.result.as_ref().unwrap()["approval_id"]
                .as_str()
                .unwrap(),
        )
        .unwrap()
    };
    let ordinary = made(
        workflow_service::request_approval(
            reg,
            &world.owner.ctx,
            &format!("ord-{}", Uuid::new_v4()),
            request(None),
        )
        .await
        .expect("an ordinary approval request"),
    );
    let done = workflow_service::decide_approval_command(
        reg,
        &world.manager.ctx,
        &decide_key("ordinary"),
        ordinary,
        ApprovalStepDecision::Approve,
        None,
    )
    .await
    .expect("an ordinary approval can be approved");
    let (Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. }) = done;
    assert_eq!(receipt.state.as_str(), "SUCCEEDED");
    assert_eq!(
        approval_facts(reg, world, ordinary).await["state"],
        json!("APPROVED")
    );

    let borrowed = made(
        workflow_service::request_approval(
            reg,
            &world.owner.ctx,
            &format!("borrowed-{}", Uuid::new_v4()),
            request(Some(format!("copilot:{}", Uuid::new_v4()))),
        )
        .await
        .expect("a request that borrows the AI reference"),
    );
    let before = approval_facts(reg, world, borrowed).await;
    let err = workflow_service::decide_approval_command(
        reg,
        &world.manager.ctx,
        &decide_key("borrowed"),
        borrowed,
        ApprovalStepDecision::Approve,
        None,
    )
    .await
    .expect_err("the borrowed reference makes it un-approvable");
    assert_eq!(
        (err.code(), err.reason()),
        ("FORBIDDEN", "ai_write_has_no_executor")
    );
    assert_eq!(approval_facts(reg, world, borrowed).await, before);
    workflow_service::decide_approval_command(
        reg,
        &world.manager.ctx,
        &decide_key("borrowed-reject"),
        borrowed,
        ApprovalStepDecision::Reject,
        None,
    )
    .await
    .expect("and it can still be rejected");
    // The gate's own decide, which never goes through the command, is not
    // guarded: an approval carrying the AI reference is decided by it as before.
    let gate_path = made(
        workflow_service::request_approval(
            reg,
            &world.owner.ctx,
            &format!("gate-{}", Uuid::new_v4()),
            request(Some(format!("copilot:{}", Uuid::new_v4()))),
        )
        .await
        .expect("an AI-referenced request"),
    );
    workflow_service::decide_approval(
        reg,
        &world.manager.ctx,
        &decide_key("gate"),
        gate_path,
        ApprovalStepDecision::Approve,
        None,
    )
    .await
    .expect("the gate's own decide is unchanged");
    assert_eq!(
        approval_facts(reg, world, gate_path).await["state"],
        json!("APPROVED")
    );
}

// ---------------------------------------------------------------------------
// Property 6: Needs you isolation
// ---------------------------------------------------------------------------

/// What a person left waiting in a conversation or an automatic run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Proposal {
    /// A chat proposal still waiting.
    ChatPending,
    /// A chat proposal its owner already rejected.
    ChatResolved,
    /// An automatic run that drafted a change and waits for review.
    TriggerAwaiting,
    /// An automatic run that failed.
    TriggerFailed,
}

#[derive(Debug, Clone, Copy)]
pub struct ProposalStep {
    /// Which of the two workspaces.
    pub workspace: usize,
    pub owner: Who,
    pub shape: Proposal,
}

#[derive(Debug, Clone)]
pub struct IsolationCase {
    pub steps: Vec<ProposalStep>,
}

/// The keys each member of each workspace must see among the proposal and
/// automatic-run rows, accumulated across cases (the worlds are shared).
#[derive(Default)]
pub struct Expected(pub Mutex<HashMap<(usize, usize), BTreeSet<String>>>);

fn who_index(who: Who) -> usize {
    match who {
        Who::Owner => 0,
        Who::Manager => 1,
        Who::Clerk => 2,
        Who::Blind => 3,
    }
}

async fn automation(reg: &DbRegistry, world: &World) -> Uuid {
    let id = Uuid::new_v4();
    reg.tenant_pool
        .execute_unprepared(&format!(
            "INSERT INTO \"{s}\".agent_automations \
             (automation_id, tenant_id, entity_id, name, profile_id, worker_principal_id, \
              schedule_kind, action_kind, max_runs, created_by_kind, created_by_id) \
             VALUES ('{id}', '{tenant}', '{entity}', 'p6-{id}', 'agent.ap_specialist', \
                     '{id}', 'NONE', 'NONE', 100, 'USER', '{owner}')",
            s = world.env.schema,
            tenant = world.owner.ctx.tenant_id(),
            entity = world.env.entity_id,
            owner = world.owner.user,
        ))
        .await
        .expect("an automation row");
    id
}

async fn park_proposal(reg: &DbRegistry, tctx: &TenantContext, run: Uuid) -> Uuid {
    park_proposal_until(
        reg,
        tctx,
        run,
        chrono::Utc::now() + chrono::Duration::hours(1),
    )
    .await
}

async fn park_proposal_until(
    reg: &DbRegistry,
    tctx: &TenantContext,
    run: Uuid,
    expires_at: chrono::DateTime<chrono::Utc>,
) -> Uuid {
    let call = conv_store::create_tool_call(reg, tctx, run, "journal.post", None, json!({}))
        .await
        .expect("a tool call");
    conv_store::create_write_proposal(
        reg,
        tctx,
        run,
        conv_store::NewProposal {
            tool_call_id: call.id,
            tool: "journal.post".into(),
            payload: json!({}),
            target: Some(json!({"preview": {
                "headline": "Post a journal",
                "amount": "5.0000",
                "currency": "USD",
            }})),
            expires_at: Some(expires_at),
        },
    )
    .await
    .expect("a proposal")
    .id
}

/// Create one proposal-ish thing for `step`'s owner and return the key Needs you
/// must list for them, if any.
async fn leave_waiting(reg: &DbRegistry, world: &World, step: &ProposalStep) -> Option<String> {
    let tctx = &world.member(step.owner).tctx;
    match step.shape {
        Proposal::ChatPending | Proposal::ChatResolved => {
            let convo = conv_store::create_conversation(reg, tctx, Some("needs you"))
                .await
                .expect("a conversation");
            let run = conv_store::create_run(
                reg,
                tctx,
                convo.id,
                conv_store::NewRun {
                    mode: RunMode::Act,
                    provider_id: None,
                    model_id: None,
                    step_budget: 4,
                    tool_call_budget: 4,
                    token_budget: None,
                    deadline: None,
                    idempotency_key: None,
                    profile: None,
                },
            )
            .await
            .expect("a run");
            let proposal = park_proposal(reg, tctx, run.id).await;
            reg.tenant_pool
                .execute_unprepared(&format!(
                    "UPDATE \"{}\".ai_runs SET status = 'awaiting_approval', updated_at = NOW() \
                     WHERE id = '{}'",
                    world.env.schema, run.id
                ))
                .await
                .expect("the run parks awaiting approval");
            if step.shape == Proposal::ChatResolved {
                conv_store::resolve_proposal(reg, tctx, proposal, false)
                    .await
                    .expect("the proposal resolves");
                None
            } else {
                Some(format!("proposal:{proposal}"))
            }
        }
        Proposal::TriggerAwaiting | Proposal::TriggerFailed => {
            let (run, _) = conv_store::create_trigger_run(
                reg,
                tctx,
                conv_store::NewTriggerRun {
                    automation_id: automation(reg, world).await,
                    kind: TriggerKind::DocumentRegistered,
                    entity_id: world.env.entity_id,
                    subject: json!({}),
                    dedupe_key: format!("p6-{}", Uuid::new_v4()),
                },
            )
            .await
            .expect("a trigger run");
            let status = if step.shape == Proposal::TriggerAwaiting {
                park_proposal(reg, tctx, run.id).await;
                "awaiting_approval"
            } else {
                "failed"
            };
            reg.tenant_pool
                .execute_unprepared(&format!(
                    "UPDATE \"{}\".ai_runs SET status = '{status}', updated_at = NOW() \
                     WHERE id = '{}'",
                    world.env.schema, run.id
                ))
                .await
                .expect("the run state");
            Some(format!("trigger:{}", run.id))
        }
    }
}

/// Property 6: for generated workspaces, members, conversations and proposals,
/// no chat or trigger proposal of user A appears for user B, and nothing appears
/// across workspaces. Each member of each workspace reads exactly the proposal
/// and automatic-run rows they own (a chat proposal still waiting, an automatic
/// run waiting for review or failed), as one row each: a trigger run's own
/// proposal is its run's row, not a second chat row.
pub async fn p6_needs_you_isolation(
    reg: &DbRegistry,
    worlds: [&World; 2],
    expected: &Expected,
    case: &IsolationCase,
) {
    for step in &case.steps {
        let world = worlds[step.workspace];
        let_unused_claims_lapse(reg).await;
        if let Some(key) = leave_waiting(reg, world, step).await {
            expected
                .0
                .lock()
                .unwrap()
                .entry((step.workspace, who_index(step.owner)))
                .or_default()
                .insert(key);
        }
    }
    let want = expected.0.lock().unwrap().clone();
    for (w, world) in worlds.iter().enumerate() {
        for who in [Who::Owner, Who::Manager, Who::Clerk, Who::Blind] {
            let (items, count) = needs_you_all(reg, world, who, 3).await;
            assert_eq!(count as usize, {
                let (all, _) = needs_you_all(reg, world, who, 200).await;
                all.len()
            });
            let seen: BTreeSet<String> = items
                .iter()
                .filter(|i| matches!(i["kind"].as_str(), Some("chat_proposal" | "trigger_run")))
                .map(|i| i["key"].as_str().unwrap().to_string())
                .collect();
            let own = want.get(&(w, who_index(who))).cloned().unwrap_or_default();
            assert_eq!(
                seen, own,
                "workspace {w}, {who:?}: exactly their own proposals and automatic runs"
            );
            let keys: Vec<&str> = items.iter().map(|i| i["key"].as_str().unwrap()).collect();
            let distinct: BTreeSet<&&str> = keys.iter().collect();
            assert_eq!(keys.len(), distinct.len(), "a row twice: {keys:?}");
        }
    }
}

pub fn corpus_isolation() -> Vec<IsolationCase> {
    let step = |workspace, owner, shape| ProposalStep {
        workspace,
        owner,
        shape,
    };
    vec![
        IsolationCase {
            steps: vec![
                step(0, Who::Owner, Proposal::ChatPending),
                step(0, Who::Manager, Proposal::ChatPending),
                step(1, Who::Owner, Proposal::ChatPending),
            ],
        },
        IsolationCase {
            steps: vec![
                step(0, Who::Owner, Proposal::TriggerAwaiting),
                step(0, Who::Clerk, Proposal::TriggerFailed),
                step(1, Who::Manager, Proposal::TriggerAwaiting),
                step(0, Who::Manager, Proposal::ChatResolved),
            ],
        },
        IsolationCase {
            steps: vec![
                step(1, Who::Blind, Proposal::ChatPending),
                step(0, Who::Blind, Proposal::TriggerFailed),
            ],
        },
    ]
}

// ---------------------------------------------------------------------------
// Property 10: suggestion lifecycle
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct SuggestionCall {
    pub who: Who,
    pub accept: bool,
    pub target: usize,
    /// Calls that share a slot (and a person and a suggestion) share a key.
    pub slot: usize,
    /// Run this call at the same time as the next one.
    pub with_next: bool,
}

#[derive(Debug, Clone)]
pub struct SuggestionCase {
    pub suggestions: usize,
    pub calls: Vec<SuggestionCall>,
}

struct Pending {
    id: Uuid,
    tag: String,
}

async fn suggest(reg: &DbRegistry, world: &World, units: u64) -> Pending {
    suggest_body(
        reg,
        world,
        payload(units.clamp(1, CAP_UNITS), OPEN_A, "1000", "4000"),
    )
    .await
}

async fn suggest_body(reg: &DbRegistry, world: &World, body: Json) -> Pending {
    let tag = body["description"].as_str().unwrap().to_string();
    let saved = copilot_store::save_suggestion(
        reg,
        &world.owner.tctx,
        Suggestion::pending(SUGGESTION_TYPE_JOURNAL_ENTRY, body, None),
    )
    .await
    .expect("a pending suggestion");
    Pending {
        id: saved.id.expect("an id"),
        tag,
    }
}

async fn suggestion_status(reg: &DbRegistry, world: &World, id: Uuid) -> String {
    json_rows(
        reg,
        &format!(
            "SELECT status FROM \"{}\".ai_suggestions WHERE id = '{id}'",
            world.env.schema
        ),
    )
    .await[0]["status"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn journals_for(reg: &DbRegistry, world: &World, tag: &str) -> i64 {
    count(
        reg,
        world,
        &format!("book_journals WHERE description = '{tag}'"),
    )
    .await
}

/// A held approval or a posted journal exists for this suggestion's gate run, under
/// any of the attempts the accept has spent or is on.
async fn gate_ran(reg: &DbRegistry, world: &World, p: &Pending) -> bool {
    journals_for(reg, world, &p.tag).await > 0
        || count(
            reg,
            world,
            &format!("approvals WHERE {}", accept_refs(reg, world, p).await),
        )
        .await
            > 0
}

/// The approvals' `proposal_ref` filter naming every attempt the accept of this
/// suggestion has made so far.
async fn accept_refs(reg: &DbRegistry, world: &World, p: &Pending) -> String {
    let tenant = world.owner.ctx.tenant_id().to_string();
    let attempts = attempts_spent(reg, world, p.id).await;
    let refs: Vec<String> = (0..=attempts)
        .map(|attempt| {
            let exec = suggestions::execution_id(&tenant, p.id, attempt as i32);
            format!("'copilot:{exec}'")
        })
        .collect();
    format!("proposal_ref IN ({})", refs.join(","))
}

/// How many accept attempts have been spent on a suggestion.
async fn attempts_spent(reg: &DbRegistry, world: &World, id: Uuid) -> i64 {
    json_rows(
        reg,
        &format!(
            "SELECT accept_attempt FROM \"{}\".ai_suggestions WHERE id = '{id}'",
            world.env.schema
        ),
    )
    .await[0]["accept_attempt"]
        .as_i64()
        .unwrap()
}

/// One accept or reject, as a person. Returns what the call answered.
async fn suggestion_call(
    reg: &Arc<DbRegistry>,
    world: &World,
    call: SuggestionCall,
    id: Uuid,
    tag: &str,
) -> Result<Json, String> {
    let member = world.member(call.who);
    if call.accept {
        let engine = core_lib::copilot::engine_for(reg.clone());
        match engine.accept_suggestion(&member.tctx, id).await {
            Ok(result) => Ok(json!({
                "submitted": result.submitted,
                "settles": result.settles_suggestion(),
            })),
            Err(CopilotFailure::SuggestionNotPending(status)) => {
                Err(format!("SUGGESTION_NOT_PENDING:{status}"))
            }
            Err(other) => Err(format!("{other}")),
        }
    } else {
        let key = format!("rej-{tag}-{}-{}-{:?}", call.slot, id, call.who);
        suggestions::reject(reg, &member.ctx, &key, id)
            .await
            .map(|execution| {
                let (Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. }) =
                    execution;
                receipt.result.expect("a result")
            })
            .map_err(|e| format!("{}:{}", e.code(), e.reason()))
    }
}

/// Property 10: for generated sequences of accept and reject calls by generated
/// members with generated keys (including concurrent pairs), a suggestion ends
/// in exactly one of `PENDING`, `ACCEPTED`, `REJECTED`; at most one journal is
/// posted per suggestion; once it is not `PENDING` it is out of Needs you and
/// never changes again; an accept after a reject and a reject after an accept
/// are refused and change nothing; and a posted journal and a rejected
/// suggestion never coexist, even when the accept and the reject race.
pub async fn p10_suggestion_lifecycle(reg: &Arc<DbRegistry>, world: &World, case: &SuggestionCase) {
    let mut subjects = Vec::new();
    for i in 0..case.suggestions {
        subjects.push(suggest(reg, world, 500 + i as u64).await);
    }
    let mut seen: Vec<String> = vec!["PENDING".into(); subjects.len()];

    let mut i = 0;
    while i < case.calls.len() {
        let first = case.calls[i];
        let pair = first.with_next && i + 1 < case.calls.len();
        let group: Vec<SuggestionCall> = if pair {
            vec![first, case.calls[i + 1]]
        } else {
            vec![first]
        };
        i += group.len();
        let_unused_claims_lapse(reg).await;
        let pre: Vec<String> = {
            let mut v = Vec::new();
            for s in &subjects {
                v.push(suggestion_status(reg, world, s.id).await);
            }
            v
        };
        let before = snapshot(reg, world).await;
        let results = if pair {
            let (a, b) = {
                let ca = group[0];
                let cb = group[1];
                let (sa, sb) = (
                    &subjects[ca.target % subjects.len()],
                    &subjects[cb.target % subjects.len()],
                );
                tokio::join!(
                    suggestion_call(reg, world, ca, sa.id, &sa.tag),
                    suggestion_call(reg, world, cb, sb.id, &sb.tag)
                )
            };
            vec![a, b]
        } else {
            let c = group[0];
            let s = &subjects[c.target % subjects.len()];
            vec![suggestion_call(reg, world, c, s.id, &s.tag).await]
        };

        for (call, result) in group.iter().zip(&results) {
            let t = call.target % subjects.len();
            let was = &pre[t];
            if !pair {
                // A call on its own follows the rules exactly.
                match (call.accept, was.as_str()) {
                    (true, "ACCEPTED" | "REJECTED") => {
                        assert_eq!(
                            result.as_ref().expect_err("accepting a decided suggestion"),
                            &format!("SUGGESTION_NOT_PENDING:{was}")
                        );
                        assert_eq!(snapshot(reg, world).await, before, "a refused accept wrote");
                    }
                    (true, _) if call.who == Who::Blind => {
                        let r = result.as_ref().expect("a scope refusal is an answer");
                        assert_eq!(
                            r["submitted"],
                            json!(false),
                            "no ledger scope, nothing submitted"
                        );
                        assert_eq!(snapshot(reg, world).await, before);
                    }
                    (true, _) => {
                        assert!(result.is_ok(), "{call:?}: {result:?}");
                    }
                    (false, "ACCEPTED") => {
                        assert_eq!(
                            result
                                .as_ref()
                                .expect_err("rejecting an accepted suggestion"),
                            "VERSION_CONFLICT:suggestion_not_pending"
                        );
                        assert_eq!(snapshot(reg, world).await, before, "a refused reject wrote");
                    }
                    (false, _) => {
                        let r = result.as_ref().unwrap_or_else(|e| panic!("{call:?}: {e}"));
                        assert_eq!(r["status"], json!("REJECTED"));
                    }
                }
            }
        }

        // What must hold after every step, whatever raced.
        for (t, s) in subjects.iter().enumerate() {
            let now = suggestion_status(reg, world, s.id).await;
            let journals = journals_for(reg, world, &s.tag).await;
            assert!(
                matches!(now.as_str(), "PENDING" | "ACCEPTED" | "REJECTED"),
                "{now}"
            );
            assert!(
                journals <= 1,
                "{} journals posted for one suggestion",
                journals
            );
            if seen[t] != "PENDING" {
                assert_eq!(now, seen[t], "a decided suggestion changed");
            }
            if journals > 0 {
                assert_eq!(now, "ACCEPTED", "a posted journal beside {now}");
            }
            if now == "REJECTED" {
                assert_eq!(journals, 0, "a rejected suggestion posted a journal");
                assert!(
                    !gate_ran(reg, world, s).await,
                    "a rejected suggestion ran the gate"
                );
            }
            if now == "ACCEPTED" {
                assert!(gate_ran(reg, world, s).await, "accepted without a gate run");
            }
            seen[t] = now.clone();

            // Needs you lists a suggestion exactly while it is pending.
            let (items, _) = needs_you_all(reg, world, Who::Manager, 50).await;
            let listed = item_for(&items, &format!("suggestion:{}", s.id)).is_some();
            assert_eq!(listed, now == "PENDING", "{} listed={listed}", now);
        }
    }
}

/// An accept that did not post leaves the suggestion pending for the next
/// person who can accept it. The gate replays a recorded refusal, or a hold, to
/// the person who met it and to no one else, so each such attempt is spent and
/// the next accept, by the same person once the cause is fixed or by a
/// colleague with the authority, is a real new attempt that posts.
pub async fn a_refused_accept_leaves_the_suggestion_for_the_next_person_who_can(
    reg: &Arc<DbRegistry>,
    world: &World,
) {
    let engine = core_lib::copilot::engine_for(reg.clone());
    // Every journal needs an approver who can adjust journals, and a clerk is
    // not one: the clerk's accept is held for someone who is, and does not post.
    install_policy(reg, world, adjusters_only_policy()).await;
    let s = suggest(reg, world, 1_100).await;

    let refused = engine
        .accept_suggestion(&world.clerk.tctx, s.id)
        .await
        .expect("a refusal is an answer");
    assert!(!refused.settles_suggestion(), "{refused:?}");
    assert!(refused.is_final_refusal(), "{refused:?}");
    assert_eq!(suggestion_status(reg, world, s.id).await, "PENDING");
    assert_eq!(journals_for(reg, world, &s.tag).await, 0);
    assert_eq!(attempts_spent(reg, world, s.id).await, 1);
    // The refused attempt leaves no approval waiting beside the suggestion.
    assert_eq!(
        count(
            reg,
            world,
            &format!(
                "approvals WHERE state = 'REQUESTED' AND {}",
                accept_refs(reg, world, &s).await
            ),
        )
        .await,
        0,
        "a held write was left waiting"
    );
    let (items, _) = needs_you_all(reg, world, Who::Manager, 50).await;
    assert!(
        item_for(&items, &format!("suggestion:{}", s.id)).is_some(),
        "the suggestion left Needs you"
    );

    // A colleague with the authority accepts it: a new attempt, not the clerk's
    // recorded refusal and not a cross-actor refusal.
    let posted = engine
        .accept_suggestion(&world.manager.tctx, s.id)
        .await
        .expect("the manager's accept");
    assert!(posted.settles_suggestion(), "{posted:?}");
    assert_eq!(suggestion_status(reg, world, s.id).await, "ACCEPTED");
    assert_eq!(journals_for(reg, world, &s.tag).await, 1);
    assert_eq!(attempts_spent(reg, world, s.id).await, 1);
    let again = engine.accept_suggestion(&world.owner.tctx, s.id).await;
    assert!(
        matches!(again, Err(CopilotFailure::SuggestionNotPending(ref st)) if st == "ACCEPTED"),
        "{again:?}"
    );
    assert_eq!(journals_for(reg, world, &s.tag).await, 1);

    restore_routine(reg, world).await;

    // The same person can try again after a refusal: a failed accept is not a
    // final answer for them either.
    let bad = suggest_body(reg, world, payload(500, OPEN_A, "9999", "4000")).await;
    for round in 1..=2 {
        let failed = engine
            .accept_suggestion(&world.owner.tctx, bad.id)
            .await
            .expect("a failure is an answer");
        assert!(!failed.settles_suggestion(), "round {round}: {failed:?}");
        assert_eq!(suggestion_status(reg, world, bad.id).await, "PENDING");
        assert_eq!(journals_for(reg, world, &bad.tag).await, 0);
        let spent = attempts_spent(reg, world, bad.id).await;
        assert!(spent >= round, "round {round}: {spent} attempts spent");
    }
}

/// A suggestion becomes `ACCEPTED` exactly when its journal posted. A policy
/// denial, a gate failure, an authority refusal, a hold for another approver
/// and a refusal for want of scope each leave it `PENDING`, with no journal, so
/// it stays in Needs you and can be accepted again; and what posted is never
/// left pending.
pub async fn an_accept_settles_the_suggestion_only_when_the_journal_posted(
    reg: &Arc<DbRegistry>,
    world: &World,
) {
    let engine = core_lib::copilot::engine_for(reg.clone());
    // (label, journal, who accepts, must it post?). The clerk's accept runs under a
    // policy that needs an approver who can adjust journals.
    let variants = [
        (
            "posts",
            payload(1_200, OPEN_A, "1000", "4000"),
            Who::Owner,
            Some(true),
        ),
        (
            "dated in a closed period",
            payload(1_201, jr::CLOSED_DATE, "1000", "4000"),
            Who::Owner,
            Some(false),
        ),
        (
            "an account that does not exist",
            payload(1_202, OPEN_A, "9999", "4000"),
            Who::Owner,
            Some(false),
        ),
        (
            "a member who cannot adjust journals",
            payload(1_203, OPEN_A, "1000", "4000"),
            Who::Clerk,
            Some(false),
        ),
        (
            "no ledger scope",
            payload(1_204, OPEN_A, "1000", "4000"),
            Who::Blind,
            Some(false),
        ),
        (
            "over the cap, by the owner",
            payload(CAP_UNITS + 1_205, OPEN_A, "1000", "4000"),
            Who::Owner,
            None,
        ),
        (
            "over the cap, by a manager",
            payload(CAP_UNITS + 1_206, OPEN_A, "1000", "4000"),
            Who::Manager,
            None,
        ),
    ];
    for (label, body, who, must_post) in variants {
        let s = suggest_body(reg, world, body).await;
        let adjusters_only = label == "a member who cannot adjust journals";
        if adjusters_only {
            install_policy(reg, world, adjusters_only_policy()).await;
        }
        let result = engine
            .accept_suggestion(&world.member(who).tctx, s.id)
            .await
            .unwrap_or_else(|e| panic!("{label}: {e}"));
        if adjusters_only {
            restore_routine(reg, world).await;
        }
        let status = suggestion_status(reg, world, s.id).await;
        let journals = journals_for(reg, world, &s.tag).await;
        assert_eq!(
            result.settles_suggestion(),
            journals == 1,
            "{label}: settles={} but {journals} journals ({result:?})",
            result.settles_suggestion()
        );
        assert_eq!(
            status,
            if journals == 1 { "ACCEPTED" } else { "PENDING" },
            "{label}"
        );
        if let Some(post) = must_post {
            assert_eq!(journals == 1, post, "{label}: {result:?}");
        }
        let (items, _) = needs_you_all(reg, world, Who::Manager, 50).await;
        assert_eq!(
            item_for(&items, &format!("suggestion:{}", s.id)).is_some(),
            status == "PENDING",
            "{label}: Needs you disagrees with {status}"
        );
        if status == "PENDING" && who != Who::Blind {
            // Not stranded: nothing is waiting beside it that cannot be approved.
            let stuck = count(
                reg,
                world,
                &format!(
                    "approvals WHERE state = 'REQUESTED' AND {}",
                    accept_refs(reg, world, &s).await
                ),
            )
            .await;
            assert_eq!(stuck, 0, "{label}: approvals left waiting");
        }
    }
}

pub fn corpus_suggestions() -> Vec<SuggestionCase> {
    let call = |who, accept, target, slot, with_next| SuggestionCall {
        who,
        accept,
        target,
        slot,
        with_next,
    };
    vec![
        // Accept, then everything after it is refused.
        SuggestionCase {
            suggestions: 1,
            calls: vec![
                call(Who::Owner, true, 0, 0, false),
                call(Who::Owner, true, 0, 0, false),
                call(Who::Manager, true, 0, 1, false),
                call(Who::Manager, false, 0, 1, false),
            ],
        },
        // Reject, then an accept is refused and a reject is idempotent.
        SuggestionCase {
            suggestions: 1,
            calls: vec![
                call(Who::Manager, false, 0, 0, false),
                call(Who::Owner, true, 0, 0, false),
                call(Who::Clerk, false, 0, 1, false),
                call(Who::Manager, false, 0, 0, false),
            ],
        },
        // A person with no ledger scope cannot accept, and can still reject.
        SuggestionCase {
            suggestions: 1,
            calls: vec![
                call(Who::Blind, true, 0, 0, false),
                call(Who::Blind, false, 0, 0, false),
                call(Who::Owner, true, 0, 0, false),
            ],
        },
        // Races: two accepts, two rejects, an accept against a reject.
        SuggestionCase {
            suggestions: 2,
            calls: vec![
                call(Who::Owner, true, 0, 0, true),
                call(Who::Manager, true, 0, 0, false),
                call(Who::Owner, true, 1, 1, true),
                call(Who::Manager, false, 1, 1, false),
                call(Who::Owner, false, 0, 2, false),
            ],
        },
    ]
}

/// Many racing accepts and rejects of fresh suggestions, round after round: a
/// posted journal and a rejected suggestion never coexist, and exactly one
/// journal is ever posted for an accepted one.
pub async fn racing_accepts_and_rejects_never_split(reg: &Arc<DbRegistry>, world: &World) {
    for round in 0..6 {
        let s = suggest(reg, world, 700 + round).await;
        let_unused_claims_lapse(reg).await;
        let call = |who, accept, slot| SuggestionCall {
            who,
            accept,
            target: 0,
            slot,
            with_next: false,
        };
        let (a, b, c, d) = tokio::join!(
            suggestion_call(reg, world, call(Who::Owner, true, 0), s.id, &s.tag),
            suggestion_call(reg, world, call(Who::Manager, true, 1), s.id, &s.tag),
            suggestion_call(reg, world, call(Who::Clerk, false, 2), s.id, &s.tag),
            suggestion_call(reg, world, call(Who::Manager, false, 3), s.id, &s.tag),
        );
        let _ = (a, b, c, d);
        let status = suggestion_status(reg, world, s.id).await;
        let journals = journals_for(reg, world, &s.tag).await;
        match status.as_str() {
            "ACCEPTED" => assert_eq!(journals, 1, "round {round}: one journal"),
            "REJECTED" => assert_eq!(journals, 0, "round {round}: no journal beside a reject"),
            other => panic!("round {round}: left {other} with {journals} journals"),
        }
    }
}

/// A person without `copilot:write`, and a service principal, cannot reject: both
/// are refused before anything is read, and the suggestion stays pending.
pub async fn only_a_person_with_copilot_write_can_reject(reg: &Arc<DbRegistry>, world: &World) {
    let s = suggest(reg, world, 900).await;
    let reader = member(reg, &world.env, world.manager.user, &["ledger:read"]).await;
    let before = snapshot(reg, world).await;
    let err = suggestions::reject(reg, &reader.ctx, "no-scope", s.id)
        .await
        .expect_err("no copilot:write");
    assert_eq!(
        (err.code(), err.reason()),
        ("FORBIDDEN", "scope:copilot:write")
    );

    let principal = core_lib::finance::identity::register_service_principal(
        reg,
        world.owner.user,
        world.env.entity_id,
        "surface-reject-worker",
        &["copilot:write".into(), "ledger:read".into()],
        "vault://kv/test/surface-reject-worker",
        None,
    )
    .await
    .expect("service principal");
    let worker = authorization::adapters::resolve_worker(
        reg,
        principal.id,
        world.owner.ctx.tenant_id(),
        &authorization::RequestSelection {
            entity_id: Some(world.env.entity_id),
            book_id: Some(world.env.book_id),
            correlation_id: None,
            causation_id: None,
        },
    )
    .await
    .expect("worker resolves");
    let err = suggestions::reject(reg, &worker, "worker-reject", s.id)
        .await
        .expect_err("a service principal cannot reject");
    assert_eq!((err.code(), err.reason()), ("FORBIDDEN", "person_required"));
    assert_eq!(snapshot(reg, world).await, before);
    assert_eq!(suggestion_status(reg, world, s.id).await, "PENDING");

    // An unknown suggestion is not found, not a silent success.
    let err = suggestions::reject(reg, &world.manager.ctx, "unknown", Uuid::new_v4())
        .await
        .expect_err("unknown suggestion");
    assert_eq!(err.code(), "RESOURCE_NOT_FOUND");
}

/// Replaying a reject with its own key answers the first answer, and the same
/// key for another suggestion is refused as a different request.
pub async fn a_reject_replays_under_its_key(reg: &Arc<DbRegistry>, world: &World) {
    let first = suggest(reg, world, 910).await;
    let other = suggest(reg, world, 911).await;
    let key = format!("rej-replay-{}", Uuid::new_v4());
    let go = |id| suggestions::reject(reg, &world.manager.ctx, &key, id);
    let (Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. }) =
        go(first.id).await.expect("the first reject");
    assert_eq!(receipt.result.as_ref().unwrap()["already"], json!(false));
    let replay = go(first.id).await.expect("the same key replays");
    assert!(matches!(replay, Execution::Replay { .. }));
    let err = go(other.id)
        .await
        .expect_err("the same key for another suggestion");
    assert_eq!(err.code(), "IDEMPOTENCY_CONFLICT", "{err:?}");
    assert_eq!(suggestion_status(reg, world, other.id).await, "PENDING");
    // A new key on an already rejected suggestion is a success that says so.
    let (Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. }) =
        suggestions::reject(
            reg,
            &world.owner.ctx,
            &format!("again-{}", Uuid::new_v4()),
            first.id,
        )
        .await
        .expect("rejecting again is safe");
    assert_eq!(receipt.result.as_ref().unwrap()["already"], json!(true));
}

/// Needs you for a member who sees nothing of the ledger still lists the
/// suggestions the workspace shows every member, and reading it writes nothing.
pub async fn reading_needs_you_writes_nothing(reg: &DbRegistry, world: &World) {
    let before = snapshot(reg, world).await;
    let approvals = count(reg, world, "approvals").await;
    let steps = count(reg, world, "approval_steps").await;
    let receipts = count(reg, world, "command_receipts").await;
    for who in [Who::Owner, Who::Manager, Who::Clerk, Who::Blind] {
        let _ = needs_you_all(reg, world, who, 5).await;
    }
    assert_eq!(snapshot(reg, world).await, before);
    assert_eq!(count(reg, world, "approvals").await, approvals);
    assert_eq!(count(reg, world, "approval_steps").await, steps);
    assert_eq!(count(reg, world, "command_receipts").await, receipts);
}

// ---------------------------------------------------------------------------
// The AI activity log (3f, requirements 6.1 to 6.6)
// ---------------------------------------------------------------------------

/// One page of the log as `ctx` reads it.
pub async fn log_page(
    reg: &DbRegistry,
    world: &World,
    ctx: &ResolvedExecutionContext,
    filter: &Filter,
    limit: usize,
    cursor: Option<LogPosition>,
    scan: Scan,
) -> Json {
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        world.env.schema
    ))
    .await
    .expect("search_path");
    let out = activity::ai_activity(&tx, reg, ctx, filter, limit, cursor, scan)
        .await
        .expect("ai_activity reads");
    tx.commit().await.expect("commit");
    out
}

/// Every entry the log lists for `ctx`, following cursors until there is none.
/// Each page holds at most `limit` entries; a page may hold fewer while the scan
/// is still under way.
pub async fn log_all(
    reg: &DbRegistry,
    world: &World,
    ctx: &ResolvedExecutionContext,
    filter: &Filter,
    limit: usize,
    scan: Scan,
) -> Vec<Json> {
    let mut items = Vec::new();
    let mut cursor = None;
    for _ in 0..100_000 {
        let out = log_page(reg, world, ctx, filter, limit, cursor, scan).await;
        let page = out["items"].as_array().unwrap();
        assert!(page.len() <= limit, "a page holds at most the limit");
        items.extend(page.iter().cloned());
        match out["next_cursor"].as_str() {
            Some(raw) => cursor = Some(LogPosition::parse(raw).expect("a cursor the read wrote")),
            None => return items,
        }
    }
    panic!("the log never ended");
}

/// Lengthen the log until the owner reads more than `entries` in it.
pub async fn lengthen_log(reg: &DbRegistry, world: &World, entries: usize) {
    let owner = &world.owner;
    let held = log_all(reg, world, &owner.ctx, &Filter::default(), 200, wide())
        .await
        .len();
    let tools = core_lib::copilot::tools::UNGATED_MUTATION_TOOLS;
    for (_, tool) in (held..=entries).zip(tools.iter().cycle()) {
        fabricate_tool_call(reg, world, tool, world.env.ctx.tenant_id(), owner.user).await;
    }
}

fn keys_of(items: &[Json]) -> Vec<String> {
    items
        .iter()
        .map(|i| i["key"].as_str().unwrap().to_string())
        .collect()
}

/// The widest scan: the default, which one chunk satisfies at these sizes.
fn wide() -> Scan {
    Scan::DEFAULT
}

/// How one generated attempt to change the books ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attempt {
    /// Under the cap: the policy lets it through.
    Allowed(Channel),
    /// Allowed, then a person undoes it.
    Undone,
    /// Allowed, then a person reverses the journal by hand.
    ReversedByHand,
    /// A person's click decided it (a chat proposal).
    ApprovedByPerson,
    /// Over the cap, waiting. Variants with the same number are identical
    /// attempts.
    Held(u8),
    /// Held, then a person rejects it.
    Rejected,
    /// Held, then the request expires.
    Expired,
    /// Held, then the requester withdraws it.
    Withdrawn,
    /// Allowed, then its staged command does not commit and the gate revokes
    /// the approval with its reason: a failed write, not a withdrawn request.
    DidNotCommit,
    /// Held, then approved by the service-level decision that predates the
    /// executor guard: nothing runs it.
    ApprovedBeforeGuard,
    /// Dated in a closed period: refused. Variants with the same number are
    /// identical attempts.
    Refused(u8),
    /// An account that does not exist: the write fails.
    Failed,
    /// A call of the ungated mutation tool at this index (modulo the list),
    /// which leaves an audit row and nothing else.
    Tool(u8),
}

/// What the log must say about one entry an attempt left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogExpect {
    pub key: String,
    pub outcome: &'static str,
    pub kind: &'static str,
    /// What the words of the outcome start with.
    pub words: &'static str,
}

/// A journal payload identical for every call with the same `label`.
fn fixed_payload(tag: &str, label: &str, units: u64, on: &str) -> Json {
    let mut body = payload(units, on, "1000", "4000");
    body["description"] = json!(format!("p18 {tag} {label}"));
    body
}

fn expire_sql(world: &World, id: Uuid, state: &str) -> String {
    format!(
        "UPDATE \"{}\".approvals SET state = '{state}', decided_at = now(), \
         row_version = row_version + 1 WHERE approval_id = '{id}'",
        world.env.schema
    )
}

/// The revocation the gate records for a staged command that did not commit:
/// the state and the reason the gate itself writes.
fn not_committed_sql(world: &World, id: Uuid) -> String {
    format!(
        "UPDATE \"{}\".approvals SET state = 'REVOKED', decided_at = now(), \
         decision_reason = '{}', row_version = row_version + 1 WHERE approval_id = '{id}'",
        world.env.schema,
        act_gate::NOT_COMMITTED_REASON
    )
}

/// Run one attempt through the real gate (and, where it says so, the person who
/// acts on it afterwards), and say what the log must show for it.
pub async fn run_attempt(
    reg: &DbRegistry,
    world: &World,
    tag: &str,
    attempt: Attempt,
) -> Vec<LogExpect> {
    let owner = &world.owner.tctx;
    let_unused_claims_lapse(reg).await;
    let approval = |id: Uuid, outcome, words| LogExpect {
        key: format!("approval:{id}"),
        outcome,
        kind: "approval",
        words,
    };
    match attempt {
        Attempt::Allowed(channel) => {
            let w = write(reg, world, 21_000, channel, OPEN_A).await;
            vec![approval(
                w.approval_id,
                "done_on_its_own",
                "Done on its own",
            )]
        }
        Attempt::Undone => {
            let w = write(reg, world, 31_000, Channel::Mcp, OPEN_A).await;
            undo_call(
                reg,
                world,
                Who::Owner,
                &format!("log-undo-{}", Uuid::new_v4()),
                w.approval_id,
                When::Default,
            )
            .await
            .expect("the owner undoes it");
            vec![approval(w.approval_id, "undone", "Undone")]
        }
        Attempt::ReversedByHand => {
            let w = write(reg, world, 41_000, Channel::Rest, OPEN_A).await;
            jr::reverse(
                reg,
                &world.owner.ctx,
                &format!("log-manual-{}", Uuid::new_v4()),
                w.journal_id,
                None,
                None,
            )
            .await
            .expect("a person reverses the journal themselves");
            vec![approval(
                w.approval_id,
                "reversed_separately",
                "Reversed separately",
            )]
        }
        Attempt::ApprovedByPerson => {
            let out = act_gate::submit_journal(
                reg,
                owner,
                "submit_journal_entry",
                &payload(51_000, OPEN_A, "1000", "4000"),
                Some(Uuid::new_v4()),
                Origin::Human,
            )
            .await
            .expect("the gate runs");
            assert_eq!(out.verdict, ActVerdict::Committed, "{out:?}");
            vec![approval(
                out.approval_id.expect("an approval"),
                "approved",
                "Approved",
            )]
        }
        Attempt::Held(variant) => {
            let out = act_gate::submit_journal(
                reg,
                owner,
                "submit_journal_entry",
                &fixed_payload(
                    tag,
                    &format!("held {variant}"),
                    CAP_UNITS + 1 + variant as u64,
                    OPEN_A,
                ),
                None,
                Origin::Rest,
            )
            .await
            .expect("the gate runs");
            assert_eq!(out.verdict, ActVerdict::Held, "{out:?}");
            vec![approval(
                out.approval_id.expect("a held write has an approval"),
                "held",
                "Held and waiting",
            )]
        }
        Attempt::Tool(index) => {
            let tools = core_lib::copilot::tools::UNGATED_MUTATION_TOOLS;
            let tool = tools[index as usize % tools.len()];
            let id = fabricate_tool_call(
                reg,
                world,
                tool,
                world.env.ctx.tenant_id(),
                world.owner.user,
            )
            .await;
            vec![LogExpect {
                key: format!("tool:{id}"),
                outcome: "changed_without_review",
                kind: "tool",
                words: "Changed without review",
            }]
        }
        Attempt::DidNotCommit => {
            let id = hold(reg, world, Held::Rest, 6_000 + tag.len() as u64).await;
            reg.tenant_pool
                .execute_unprepared(&not_committed_sql(world, id))
                .await
                .expect("the gate revokes the approval of a write that did not commit");
            vec![approval(id, "failed", "Failed")]
        }
        Attempt::Rejected
        | Attempt::Expired
        | Attempt::Withdrawn
        | Attempt::ApprovedBeforeGuard => {
            let id = hold(reg, world, Held::Rest, 5_000 + tag.len() as u64).await;
            match attempt {
                Attempt::Rejected => {
                    let done = workflow_service::decide_approval_command(
                        reg,
                        &world.manager.ctx,
                        &decide_key("log-reject"),
                        id,
                        ApprovalStepDecision::Reject,
                        Some("not now".into()),
                    )
                    .await
                    .expect("a person rejects a held AI write");
                    let (Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. }) =
                        done;
                    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
                    vec![approval(id, "rejected", "Rejected by Mara Member")]
                }
                Attempt::Expired => {
                    reg.tenant_pool
                        .execute_unprepared(&expire_sql(world, id, "EXPIRED"))
                        .await
                        .expect("the request expires");
                    vec![approval(id, "expired", "Expired")]
                }
                Attempt::Withdrawn => {
                    reg.tenant_pool
                        .execute_unprepared(&expire_sql(world, id, "REVOKED"))
                        .await
                        .expect("the requester withdraws it");
                    vec![approval(id, "expired", "Withdrawn")]
                }
                _ => {
                    let done = workflow_service::decide_approval(
                        reg,
                        &world.manager.ctx,
                        &decide_key("log-approve"),
                        id,
                        ApprovalStepDecision::Approve,
                        None,
                    )
                    .await
                    .expect("the service-level decision predates the executor guard");
                    let (Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. }) =
                        done;
                    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
                    vec![approval(id, "approved_not_run", "Approved but not run")]
                }
            }
        }
        Attempt::Refused(variant) => {
            let out = act_gate::submit_journal(
                reg,
                owner,
                "submit_journal_entry",
                &fixed_payload(tag, &format!("refused {variant}"), 7_000, jr::CLOSED_DATE),
                None,
                Origin::Mcp,
            )
            .await
            .expect("the gate runs");
            assert_eq!(out.verdict, ActVerdict::Denied, "{out:?}");
            match (out.approval_id, out.policy_decision_id) {
                (None, Some(decision)) => vec![LogExpect {
                    key: format!("decision:{decision}"),
                    outcome: "refused",
                    kind: "decision",
                    words: "Refused",
                }],
                other => panic!("a refusal leaves a decision and no approval: {other:?}"),
            }
        }
        Attempt::Failed => {
            let out = act_gate::submit_journal(
                reg,
                owner,
                "submit_journal_entry",
                &payload(9_000, OPEN_A, "9999", "4000"),
                None,
                Origin::Rest,
            )
            .await
            .expect("the gate runs");
            assert_ne!(out.verdict, ActVerdict::Committed, "{out:?}");
            match (out.approval_id, out.policy_decision_id) {
                (Some(id), _) => vec![approval(id, "failed", "Failed")],
                (None, Some(decision)) => vec![LogExpect {
                    key: format!("decision:{decision}"),
                    outcome: "stopped_before_review",
                    kind: "decision",
                    words: "Stopped before review",
                }],
                (None, None) => Vec::new(),
            }
        }
    }
}

/// What a generated filter asks for, as indexes into the fixed lists and day
/// offsets from the day of the newest entry.
#[derive(Debug, Clone, Copy, Default)]
pub struct FilterSpec {
    pub outcome: Option<usize>,
    pub channel: Option<usize>,
    pub from: Option<i64>,
    pub to: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct LogCase {
    pub attempts: Vec<Attempt>,
    pub page: usize,
    /// Rows per scan chunk and the number of chunks one call may scan.
    pub chunk: usize,
    pub chunks: usize,
    pub filter: FilterSpec,
}

fn day_start(day: chrono::NaiveDate) -> chrono::DateTime<chrono::Utc> {
    day.and_hms_opt(0, 0, 0).unwrap().and_utc()
}

fn at_of(item: &Json) -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::parse_from_rfc3339(item["at"].as_str().unwrap())
        .unwrap()
        .with_timezone(&chrono::Utc)
}

/// Property 18: activity entries. For generated attempt sequences (identical and
/// distinct payloads; held, allowed, denied, approved, rejected, expired,
/// withdrawn, not committed, failed, undone and approved before the guard, and
/// ungated tool calls), each approval
/// appears exactly once with the mapped outcome and words, each approval-less
/// decision exactly once flagged grouped with "Identical attempts are shown
/// once", each ungated tool call exactly once as "Changed without review",
/// filters return exactly the matching subset of the unfiltered log, and
/// paging (any page size, any chunk size, any scan budget) concatenates to the
/// unpaged log with no duplicate or gap, newest first. Reading writes nothing.
pub async fn p18_activity_entries(reg: &DbRegistry, world: &World, case: &LogCase) {
    let tag = Uuid::new_v4().simple().to_string();
    let owner = &world.owner.ctx;
    let before = log_all(reg, world, owner, &Filter::default(), 200, wide()).await;
    let before_keys: BTreeSet<String> = keys_of(&before).into_iter().collect();

    let mut expected: HashMap<String, LogExpect> = HashMap::new();
    for attempt in &case.attempts {
        for e in run_attempt(reg, world, &tag, *attempt).await {
            expected.insert(e.key.clone(), e);
        }
    }
    let writes = snapshot(reg, world).await;

    let all = log_all(reg, world, owner, &Filter::default(), 200, wide()).await;
    let keys = keys_of(&all);
    let distinct: BTreeSet<&String> = keys.iter().collect();
    assert_eq!(
        keys.len(),
        distinct.len(),
        "an entry appeared twice: {keys:?}"
    );
    let fresh: Vec<&Json> = all
        .iter()
        .filter(|i| !before_keys.contains(i["key"].as_str().unwrap()))
        .collect();
    let fresh_keys: BTreeSet<String> = fresh
        .iter()
        .map(|i| i["key"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        fresh_keys,
        expected.keys().cloned().collect::<BTreeSet<_>>(),
        "the attempts left exactly these entries ({:?})",
        case.attempts
    );
    for item in &fresh {
        let want = &expected[item["key"].as_str().unwrap()];
        assert_eq!(item["outcome"], json!(want.outcome), "{item}");
        assert_eq!(item["kind"], json!(want.kind), "{item}");
        assert!(
            item["outcome_words"]
                .as_str()
                .is_some_and(|w| w.starts_with(want.words)),
            "{want:?}: {item}"
        );
        assert!(
            item["headline"].as_str().is_some_and(|h| !h.is_empty()),
            "{item}"
        );
        let grouped = want.kind == "decision";
        assert_eq!(item["grouped"], json!(grouped), "{item}");
        assert_eq!(
            item["note"],
            match want.kind {
                "decision" => json!("Identical attempts are shown once"),
                "tool" => json!("Outcome not recorded"),
                _ => Json::Null,
            },
            "{item}"
        );
        if want.outcome == "refused" {
            assert!(
                item["rule"]["rule_words"]
                    .as_str()
                    .is_some_and(|w| !w.is_empty()),
                "a refusal carries the rule in words: {item}"
            );
        }
        if matches!(
            want.outcome,
            "done_on_its_own" | "undone" | "reversed_separately"
        ) {
            assert_eq!(item["record"]["kind"], json!("journal"), "{item}");
            assert!(!item["undo"].is_null(), "{item}");
            assert_eq!(item["rule"]["outcome_words"], json!("Done on its own"));
        }
    }

    // Newest first: time descending, then kind, then key descending.
    let order: Vec<(chrono::DateTime<chrono::Utc>, u8, String)> = all
        .iter()
        .map(|i| {
            let rank = match i["kind"].as_str().unwrap() {
                "approval" => 0,
                "decision" => 1,
                _ => 2,
            };
            (at_of(i), rank, i["key"].as_str().unwrap().to_string())
        })
        .collect();
    assert!(
        order.windows(2).all(|w| {
            use std::cmp::Reverse;
            (Reverse(w[0].0), w[0].1, Reverse(&w[0].2))
                < (Reverse(w[1].0), w[1].1, Reverse(&w[1].2))
        }),
        "newest first: {order:?}"
    );

    // Paging concatenates to the unpaged log, whatever the page, chunk or budget.
    let scan = Scan {
        chunk: case.chunk,
        budget: case.chunk * case.chunks,
    };
    let paged = log_all(reg, world, owner, &Filter::default(), case.page, scan).await;
    assert_eq!(keys_of(&paged), keys, "paging lost or repeated an entry");

    // A filter returns exactly the matching subset of the log.
    let anchor = all
        .first()
        .map(|i| at_of(i).date_naive())
        .unwrap_or_else(|| chrono::Utc::now().date_naive());
    let filter = Filter {
        outcome: case
            .filter
            .outcome
            .map(|i| activity::Outcome::ALL[i % activity::Outcome::ALL.len()]),
        channel: case
            .filter
            .channel
            .map(|i| CHANNELS[i % CHANNELS.len()].to_string()),
        from: case
            .filter
            .from
            .map(|d| day_start(anchor + chrono::Duration::days(d))),
        to: case
            .filter
            .to
            .map(|d| day_start(anchor + chrono::Duration::days(d + 1))),
        approval: None,
    };
    let wanted: Vec<String> = all
        .iter()
        .filter(|i| {
            filter
                .outcome
                .is_none_or(|o| i["outcome"] == json!(o.code()))
                && filter
                    .channel
                    .as_ref()
                    .is_none_or(|c| i["channel"] == json!(c))
                && filter.from.is_none_or(|from| at_of(i) >= from)
                && filter.to.is_none_or(|to| at_of(i) < to)
        })
        .map(|i| i["key"].as_str().unwrap().to_string())
        .collect();
    let filtered = log_all(reg, world, owner, &filter, case.page, scan).await;
    assert_eq!(
        keys_of(&filtered),
        wanted,
        "filter {filter:?} returns exactly the matching entries"
    );

    // Reading writes nothing.
    assert_eq!(snapshot(reg, world).await, writes);
    // A member with no read scope sees none of the ledger's entries.
    let blind = log_all(
        reg,
        world,
        &world.blind.ctx,
        &Filter::default(),
        200,
        wide(),
    )
    .await;
    assert!(blind.is_empty(), "no ledger:read, no entries: {blind:?}");
}

/// One entry a visibility case fabricates beside the real ones.
struct Fabricated {
    key: String,
    op: &'static str,
    /// The principal the decision recorded, for a private note's owner.
    principal: Option<Json>,
    /// The ungated tool an audit row names.
    tool: Option<&'static str>,
}

fn hex64() -> String {
    format!(
        "{:032x}{:032x}",
        Uuid::new_v4().as_u128(),
        Uuid::new_v4().as_u128()
    )
}

/// An AI approval and its recorded decision, as the gate leaves them for a held
/// write, for an operation the journal path does not reach in a test.
async fn fabricate_held(
    reg: &DbRegistry,
    world: &World,
    op: &'static str,
    user: Uuid,
    secret: &str,
    with_approval: bool,
) -> Fabricated {
    let schema = &world.env.schema;
    let entity = world.env.entity_id;
    let decision = Uuid::new_v4();
    let approval = Uuid::new_v4();
    let digest = hex64();
    let principal = json!({"kind": "USER", "id": user.to_string()});
    reg.tenant_pool
        .execute_unprepared(&format!(
            "INSERT INTO \"{schema}\".policy_decisions \
             (decision_id, entity_id, principal, authorization_version, scopes, capabilities, \
              command_type, contract_version, payload_digest, channel, input_hash, input_facts, \
              outcome, matched_rules, explanation) \
             VALUES ('{decision}', '{entity}', '{principal}', 1, '[]', '[]', '{op}', 1, '{digest}', \
                     'MCP', '{}', '{{\"agent_channel\": \"REST\", \"operation\": \"{op}\"}}', \
                     '{}', '[]', '{{}}')",
            hex64(),
            if with_approval { "REQUIRE_APPROVAL" } else { "DENY" },
        ))
        .await
        .expect("a recorded decision");
    if with_approval {
        reg.tenant_pool
            .execute_unprepared(&format!(
                "INSERT INTO \"{schema}\".approvals \
                 (approval_id, entity_id, operation, contract_version, bound_digest, \
                  policy_versions, approver_spec, expires_at, impact_preview, requester, \
                  request_channel, proposal_ref, state) \
                 VALUES ('{approval}', '{entity}', '{op}', 1, '{digest}', \
                         '{{\"policy_decision_id\": \"{decision}\"}}', \
                         '{{\"kind\": \"any_member\", \"quorum\": 1, \"sod\": \"none\"}}', \
                         now() + interval '7 days', '{{\"headline\": \"{secret}\"}}', \
                         '{principal}', 'MCP', 'copilot:{approval}', 'REQUESTED')"
            ))
            .await
            .expect("an AI approval");
    }
    Fabricated {
        key: if with_approval {
            format!("approval:{approval}")
        } else {
            format!("decision:{decision}")
        },
        op,
        principal: Some(principal),
        tool: None,
    }
}

async fn fabricate_tool_call(
    reg: &DbRegistry,
    world: &World,
    tool: &'static str,
    tenant: Uuid,
    user: Uuid,
) -> Uuid {
    let id = Uuid::new_v4();
    reg.tenant_pool
        .execute_unprepared(&format!(
            "INSERT INTO \"{}\".ai_action_audit \
             (id, tenant_id, user_id, capability, action_kind, operation_ref) \
             VALUES ('{id}', '{tenant}', '{user}', 'TOOL', 'TOOL_INVOKED', '{tool}')",
            world.env.schema
        ))
        .await
        .expect("an audit row");
    id
}

#[derive(Debug, Clone)]
pub struct VisibilityCase {
    /// Who reads: the owner or the other member.
    pub reader: Who,
    /// The read scopes the reader's token carries.
    pub ledger: bool,
    pub tax: bool,
    pub media: bool,
}

/// Property 19: activity visibility. For generated members with generated
/// scopes and generated entries across domains (a journal, tax and media
/// writes, a refusal, private notes of two people, calls of every ungated tool,
/// a read-only tool call and another workspace's call), an entry is visible
/// exactly when `activity::visible` holds for the entry's operation and
/// recorded principal (a tool call: when the reader holds the tool's read
/// scope); a private note is visible only to its owner and its text is in no
/// row, for anyone; a tool call is "Changed without review" with its outcome
/// "not recorded" and no Undo; a read-only tool call and another workspace's
/// call are listed to no one.
pub async fn p19_visibility(reg: &DbRegistry, world: &World, case: &VisibilityCase) {
    let secret = format!("SECRET-{}", Uuid::new_v4().simple());
    let owner = world.owner.user;
    let manager = world.manager.user;
    let other_tenant = Uuid::new_v4();
    let real = write(reg, world, 12_000, Channel::Rest, OPEN_A).await;
    let mut entries = vec![
        Fabricated {
            key: format!("approval:{}", real.approval_id),
            op: "journal.post",
            principal: Some(json!({"kind": "USER", "id": owner.to_string()})),
            tool: None,
        },
        fabricate_held(
            reg,
            world,
            "tax.registration.enable",
            owner,
            "Enable a tax registration",
            true,
        )
        .await,
        fabricate_held(
            reg,
            world,
            "media.delete",
            owner,
            "Delete a stored file",
            true,
        )
        .await,
        fabricate_held(reg, world, "agent.memory.record", owner, &secret, true).await,
        fabricate_held(reg, world, "agent.memory.record", manager, &secret, true).await,
        fabricate_held(
            reg,
            world,
            "tax.registration.enable",
            manager,
            &secret,
            false,
        )
        .await,
        fabricate_held(reg, world, "agent.memory.record", manager, &secret, false).await,
    ];
    for tool in core_lib::copilot::tools::UNGATED_MUTATION_TOOLS {
        let id = fabricate_tool_call(reg, world, tool, world.env.ctx.tenant_id(), owner).await;
        entries.push(Fabricated {
            key: format!("tool:{id}"),
            op: tool,
            principal: None,
            tool: Some(tool),
        });
    }
    let never = [
        fabricate_tool_call(
            reg,
            world,
            "list_accounts",
            world.env.ctx.tenant_id(),
            owner,
        )
        .await,
        fabricate_tool_call(reg, world, "create_tax_code", other_tenant, owner).await,
    ];

    let reader = world.member(case.reader);
    let mut scopes = vec!["copilot:write"];
    for (held, scope) in [
        (case.ledger, "ledger:read"),
        (case.tax, "tax:read"),
        (case.media, "media:read"),
    ] {
        if held {
            scopes.push(scope);
        }
    }
    let_unused_claims_lapse(reg).await;
    let ctx = resolve(reg, &world.env, &tctx_for(&world.env, reader.user, &scopes)).await;
    let listed = log_all(reg, world, &ctx, &Filter::default(), 7, wide()).await;
    let seen: BTreeSet<String> = keys_of(&listed).into_iter().collect();

    let expected: BTreeSet<String> = entries
        .iter()
        .filter(|e| match e.tool {
            Some(tool) => {
                let required = core_lib::copilot::tools::required_scope(tool).unwrap();
                let domain = required.split(':').next().unwrap();
                scopes.contains(&format!("{domain}:read").as_str())
            }
            None => activity::visible(&ctx, e.op, e.principal.as_ref().unwrap_or(&Json::Null)),
        })
        .map(|e| e.key.clone())
        .collect();
    let ours: BTreeSet<String> = entries.iter().map(|e| e.key.clone()).collect();
    let seen_ours: BTreeSet<String> = seen.intersection(&ours).cloned().collect();
    assert_eq!(
        seen_ours, expected,
        "{case:?}: an entry is visible exactly when its domain scope (or its owner) says so"
    );
    for id in never {
        assert!(
            !seen.contains(&format!("tool:{id}")),
            "{case:?}: a read-only call or another workspace's call is never listed"
        );
    }
    let text = serde_json::to_string(&listed).unwrap();
    assert!(
        !text.contains(&secret),
        "{case:?}: a private note's text is in a shared row"
    );
    for item in &listed {
        if item["kind"] == json!("tool") {
            assert_eq!(item["outcome"], json!("changed_without_review"), "{item}");
            assert_eq!(item["outcome_words"], json!("Changed without review"));
            assert!(
                item["headline"]
                    .as_str()
                    .is_some_and(|h| h.starts_with("Changed without review: ")),
                "{item}"
            );
            assert_eq!(item["note"], json!("Outcome not recorded"));
            assert_eq!(item["undo"]["available"], json!(false));
            assert_eq!(item["undo"]["words"], json!("Undo is not available"));
            assert_eq!(item["started_by"]["user_id"], json!(owner.to_string()));
            assert!(item["channel"].is_null() && item["rule"].is_null());
        }
        if item["operation"] == json!("agent.memory.record") {
            assert!(
                item["readable"].is_null() && item["amount"].is_null(),
                "{item}"
            );
        }
    }
}

pub fn corpus_log() -> Vec<LogCase> {
    let case = |attempts: Vec<Attempt>, page, chunk, chunks, filter| LogCase {
        attempts,
        page,
        chunk,
        chunks,
        filter,
    };
    let none = FilterSpec::default();
    let mut cases = vec![
        // Every way an attempt can end that leaves an approval, identical held
        // attempts, and a chunk of one row with a budget of one chunk.
        case(
            vec![
                Attempt::Allowed(Channel::Rest),
                Attempt::Allowed(Channel::Mcp),
                Attempt::Undone,
                Attempt::ReversedByHand,
                Attempt::ApprovedByPerson,
                Attempt::Tool(0),
                Attempt::Held(0),
                Attempt::Held(0),
                Attempt::Tool(1),
                Attempt::Held(1),
                Attempt::Tool(2),
            ],
            3,
            1,
            1,
            none,
        ),
        // The approval-less ones: identical refusals are one entry.
        case(
            vec![
                Attempt::Rejected,
                Attempt::Expired,
                Attempt::Withdrawn,
                Attempt::DidNotCommit,
                Attempt::ApprovedBeforeGuard,
                Attempt::Refused(0),
                Attempt::Refused(0),
                Attempt::Tool(3),
                Attempt::Refused(1),
                Attempt::Tool(0),
                Attempt::Failed,
            ],
            2,
            3,
            2,
            none,
        ),
    ];
    // Each outcome as a filter, over everything the two cases left.
    for i in 0..activity::Outcome::ALL.len() {
        cases.push(case(
            Vec::new(),
            4,
            2,
            1,
            FilterSpec {
                outcome: Some(i),
                ..none
            },
        ));
    }
    for i in 0..CHANNELS.len() {
        cases.push(case(
            vec![
                Attempt::Allowed(Channel::Mcp),
                Attempt::Tool(1),
                Attempt::Held(2),
                Attempt::Tool(2),
            ],
            5,
            4,
            3,
            FilterSpec {
                channel: Some(i),
                ..none
            },
        ));
    }
    cases.push(case(
        vec![Attempt::Refused(2), Attempt::Tool(3)],
        1,
        1,
        2,
        FilterSpec {
            from: Some(0),
            to: Some(0),
            ..none
        },
    ));
    cases.push(case(
        vec![Attempt::Held(3)],
        2,
        3,
        1,
        FilterSpec {
            from: Some(1),
            ..none
        },
    ));
    cases.push(case(
        vec![Attempt::Held(3)],
        2,
        3,
        1,
        FilterSpec {
            to: Some(-1),
            ..none
        },
    ));
    cases
}

pub fn corpus_visibility() -> Vec<VisibilityCase> {
    let mut cases = Vec::new();
    for reader in [Who::Owner, Who::Manager] {
        for bits in 0u8..8 {
            cases.push(VisibilityCase {
                reader,
                ledger: bits & 1 != 0,
                tax: bits & 2 != 0,
                media: bits & 4 != 0,
            });
        }
    }
    cases
}

// ===========================================================================
// Coming up and autonomy (roadmap phase 3g, requirements 4.1 to 4.5 and 5.1 to
// 5.6)
// ===========================================================================

/// The autonomy read for `who`, in a read transaction.
pub async fn autonomy_read(reg: &DbRegistry, world: &World, who: Who) -> Json {
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        world.env.schema
    ))
    .await
    .expect("search_path");
    let out = autonomy::autonomy(&tx, reg, &world.member(who).ctx)
        .await
        .expect("autonomy reads");
    tx.commit().await.expect("commit");
    out
}

async fn current_revision(reg: &DbRegistry, world: &World) -> i64 {
    autonomy_read(reg, world, Who::Owner).await["revision"]
        .as_i64()
        .expect("a revision")
}

/// `workflow.policy.apply_preset` as `ctx`, under a fresh key. Returns the
/// receipt's result.
pub async fn apply_as(
    reg: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    preset: &str,
    cap: Option<&str>,
    currency: Option<&str>,
    revision: Option<i64>,
) -> Result<Json, CommandError> {
    let exec = autonomy::apply_preset(
        reg,
        ctx,
        &format!("preset-{}", Uuid::new_v4()),
        ApplyPreset {
            preset: preset.to_string(),
            cap: cap.map(str::to_string),
            currency: currency.map(str::to_string),
            expected_policy_revision: revision,
        },
    )
    .await?;
    let (Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. }) = exec;
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    Ok(receipt.result.expect("a result"))
}

/// Every revision of the workspace's `default` set with its rules, as stored.
async fn policy_state(reg: &DbRegistry, world: &World) -> Vec<Json> {
    let s = &world.env.schema;
    json_rows(
        reg,
        &format!(
            "SELECT s.revision, s.status::text AS status, s.default_effect::text AS default_effect, \
                    s.rules_digest, \
                    (SELECT COALESCE(jsonb_agg(jsonb_build_object('rule_key', r.rule_key, \
                            'ordinal', r.ordinal, 'effect', r.effect::text, 'condition', r.condition) \
                            ORDER BY r.ordinal, r.rule_key), '[]'::jsonb) \
                     FROM \"{s}\".policy_rules r WHERE r.policy_set_id = s.policy_set_id) AS rules \
             FROM \"{s}\".policy_sets s WHERE s.name = 'default' ORDER BY s.revision"
        ),
    )
    .await
}

/// The service principal of the workspace, as the worker lane resolves it.
async fn worker<'a>(reg: &DbRegistry, world: &'a World) -> &'a ResolvedExecutionContext {
    world
        .worker
        .get_or_init(|| async {
            let principal = core_lib::finance::identity::register_service_principal(
                reg,
                world.owner.user,
                world.env.entity_id,
                "autonomy-worker",
                &["ledger:read".into(), "ledger:write".into()],
                "vault://kv/test/autonomy-worker",
                None,
            )
            .await
            .expect("service principal");
            authorization::adapters::resolve_worker(
                reg,
                principal.id,
                world.owner.ctx.tenant_id(),
                &authorization::RequestSelection {
                    entity_id: Some(world.env.entity_id),
                    book_id: Some(world.env.book_id),
                    correlation_id: None,
                    causation_id: None,
                },
            )
            .await
            .expect("worker resolves")
        })
        .await
}

// ---------------------------------------------------------------------------
// Property 22: preset application
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applier {
    Owner,
    Manager,
    Clerk,
    Worker,
}

/// Which revision the caller says they were looking at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rev {
    Current,
    Stale,
    Missing,
}

#[derive(Debug, Clone)]
pub struct PresetStep {
    pub who: Applier,
    pub preset: &'static str,
    pub cap: Option<&'static str>,
    pub currency: Option<&'static str>,
    pub rev: Rev,
}

#[derive(Debug, Clone)]
pub struct PresetCase {
    pub steps: Vec<PresetStep>,
}

pub const PRESETS: [&str; 3] = ["review_everything", "routine_on_its_own", "custom"];
pub const CAPS: [&str; 8] = [
    "2500",
    "2500.5000",
    "0.0001",
    "0",
    "-1",
    "1.00001",
    "abc",
    "",
];
pub const CURRENCIES: [&str; 3] = ["USD", "EUR", "usd"];

/// What the rules say one step does, from the step alone: `Ok(Some((cap,
/// currency)))` for a Routine set, `Ok(None)` for Review everything, or the
/// refusal `(code, reason)` (`reason` `None` when only the code is stated).
type Verdict = Result<Option<(String, String)>, (&'static str, Option<&'static str>)>;

fn oracle(step: &PresetStep, stale_revision_is_current: bool) -> Verdict {
    let refused = |code, reason| Err((code, Some(reason)));
    if step.who == Applier::Worker {
        return refused("FORBIDDEN", "person_required");
    }
    let canonical = match step.preset {
        "review_everything" => {
            if step.cap.is_some() || step.currency.is_some() {
                return refused("FORBIDDEN", "preset_takes_no_cap");
            }
            None
        }
        "routine_on_its_own" => {
            let Some(cap) = step.cap else {
                return refused("FORBIDDEN", "cap_required");
            };
            let Some(currency) = step.currency else {
                return refused("FORBIDDEN", "currency_required");
            };
            if currency.len() != 3 || !currency.chars().all(|c| c.is_ascii_uppercase()) {
                return refused("FORBIDDEN", "currency_invalid");
            }
            match cap {
                "0" | "-1" => return refused("FORBIDDEN", "cap_not_positive"),
                "1.00001" => return refused("FORBIDDEN", "cap_too_precise"),
                "abc" | "" => return refused("FORBIDDEN", "cap_invalid"),
                "2500" => Some(("2500.0000".to_string(), currency.to_string())),
                "2500.5000" => Some(("2500.5000".to_string(), currency.to_string())),
                "0.0001" => Some(("0.0001".to_string(), currency.to_string())),
                other => panic!("no oracle for the cap {other}"),
            }
        }
        _ => return refused("FORBIDDEN", "preset_unknown"),
    };
    if step.rev == Rev::Missing {
        return refused("VERSION_CONFLICT", "policy_revision_required");
    }
    if step.who != Applier::Owner {
        return Err(("FORBIDDEN", None));
    }
    if canonical
        .as_ref()
        .is_some_and(|(_, currency)| currency != "USD")
    {
        return refused("FORBIDDEN", "currency_not_base");
    }
    if step.rev == Rev::Stale && !stale_revision_is_current {
        return refused("VERSION_CONFLICT", "stale_policy_revision");
    }
    Ok(canonical)
}

/// Property 22: for generated sequences of apply calls (people with and without
/// `policy:manage`, a worker, presets valid and unknown, caps valid, zero,
/// negative, too precise and not numbers, the base currency and others, and the
/// revision current, stale and missing), `apply_preset` either activates
/// exactly the preset builder's set with the canonical cap, as the next revision
/// and with the previous one retired, or changes nothing at all; and the
/// autonomy read says exactly which preset is active.
pub async fn p22_preset_application(reg: &DbRegistry, world: &World, case: &PresetCase) {
    for step in &case.steps {
        let before = policy_state(reg, world).await;
        let current = current_revision(reg, world).await;
        let revision = match step.rev {
            Rev::Current => Some(current),
            Rev::Stale => Some(if current > 0 {
                current - 1
            } else {
                current + 1
            }),
            Rev::Missing => None,
        };
        let ctx = match step.who {
            Applier::Owner => &world.owner.ctx,
            Applier::Manager => &world.manager.ctx,
            Applier::Clerk => &world.clerk.ctx,
            Applier::Worker => worker(reg, world).await,
        };
        let outcome = apply_as(reg, ctx, step.preset, step.cap, step.currency, revision).await;
        let verdict = oracle(step, revision == Some(current));
        match (verdict, outcome) {
            (Err((code, reason)), Err(err)) => {
                assert_eq!(err.code(), code, "{step:?}: {err}");
                if let Some(reason) = reason {
                    assert_eq!(err.reason(), reason, "{step:?}");
                }
                assert_eq!(
                    policy_state(reg, world).await,
                    before,
                    "{step:?}: a refused apply changed the policy"
                );
                assert_eq!(current_revision(reg, world).await, current);
            }
            (Ok(applied), Ok(result)) => {
                let builder = match &applied {
                    Some((cap, currency)) => presets::routine_on_its_own(cap, currency).unwrap(),
                    None => presets::review_everything(),
                };
                let next = before
                    .iter()
                    .map(|r| r["revision"].as_i64().unwrap())
                    .max()
                    .unwrap_or(0)
                    + 1;
                assert_eq!(result["revision"], json!(next), "{step:?}");
                let after = policy_state(reg, world).await;
                assert_eq!(after.len(), before.len() + 1, "{step:?}: one new revision");
                let active: Vec<&Json> = after
                    .iter()
                    .filter(|r| r["status"] == json!("ACTIVE"))
                    .collect();
                assert_eq!(active.len(), 1, "{step:?}: exactly one revision is active");
                let new = after.last().unwrap();
                assert_eq!(
                    active[0], new,
                    "{step:?}: the new revision is the active one"
                );
                assert_eq!(new["revision"], json!(next));
                assert_eq!(
                    new["default_effect"],
                    json!(builder.default_effect.as_str())
                );
                assert_eq!(
                    new["rules_digest"],
                    json!(core_lib::finance::workflow::policy::rules_digest(
                        &builder.rules
                    )),
                    "{step:?}: the digest is the builder's"
                );
                let rules: Vec<Json> = builder
                    .rules
                    .iter()
                    .map(|r| {
                        json!({
                            "rule_key": r.rule_key,
                            "ordinal": r.ordinal,
                            "effect": r.effect.as_str(),
                            "condition": r.condition,
                        })
                    })
                    .collect();
                assert_eq!(
                    new["rules"],
                    json!(rules),
                    "{step:?}: the rules are the builder's"
                );
                for earlier in &after[..after.len() - 1] {
                    assert_ne!(earlier["status"], json!("ACTIVE"), "{step:?}");
                }
                for (a, b) in before.iter().zip(&after) {
                    assert_eq!(
                        a["rules"], b["rules"],
                        "{step:?}: an earlier revision's rules"
                    );
                    assert_eq!(a["rules_digest"], b["rules_digest"]);
                }

                let read = autonomy_read(reg, world, Who::Owner).await;
                assert_eq!(read["revision"], json!(next));
                match &applied {
                    Some((cap, currency)) => {
                        assert_eq!(read["preset"], json!("routine_on_its_own"), "{step:?}");
                        assert_eq!(read["label"], json!("Routine on its own"));
                        assert_eq!(read["cap"], json!(cap));
                        assert_eq!(read["currency"], json!(currency));
                        assert_eq!(result["cap"], json!(cap));
                    }
                    None => {
                        assert_eq!(read["preset"], json!("review_everything"), "{step:?}");
                        assert_eq!(read["cap"], Json::Null);
                        assert_eq!(read["currency"], Json::Null);
                    }
                }
            }
            (verdict, outcome) => {
                panic!("{step:?}: the rules say {verdict:?}, the call did {outcome:?}")
            }
        }
    }
}

pub fn corpus_presets() -> Vec<PresetCase> {
    let step = |who, preset, cap, currency, rev| PresetStep {
        who,
        preset,
        cap,
        currency,
        rev,
    };
    let mut cases = vec![PresetCase {
        steps: vec![
            step(
                Applier::Owner,
                "routine_on_its_own",
                Some("2500"),
                Some("USD"),
                Rev::Current,
            ),
            step(
                Applier::Owner,
                "routine_on_its_own",
                Some("2500.5000"),
                Some("USD"),
                Rev::Stale,
            ),
            step(
                Applier::Owner,
                "review_everything",
                None,
                None,
                Rev::Current,
            ),
            step(
                Applier::Owner,
                "routine_on_its_own",
                Some("0.0001"),
                Some("USD"),
                Rev::Current,
            ),
        ],
    }];
    for cap in CAPS {
        cases.push(PresetCase {
            steps: vec![step(
                Applier::Owner,
                "routine_on_its_own",
                Some(cap),
                Some("USD"),
                Rev::Current,
            )],
        });
    }
    for currency in CURRENCIES {
        cases.push(PresetCase {
            steps: vec![step(
                Applier::Owner,
                "routine_on_its_own",
                Some("2500"),
                Some(currency),
                Rev::Current,
            )],
        });
    }
    for who in [Applier::Manager, Applier::Clerk, Applier::Worker] {
        for preset in ["review_everything", "routine_on_its_own"] {
            let routine = preset == "routine_on_its_own";
            cases.push(PresetCase {
                steps: vec![step(
                    who,
                    preset,
                    routine.then_some("2500"),
                    routine.then_some("USD"),
                    Rev::Current,
                )],
            });
        }
    }
    for rev in [Rev::Stale, Rev::Missing] {
        cases.push(PresetCase {
            steps: vec![step(Applier::Owner, "review_everything", None, None, rev)],
        });
    }
    cases.push(PresetCase {
        steps: vec![
            step(Applier::Owner, "custom", None, None, Rev::Current),
            step(
                Applier::Owner,
                "review_everything",
                Some("1"),
                None,
                Rev::Current,
            ),
            step(
                Applier::Owner,
                "review_everything",
                None,
                Some("USD"),
                Rev::Current,
            ),
            step(
                Applier::Owner,
                "routine_on_its_own",
                None,
                Some("USD"),
                Rev::Current,
            ),
            step(
                Applier::Owner,
                "routine_on_its_own",
                Some("2500"),
                None,
                Rev::Current,
            ),
        ],
    });
    cases
}

// ---------------------------------------------------------------------------
// Property 23: a preset change is prospective
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct ProspectiveCase {
    /// Writes before the change: `(held, units)`. A held one is over the cap.
    pub before: Vec<(bool, u64)>,
    /// Presets applied in turn: `(routine, cap units)`.
    pub changes: Vec<(bool, u64)>,
    /// A write evaluated after the changes.
    pub after_units: u64,
}

/// Every row an evaluation or an approval leaves behind, as stored.
async fn judged_rows(reg: &DbRegistry, world: &World) -> Json {
    let s = &world.env.schema;
    let mut out = serde_json::Map::new();
    for (name, order) in [
        ("approvals", "approval_id"),
        ("approval_steps", "approval_id, seq"),
        ("policy_decisions", "decision_id"),
    ] {
        out.insert(
            name.to_string(),
            Json::Array(
                json_rows(
                    reg,
                    &format!("SELECT * FROM \"{s}\".{name} ORDER BY {order}"),
                )
                .await,
            ),
        );
    }
    Json::Object(out)
}

async fn ai_journal(reg: &DbRegistry, world: &World, units: u64) -> act_gate::ActGateResult {
    let_unused_claims_lapse(reg).await;
    act_gate::submit_journal(
        reg,
        &world.owner.tctx,
        "submit_journal_entry",
        &payload(units, OPEN_A, "1000", "4000"),
        None,
        Origin::Rest,
    )
    .await
    .expect("the gate runs")
}

/// Property 23: for generated held approvals and recorded decisions made before
/// a generated sequence of preset changes, every approval, approval step and
/// policy decision is byte-identical after it (each keeps the revision it was
/// judged by), and a write evaluated after it cites the new revision and is
/// judged by the new preset: held under Review everything, allowed only up to
/// the new cap under Routine.
pub async fn p23_a_preset_change_is_prospective(
    reg: &DbRegistry,
    world: &World,
    case: &ProspectiveCase,
) {
    let start = current_revision(reg, world).await;
    apply_as(
        reg,
        &world.owner.ctx,
        "routine_on_its_own",
        Some(CAP),
        Some("USD"),
        Some(start),
    )
    .await
    .expect("the case starts on Routine");
    let started_at = current_revision(reg, world).await;

    let mut before_approvals = Vec::new();
    for (held, units) in &case.before {
        let out = if *held {
            ai_journal(reg, world, CAP_UNITS + 1 + units % 1_000).await
        } else {
            ai_journal(reg, world, (*units).clamp(1, CAP_UNITS)).await
        };
        assert_eq!(
            out.verdict,
            if *held {
                ActVerdict::Held
            } else {
                ActVerdict::Committed
            },
            "{out:?}"
        );
        before_approvals.push(out.approval_id.expect("an approval"));
    }
    let judged_before = judged_rows(reg, world).await;

    let mut active = (false, CAP_UNITS);
    for (routine, cap_units) in &case.changes {
        let revision = current_revision(reg, world).await;
        let cap = format_money(&Decimal::new(*cap_units as i64, 4));
        if *routine {
            apply_as(
                reg,
                &world.owner.ctx,
                "routine_on_its_own",
                Some(&cap),
                Some("USD"),
                Some(revision),
            )
            .await
            .expect("routine applies");
        } else {
            apply_as(
                reg,
                &world.owner.ctx,
                "review_everything",
                None,
                None,
                Some(revision),
            )
            .await
            .expect("review everything applies");
        }
        active = (!*routine, *cap_units);
    }
    assert_eq!(
        judged_rows(reg, world).await,
        judged_before,
        "a preset change rewrote an approval, a step or a decision"
    );
    let now_revision = current_revision(reg, world).await;
    assert_eq!(now_revision, started_at + case.changes.len() as i64);

    let out = ai_journal(reg, world, case.after_units).await;
    let (review_everything, cap_units) = active;
    let expect_held = review_everything || case.after_units > cap_units;
    assert_eq!(
        out.verdict,
        if expect_held {
            ActVerdict::Held
        } else {
            ActVerdict::Committed
        },
        "after {:?}: {out:?}",
        case.changes
    );
    let cited = json_rows(
        reg,
        &format!(
            "SELECT policy_versions->>'policy_revision' AS revision FROM \"{}\".approvals \
             WHERE approval_id = '{}'",
            world.env.schema,
            out.approval_id.expect("an approval")
        ),
    )
    .await;
    assert_eq!(
        cited[0]["revision"],
        json!(format!("default@{now_revision}")),
        "a write after the change is judged by the new revision"
    );
    if !case.changes.is_empty() {
        for id in &before_approvals {
            let earlier = json_rows(
                reg,
                &format!(
                    "SELECT policy_versions->>'policy_revision' AS revision FROM \"{}\".approvals \
                     WHERE approval_id = '{id}'",
                    world.env.schema
                ),
            )
            .await;
            assert_eq!(
                earlier[0]["revision"],
                json!(format!("default@{started_at}")),
                "an earlier approval keeps the revision it was judged by"
            );
        }
    }
}

pub fn corpus_prospective() -> Vec<ProspectiveCase> {
    vec![
        ProspectiveCase {
            before: vec![(true, 5), (false, 120_000)],
            changes: vec![(false, 0)],
            after_units: 10,
        },
        ProspectiveCase {
            before: vec![(true, 1), (true, 2), (false, 3)],
            changes: vec![(true, 50_000_000)],
            after_units: 30_000_000,
        },
        ProspectiveCase {
            before: vec![(false, 777)],
            changes: vec![(true, 100), (false, 0), (true, 9_999_999)],
            after_units: 9_999_999,
        },
        ProspectiveCase {
            before: vec![],
            changes: vec![],
            after_units: 5,
        },
        ProspectiveCase {
            before: vec![(true, 9)],
            changes: vec![(true, 1)],
            after_units: 2,
        },
    ]
}

// ---------------------------------------------------------------------------
// Property 17: Coming up over the database
// ---------------------------------------------------------------------------

/// A generated set of books and a fixed date.
#[derive(Debug, Clone)]
pub struct ComingCase {
    /// The workspace's today: a day in May, June or July 2020, the months whose
    /// periods the fixture holds open.
    pub month: u32,
    pub day: u32,
    pub days: i64,
    /// Customer invoices: due offset from today, units, whether still open.
    pub receivables: Vec<(i64, u64, bool)>,
    /// Supplier bills: due offset, units, whether still open, whether a
    /// registered bill drove it.
    pub payables: Vec<(i64, u64, bool, bool)>,
    /// Registered bills: supplier (0 to 3), invoice date offset, lifecycle.
    pub bills: Vec<(usize, i64, usize)>,
    /// Bank accounts: whether active, and their imports (days before today, status).
    pub accounts: Vec<(bool, Vec<(i64, usize)>)>,
}

const BILL_LIFECYCLES: [&str; 7] = [
    "RECEIVED",
    "SUBMITTED",
    "APPROVED",
    "REJECTED",
    "POSTED",
    "CANCELLED",
    "DUPLICATE",
];
const IMPORT_STATUSES: [&str; 4] = ["STAGED", "PARSED", "COMMITTED", "FAILED"];

fn p17_id(table: u128, n: usize) -> Uuid {
    Uuid::from_u128((0x17u128 << 100) | (table << 32) | n as u128)
}

/// Property 17: for generated books and a fixed date, `coming_up` returns the
/// same list on repeated calls, and for the row-backed sources it equals the pure
/// source functions applied to the rows the case wrote (the fetch neither drops,
/// invents nor misdates anything); the list is ordered by (date, kind, id) with
/// unique keys; and a member without `ledger:read` is refused.
pub async fn p17_coming_up_over_the_database(reg: &DbRegistry, world: &World, case: &ComingCase) {
    use chrono::{Duration, NaiveDate};
    use core_lib::finance::reporting::coming_up::{
        assemble, BankAccountRow, BillRow, DueRow, PeriodRow, Window,
    };
    let today = NaiveDate::from_ymd_opt(2020, case.month, case.day).unwrap();
    let entity = world.env.entity_id;
    let book = world.env.book_id;
    let s = &world.env.schema;

    // The books of this case, replacing the last one's. Row-level triggers and
    // foreign keys are off for this transaction only, so each table can be filled
    // with just the facts the read looks at.
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{s}\", public"))
        .await
        .expect("search_path");
    tx.execute_unprepared("SET LOCAL session_replication_role = replica")
        .await
        .expect("replica role");
    for sql in [
        "DELETE FROM ar_open_items WHERE document_number LIKE 'p17-%'",
        "DELETE FROM ap_open_items WHERE document_number LIKE 'p17-%'",
        "DELETE FROM ap_bills WHERE vendor_reference LIKE 'p17-%'",
        "DELETE FROM bank_imports WHERE source_name LIKE 'p17-%'",
        "DELETE FROM bank_accounts WHERE account_key LIKE 'p17-%'",
        "DELETE FROM parties WHERE external_ref LIKE 'p17-%'",
    ] {
        tx.execute_unprepared(sql)
            .await
            .expect("clear the last case");
    }
    let command = Uuid::new_v4();
    for i in 0..4 {
        tx.execute_unprepared(&format!(
            "INSERT INTO parties (party_id, entity_id, display_name, party_kind, external_ref, \
             status, created_command_id, created_by_kind, created_by_id) \
             VALUES ('{}','{entity}','P17 Party {i}','ORGANIZATION','p17-party-{i}','ACTIVE', \
             '{command}','USER','{}')",
            p17_id(1, i),
            world.owner.user
        ))
        .await
        .expect("party");
    }
    let day = |offset: i64| today + Duration::days(offset);
    let amount = |units: u64| format_money(&Decimal::new(units as i64, 4));

    let mut receivables = Vec::new();
    for (n, (offset, units, open)) in case.receivables.iter().enumerate() {
        let (lifecycle, allocated, open_amount) = if *open {
            ("OPEN", "0.0000".to_string(), amount(*units))
        } else {
            ("SETTLED", amount(*units), "0.0000".to_string())
        };
        tx.execute_unprepared(&format!(
            "INSERT INTO ar_open_items (open_item_id, entity_id, origin_header_id, party_id, \
             book_id, document_number, currency, original_amount, posted_date, due_date, \
             control_account_id, control_account_number, issue_journal_id, snapshot_digest, \
             lifecycle, allocated_total, open_amount, created_command_id) \
             VALUES ('{}','{entity}','{}','{}','{book}','p17-ar-{n}','USD','{}','{}','{}', \
             '{}','1100','{}','digest','{lifecycle}','{allocated}','{open_amount}','{command}')",
            p17_id(2, n),
            p17_id(3, n),
            p17_id(1, n % 4),
            amount(*units),
            day(offset - 30),
            day(*offset),
            p17_id(4, n),
            p17_id(5, n)
        ))
        .await
        .expect("receivable");
        if *open {
            receivables.push(DueRow {
                open_item_id: p17_id(2, n),
                header_id: p17_id(3, n),
                bill_id: None,
                party: format!("P17 Party {}", n % 4),
                number: format!("p17-ar-{n}"),
                currency: "USD".into(),
                open_amount: Decimal::new(*units as i64, 4),
                due_date: day(*offset),
            });
        }
    }
    let mut payables = Vec::new();
    for (n, (offset, units, open, has_bill)) in case.payables.iter().enumerate() {
        let (lifecycle, allocated, open_amount) = if *open {
            ("OPEN", "0.0000".to_string(), amount(*units))
        } else {
            ("SETTLED", amount(*units), "0.0000".to_string())
        };
        let bill = has_bill
            .then(|| format!("'{}'", p17_id(6, n)))
            .unwrap_or_else(|| "NULL".to_string());
        tx.execute_unprepared(&format!(
            "INSERT INTO ap_open_items (open_item_id, entity_id, origin_header_id, bill_id, \
             party_id, book_id, document_number, currency, original_amount, posted_date, \
             due_date, control_account_id, control_account_number, issue_journal_id, \
             snapshot_digest, lifecycle, allocated_total, open_amount, created_command_id) \
             VALUES ('{}','{entity}','{}',{bill},'{}','{book}','p17-ap-{n}','USD','{}','{}','{}', \
             '{}','2000','{}','digest','{lifecycle}','{allocated}','{open_amount}','{command}')",
            p17_id(7, n),
            p17_id(8, n),
            p17_id(1, n % 4),
            amount(*units),
            day(offset - 30),
            day(*offset),
            p17_id(4, n),
            p17_id(5, n)
        ))
        .await
        .expect("payable");
        if *open {
            payables.push(DueRow {
                open_item_id: p17_id(7, n),
                header_id: p17_id(8, n),
                bill_id: has_bill.then(|| p17_id(6, n)),
                party: format!("P17 Party {}", n % 4),
                number: format!("p17-ap-{n}"),
                currency: "USD".into(),
                open_amount: Decimal::new(*units as i64, 4),
                due_date: day(*offset),
            });
        }
    }
    let mut bills = Vec::new();
    for (n, (party, offset, lifecycle)) in case.bills.iter().enumerate() {
        let lifecycle = BILL_LIFECYCLES[*lifecycle];
        tx.execute_unprepared(&format!(
            "INSERT INTO ap_bills (bill_id, entity_id, header_id, party_id, vendor_reference, \
             vendor_ref_norm, vendor_invoice_date, received_channel, currency, declared_total, \
             lifecycle, created_command_id) \
             VALUES ('{}','{entity}','{}','{}','p17-bill-{n}','P17-BILL-{n}','{}','API','USD', \
             '1.0000','{lifecycle}','{command}')",
            p17_id(9, n),
            p17_id(10, n),
            p17_id(1, *party),
            day(*offset)
        ))
        .await
        .expect("bill");
        bills.push(BillRow {
            party_id: p17_id(1, *party),
            party: format!("P17 Party {party}"),
            vendor_invoice_date: day(*offset),
            lifecycle: lifecycle.to_string(),
        });
    }
    let mut accounts = Vec::new();
    for (n, (active, imports)) in case.accounts.iter().enumerate() {
        let status = if *active { "ACTIVE" } else { "CLOSED" };
        let closed_at = if *active {
            "NULL"
        } else {
            "NOW() + INTERVAL '1 day'"
        };
        tx.execute_unprepared(&format!(
            "INSERT INTO bank_accounts (bank_account_id, entity_id, account_key, display_name, \
             currency, external_ref_masked, connector, posting_role, status, opened_command_id, \
             opened_by_kind, opened_by_id, closed_at) \
             VALUES ('{}','{entity}','p17-acct-{n}','P17 Account {n}','USD','xxxx','MANUAL', \
             'LEDGER','{status}','{command}','USER','{}',{closed_at})",
            p17_id(11, n),
            world.owner.user
        ))
        .await
        .expect("bank account");
        let mut last: Option<NaiveDate> = None;
        for (k, (ago, status)) in imports.iter().enumerate() {
            let status = IMPORT_STATUSES[*status];
            let committed = day(-ago);
            let committed_at = if status == "COMMITTED" {
                format!("'{committed} 12:00:00+00'")
            } else {
                "NULL".to_string()
            };
            tx.execute_unprepared(&format!(
                "INSERT INTO bank_imports (import_id, entity_id, bank_account_id, source_kind, \
                 source_name, source_sha256, content, content_bytes, parser_name, parser_version, \
                 mapping, status, staged_command_id, staged_by_kind, staged_by_id, committed_at) \
                 VALUES ('{}','{entity}','{}','CSV','p17-import-{n}-{k}','{:064x}','\\x00',1, \
                 'csv',1,'{{}}','{status}','{command}','USER','{}',{committed_at})",
                p17_id(12, n * 100 + k),
                p17_id(11, n),
                (n * 100 + k) as u64,
                world.owner.user
            ))
            .await
            .expect("bank import");
            if status == "COMMITTED" {
                last = last.max(Some(committed));
            }
        }
        if *active {
            accounts.push(BankAccountRow {
                bank_account_id: p17_id(11, n),
                name: format!("P17 Account {n}"),
                last_committed_on: last,
            });
        }
    }
    tx.commit().await.expect("the books commit");

    // The open periods of the primary book, read apart from the module's own SQL.
    let periods: Vec<PeriodRow> = json_rows(
        reg,
        &format!(
            "SELECT p.id::text AS id, p.name, p.start_date::text AS start_date, \
                    p.end_date::text AS end_date \
             FROM \"{s}\".fiscal_periods p JOIN \"{s}\".books b ON b.id = p.book_id \
             WHERE b.kind = 'PRIMARY' AND b.lifecycle = 'ACTIVE' AND p.state = 'OPEN'"
        ),
    )
    .await
    .iter()
    .map(|r| PeriodRow {
        period_id: Uuid::parse_str(r["id"].as_str().unwrap()).unwrap(),
        name: r["name"].as_str().unwrap().to_string(),
        start_date: r["start_date"].as_str().unwrap().parse().unwrap(),
        end_date: r["end_date"].as_str().unwrap().parse().unwrap(),
    })
    .collect();

    let window = Window {
        today,
        days: case.days,
    };
    let mut expected = coming_up::receivables_due(&receivables, &window);
    expected.extend(coming_up::payables_due(&payables, &window));
    expected.extend(coming_up::period_end(&periods, &window));
    expected.extend(coming_up::expected_supplier_bills(&bills, &window));
    expected.extend(coming_up::expected_bank_statements(&accounts, &window));
    let expected = assemble(expected);

    let clock = Clock {
        timezone: "UTC".into(),
        today,
        now: chrono::Utc::now(),
    };
    let first = coming_up_read(reg, world, Who::Owner, &clock, case.days)
        .await
        .expect("coming up reads");
    let second = coming_up_read(reg, world, Who::Owner, &clock, case.days)
        .await
        .expect("coming up reads again");
    assert_eq!(first, second, "the same books and date give the same list");
    assert_eq!(first["today"], json!(today.to_string()));
    assert_eq!(first["days"], json!(case.days));

    let row_kinds = [
        coming_up::KIND_RECEIVABLE_DUE,
        coming_up::KIND_PAYABLE_DUE,
        coming_up::KIND_PERIOD_END,
        coming_up::KIND_EXPECTED_SUPPLIER_BILL,
        coming_up::KIND_EXPECTED_BANK_STATEMENT,
    ];
    let items = first["items"].as_array().expect("items");
    let from_rows: Vec<Json> = items
        .iter()
        .filter(|i| row_kinds.iter().any(|k| i["kind"] == json!(k)))
        .cloned()
        .collect();
    assert_eq!(
        Json::Array(from_rows),
        serde_json::to_value(&expected).unwrap(),
        "the read equals the pure sources over the rows written ({case:?})"
    );
    assert_eq!(first["count"], json!(items.len()));
    let keys: BTreeSet<&str> = items.iter().map(|i| i["key"].as_str().unwrap()).collect();
    assert_eq!(keys.len(), items.len(), "keys are unique");
    let order: Vec<(String, String, String)> = items
        .iter()
        .map(|i| {
            (
                i["date"].as_str().unwrap().to_string(),
                i["kind"].as_str().unwrap().to_string(),
                i["id"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let mut sorted = order.clone();
    sorted.sort();
    assert_eq!(order, sorted, "ordered by (date, kind, id)");

    // No read scope, no list.
    let err = coming_up_read(reg, world, Who::Blind, &clock, case.days)
        .await
        .expect_err("a member without ledger:read is refused");
    assert_eq!(
        (err.code(), err.reason()),
        ("FORBIDDEN", "scope:ledger:read")
    );
}

/// The Coming-up read for `who` on a given clock.
pub async fn coming_up_read(
    reg: &DbRegistry,
    world: &World,
    who: Who,
    clock: &Clock,
    days: i64,
) -> Result<Json, CommandError> {
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        world.env.schema
    ))
    .await
    .expect("search_path");
    let out = coming_up::coming_up_on(&tx, reg, &world.member(who).ctx, clock, days).await;
    tx.commit().await.expect("commit");
    out
}

pub fn corpus_coming() -> Vec<ComingCase> {
    vec![
        // Everything at once, mid-June.
        ComingCase {
            month: 6,
            day: 20,
            days: 14,
            receivables: vec![
                (-40, 1_250_000, true),
                (3, 5, true),
                (14, 7, true),
                (15, 9, true),
                (2, 11, false),
            ],
            payables: vec![
                (-1, 100, true, true),
                (0, 200, true, false),
                (30, 300, true, true),
                (5, 400, false, true),
            ],
            bills: vec![
                (0, -45, 4),
                (0, -75, 4),
                (0, -105, 0),
                (1, -45, 4),
                (1, -75, 4),
                (1, -105, 4),
                (1, 2, 0),
                (2, -45, 5),
                (2, -75, 4),
                (2, -105, 4),
            ],
            accounts: vec![
                (true, vec![]),
                (true, vec![(10, 2)]),
                (true, vec![(36, 2), (3, 0), (1, 3)]),
                (false, vec![]),
                (true, vec![(35, 2)]),
            ],
        },
        // Empty books: only the period end can appear.
        ComingCase {
            month: 7,
            day: 25,
            days: 14,
            receivables: vec![],
            payables: vec![],
            bills: vec![],
            accounts: vec![],
        },
        // A short window and a long one over the same dates.
        ComingCase {
            month: 5,
            day: 2,
            days: 1,
            receivables: vec![(1, 10, true), (2, 20, true), (-200, 30, true)],
            payables: vec![(1, 10, true, false), (2, 20, true, true)],
            bills: vec![],
            accounts: vec![(true, vec![(40, 2)])],
        },
        ComingCase {
            month: 5,
            day: 2,
            days: 90,
            receivables: vec![(1, 10, true), (89, 20, true), (92, 30, true)],
            payables: vec![(88, 10, true, false)],
            bills: vec![(0, -20, 4), (0, -50, 4), (0, -80, 4)],
            accounts: vec![(true, vec![])],
        },
    ]
}

// ---------------------------------------------------------------------------
// The journal-path scenario (requirement 10.5, interim)
// ---------------------------------------------------------------------------

/// The roadmap scenario on the journal path, end to end: a person switches to
/// Routine on its own with a cap; a REST-invoked journal under the cap posts on
/// its own and appears in Done for you; one over it is held and appears in Needs
/// you as Reject only, and approving it is refused; Undo reverses the one that
/// posted, once.
pub async fn the_routine_scenario_on_the_journal_path(reg: &DbRegistry, world: &World) {
    // A person puts the workspace on Review everything, then on Routine with a cap.
    let revision = current_revision(reg, world).await;
    apply_as(
        reg,
        &world.owner.ctx,
        "review_everything",
        None,
        None,
        Some(revision),
    )
    .await
    .expect("Review everything applies");
    let read = autonomy_read(reg, world, Who::Owner).await;
    assert_eq!(read["preset"], json!("review_everything"));
    assert_eq!(read["can_change"], json!(true));
    for who in [Who::Manager, Who::Clerk] {
        assert_eq!(
            autonomy_read(reg, world, who).await["can_change"],
            json!(false),
            "{who:?} cannot change it"
        );
    }
    // Nothing runs on its own yet: the same journal is held.
    let held_first = ai_journal(reg, world, 250_000).await;
    assert_eq!(held_first.verdict, ActVerdict::Held, "{held_first:?}");

    let revision = current_revision(reg, world).await;
    let applied = apply_as(
        reg,
        &world.owner.ctx,
        "routine_on_its_own",
        Some("1000"),
        Some("USD"),
        Some(revision),
    )
    .await
    .expect("Routine applies");
    assert_eq!(applied["cap"], json!("1000.0000"), "the cap is canonical");
    let read = autonomy_read(reg, world, Who::Owner).await;
    assert_eq!(read["preset"], json!("routine_on_its_own"));
    assert_eq!(read["cap"], json!("1000.0000"));
    assert_eq!(read["currency"], json!("USD"));
    assert_eq!(read["revision"], applied["revision"]);
    assert!(
        read["summary"]
            .as_str()
            .unwrap()
            .starts_with("Journals up to 1000.0000 USD"),
        "{read}"
    );
    assert!(read["rules"].as_array().unwrap().iter().any(|r| r["words"]
        == json!("Done on its own: Post journals up to 1000.0000 USD in an open period")));
    assert!(read["always_person"]
        .as_array()
        .unwrap()
        .contains(&json!("Releasing a payment always needs a person")));
    assert!(read["never"]
        .as_array()
        .unwrap()
        .contains(&json!("Change these autonomy settings or any other policy")));

    // Under the cap, over REST: posted on its own, listed in Done for you.
    let under = ai_journal(reg, world, 250_000).await;
    assert_eq!(under.verdict, ActVerdict::Committed, "{under:?}");
    let under_id = under.approval_id.expect("an approval");
    let journal_id =
        core_lib::finance::posting::journal_identity(&under.command_id.expect("a command"));
    let (done, _) = list_all(reg, world, Who::Owner, 50).await;
    let entry = done
        .iter()
        .find(|i| i["approval_id"] == json!(under_id.to_string()))
        .expect("the journal is done for you");
    assert_eq!(entry["state"], json!("done"));
    assert_eq!(
        entry["rule"]["text"],
        json!("Done on its own: Post journals up to 1000.0000 USD in an open period"),
        "{entry}"
    );
    assert_eq!(entry["channel"], json!("REST"));

    // Over the cap: held, Reject only in Needs you, and not approvable there.
    let over = ai_journal(reg, world, CAP_UNITS + 1).await;
    assert_eq!(over.verdict, ActVerdict::Held, "{over:?}");
    let over_id = over.approval_id.expect("an approval");
    let (items, _) = needs_you_all(reg, world, Who::Owner, 50).await;
    let row = item_for(&items, &format!("approval:{over_id}")).expect("held, so it waits for you");
    assert_eq!(row["decide"]["kind"], json!("reject_only"), "{row}");
    assert_eq!(row["decide"]["why"], json!(needs_you::HELD_AI_WHY));
    assert_eq!(
        row["decide"]["ask_copilot"],
        json!({"kind": "ai_action", "id": over_id.to_string()})
    );
    assert_eq!(row["waiting_reason"]["code"], json!("policy_hold"));
    assert!(
        row["rule"]["text"]
            .as_str()
            .unwrap()
            .starts_with("Held: outside what Routine on its own does without a person"),
        "{row}"
    );
    assert!(item_for(&items, &format!("approval:{under_id}")).is_none());
    let before = approval_facts(reg, world, over_id).await;
    let err = workflow_service::decide_approval_command(
        reg,
        &world.manager.ctx,
        &decide_key("scenario-approve"),
        over_id,
        ApprovalStepDecision::Approve,
        None,
    )
    .await
    .expect_err("approving a held AI write is refused");
    assert_eq!(
        (err.code(), err.reason()),
        ("FORBIDDEN", "ai_write_has_no_executor")
    );
    assert_eq!(approval_facts(reg, world, over_id).await, before);
    let (done, _) = list_all(reg, world, Who::Owner, 50).await;
    assert!(
        done.iter()
            .all(|i| i["approval_id"] != json!(over_id.to_string())),
        "a held write is not done for you"
    );

    // Undo reverses the one that posted, once.
    let (replayed, result) = undo_call(
        reg,
        world,
        Who::Owner,
        &format!("scenario-undo-{}", Uuid::new_v4()),
        under_id,
        When::Default,
    )
    .await
    .expect("the owner undoes it");
    assert!(!replayed);
    assert_eq!(result["already"], json!(false), "{result}");
    assert_eq!(reversals_of(reg, world, journal_id).await.len(), 1);
    let (done, _) = list_all(reg, world, Who::Owner, 50).await;
    let entry = done
        .iter()
        .find(|i| i["approval_id"] == json!(under_id.to_string()))
        .expect("still listed, now as undone");
    assert_eq!(entry["state"], json!("undone"), "{entry}");
    let (_, again) = undo_call(
        reg,
        world,
        Who::Manager,
        &format!("scenario-undo-{}", Uuid::new_v4()),
        under_id,
        When::Default,
    )
    .await
    .expect("a second undo answers");
    assert_eq!(again["already"], json!(true));
    assert_eq!(reversals_of(reg, world, journal_id).await.len(), 1);
}

/// The autonomy read is a pure read, a worker and a clerk cannot change the
/// preset, and an unmapped read of the settings by a non-owner still says who
/// can change them.
pub async fn the_autonomy_settings_read_writes_nothing(reg: &DbRegistry, world: &World) {
    let before = policy_state(reg, world).await;
    let receipts = count(reg, world, "command_receipts").await;
    for who in [Who::Owner, Who::Manager, Who::Clerk, Who::Blind] {
        let read = autonomy_read(reg, world, who).await;
        assert!(read["revision"].as_i64().unwrap() >= 1);
        assert_eq!(
            read["who_can_change"],
            json!("Only the company owner can change this")
        );
        assert_eq!(read["base_currency"], json!("USD"));
    }
    assert_eq!(policy_state(reg, world).await, before);
    assert_eq!(count(reg, world, "command_receipts").await, receipts);
}

// ---------------------------------------------------------------------------
// 3g review: who activated a set, custom rules in their own words, writers of
// the default set serialising, and Coming up in the workspace's time zone
// ---------------------------------------------------------------------------

/// Run statements in one transaction with row-level triggers and foreign keys
/// off, so a fixture can set exactly the facts a read looks at.
async fn as_replica(reg: &DbRegistry, world: &World, statements: Vec<String>) {
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        world.env.schema
    ))
    .await
    .expect("search_path");
    tx.execute_unprepared("SET LOCAL session_replication_role = replica")
        .await
        .expect("replica role");
    for sql in statements {
        tx.execute_unprepared(&sql)
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
    }
    tx.commit().await.expect("commit");
}

fn one_rule(key: &str, effect: PolicyEffect, condition: Json) -> NewPolicyRule {
    NewPolicyRule {
        rule_key: key.into(),
        name: format!("Rule {key}"),
        ordinal: 1,
        effect,
        condition,
        approval_spec: None,
    }
}

/// Revisions of the `default` set whose stored digest is not the digest of the
/// rules stored under it: a set another writer's rules were grafted onto.
async fn grafted_revisions(reg: &DbRegistry, world: &World) -> Vec<i64> {
    use core_lib::finance::workflow::policy;
    let sets = json_rows(
        reg,
        &format!(
            "SELECT policy_set_id::text AS id, revision, rules_digest \
             FROM \"{}\".policy_sets WHERE name = 'default' ORDER BY revision",
            world.env.schema
        ),
    )
    .await;
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        world.env.schema
    ))
    .await
    .expect("search_path");
    let mut grafted = Vec::new();
    for set in &sets {
        let id = Uuid::parse_str(set["id"].as_str().unwrap()).unwrap();
        let rules: Vec<NewPolicyRule> = policy::rules_for(&tx, &id)
            .await
            .expect("rules")
            .into_iter()
            .map(|r| NewPolicyRule {
                rule_key: r.rule_key,
                name: r.name,
                ordinal: r.ordinal,
                effect: r.effect,
                condition: r.condition,
                approval_spec: r.approval_spec,
            })
            .collect();
        if set["rules_digest"].as_str() != Some(policy::rules_digest(&rules).as_str()) {
            grafted.push(set["revision"].as_i64().unwrap());
        }
    }
    tx.rollback().await.expect("rollback");
    grafted
}

/// A draft activated later is attributed to the person who activated it, on the
/// day they did (requirement 5.1), and a Custom set's rules read from their own
/// conditions: a rule that shares a preset rule's key is never worded as that
/// preset rule (requirement 5.5).
pub async fn a_draft_activated_later_is_attributed_to_who_activated_it(
    reg: &DbRegistry,
    world: &World,
) {
    use chrono::{DateTime, Utc};
    let before = autonomy_read(reg, world, Who::Owner).await;
    let custom = NewPolicySet {
        name: presets::review_everything().name,
        description: None,
        default_effect: PolicyEffect::RequireApproval,
        rules: vec![
            NewPolicyRule {
                ordinal: 1,
                ..one_rule(presets::RULE_CLOSED_PERIOD, PolicyEffect::Allow, json!([]))
            },
            NewPolicyRule {
                ordinal: 2,
                ..one_rule(
                    presets::RULE_ROUTINE_JOURNAL,
                    PolicyEffect::Allow,
                    json!([
                        {"op": "command_in",
                         "values": ["journal.post", "journal.reverse", "payments.release"]},
                        {"op": "amount_lte", "currency": "USD", "value": "5000"}
                    ]),
                )
            },
        ],
        activate: false,
    };
    let exec = workflow_service::upsert_policy_set(
        reg,
        &world.owner.ctx,
        &format!("draft-{}", Uuid::new_v4()),
        custom,
    )
    .await
    .expect("the draft is stored");
    let (Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. }) = exec;
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    let revision = receipt.result.expect("a result")["revision"]
        .as_i64()
        .expect("a revision");

    // A draft changes nothing the read shows.
    let drafted = autonomy_read(reg, world, Who::Owner).await;
    assert_eq!(drafted["revision"], before["revision"]);
    assert_eq!(drafted["changed_at"], before["changed_at"]);
    assert_eq!(drafted["changed_by_name"], before["changed_by_name"]);

    // A second owner activates it later.
    let second = Uuid::new_v4();
    let scopes = OWNER_SCOPES
        .iter()
        .map(|s| format!("'{s}'"))
        .collect::<Vec<_>>()
        .join(",");
    reg.catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.users (id,email,password_hash,first_name,last_name) \
             VALUES ('{second}','{second}@surface.test','!external-auth','Olive','Owner')"
        ))
        .await
        .expect("second owner user");
    reg.catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.entity_memberships (entity_id,user_id,role,granted_scopes) \
             VALUES ('{}','{second}','COMPANY_OWNER',ARRAY[{scopes}]::text[])",
            world.env.entity_id
        ))
        .await
        .expect("second owner membership");
    let second = member(reg, &world.env, second, OWNER_SCOPES).await;
    assert!(second.ctx.has_capability("policy:manage"));
    tokio::time::sleep(std::time::Duration::from_millis(60)).await;
    let exec = workflow_service::activate_policy_set(
        reg,
        &second.ctx,
        &format!("activate-{}", Uuid::new_v4()),
        "default",
        revision as i32,
    )
    .await
    .expect("the draft activates");
    let (Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. }) = exec;
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");

    let read = autonomy_read(reg, world, Who::Owner).await;
    assert_eq!(read["revision"], json!(revision));
    assert_eq!(read["preset"], json!("custom"));
    assert_eq!(
        read["changed_by_name"],
        json!("Olive Owner"),
        "the person who activated it, not the one who drafted it"
    );
    let changed_at: DateTime<Utc> = read["changed_at"]
        .as_str()
        .expect("a time")
        .parse()
        .expect("an instant");
    let drafted_at: DateTime<Utc> = json_rows(
        reg,
        &format!(
            "SELECT created_at FROM \"{}\".policy_sets WHERE name = 'default' AND revision = {revision}",
            world.env.schema
        ),
    )
    .await[0]["created_at"]
        .as_str()
        .unwrap()
        .parse()
        .expect("an instant");
    assert!(
        changed_at > drafted_at,
        "changed_at {changed_at} is the activation, after the draft {drafted_at}"
    );

    let rules = read["rules"].as_array().expect("rules");
    assert_eq!(rules.len(), 2);
    assert_eq!(
        rules[0]["words"],
        json!("Done on its own: Rule closed-period. No conditions are stated.")
    );
    let routine = rules[1]["words"].as_str().expect("words");
    assert!(
        routine.starts_with("Done on its own: Rule routine-journal. Applies when "),
        "{routine}"
    );
    assert!(
        routine.contains("the amount is at most 5000.0000 USD"),
        "{routine}"
    );
    assert!(!routine.contains("in an open period"), "{routine}");
    assert!(!routine.contains("not open"), "{routine}");

    // Leave the workspace on the owner's preset again.
    apply_as(
        reg,
        &world.owner.ctx,
        "review_everything",
        None,
        None,
        Some(revision),
    )
    .await
    .expect("the owner restores a preset");
    let restored = autonomy_read(reg, world, Who::Owner).await;
    assert_eq!(restored["preset"], json!("review_everything"));
    assert_ne!(restored["changed_by_name"], json!("Olive Owner"));
}

/// Every writer of the `default` set takes the same lock before it reads the
/// highest revision, so racing writers never pick one revision and graft rules
/// onto each other's row: revisions stay contiguous, each set's digest is the
/// digest of its own rules, and exactly the newest is active.
pub async fn writers_of_the_default_set_serialise(reg: &DbRegistry, world: &World) {
    for round in 0..6 {
        let current = current_revision(reg, world).await;
        let custom = NewPolicySet {
            name: presets::review_everything().name,
            description: None,
            default_effect: PolicyEffect::RequireApproval,
            rules: vec![one_rule(
                "race-custom",
                PolicyEffect::RequireApproval,
                json!([{"op": "command_in", "values": ["journal.post"]}]),
            )],
            activate: true,
        };
        let upsert_key = format!("race-{round}-{}", Uuid::new_v4());
        let (applied, upserted) = tokio::join!(
            apply_as(
                reg,
                &world.owner.ctx,
                "routine_on_its_own",
                Some("2000.0000"),
                Some("USD"),
                Some(current)
            ),
            workflow_service::upsert_policy_set(reg, &world.owner.ctx, &upsert_key, custom)
        );
        upserted.expect("the upsert commits");
        if let Err(refused) = applied {
            assert_eq!(
                (refused.code(), refused.reason()),
                ("VERSION_CONFLICT", autonomy::STALE_POLICY_REVISION),
                "a preset that lost the race is refused as stale"
            );
        }
    }
    let state = policy_state(reg, world).await;
    let revisions: Vec<i64> = state
        .iter()
        .map(|r| r["revision"].as_i64().unwrap())
        .collect();
    assert_eq!(
        revisions,
        (1..=revisions.len() as i64).collect::<Vec<_>>(),
        "revisions are contiguous"
    );
    let active: Vec<i64> = state
        .iter()
        .filter(|r| r["status"] == json!("ACTIVE"))
        .map(|r| r["revision"].as_i64().unwrap())
        .collect();
    assert_eq!(active, vec![*revisions.last().unwrap()]);
    assert_eq!(grafted_revisions(reg, world).await, Vec::<i64>::new());
}

/// A first AI write (the gate creates "Review everything") racing a first
/// "Routine on its own" on a workspace with no set: one revision results, the
/// rules in it are the winner's own, and the loser is refused as stale or reads
/// the winner's set. Takes a workspace of its own, since it clears the policy
/// tables between rounds.
pub async fn a_first_ai_write_and_a_first_preset_do_not_graft(reg: &DbRegistry, world: &World) {
    for round in 0..4 {
        as_replica(
            reg,
            world,
            vec![
                "DELETE FROM policy_decisions".into(),
                "DELETE FROM policy_rules".into(),
                "DELETE FROM policy_sets".into(),
            ],
        )
        .await;
        let (gate, applied) = tokio::join!(
            ai_journal(reg, world, 40_000_000),
            apply_as(
                reg,
                &world.owner.ctx,
                "routine_on_its_own",
                Some("3000.0000"),
                Some("USD"),
                Some(0)
            )
        );
        assert_eq!(gate.verdict, ActVerdict::Held, "round {round}: {gate:?}");
        if let Err(refused) = applied {
            assert_eq!(
                (refused.code(), refused.reason()),
                ("VERSION_CONFLICT", autonomy::STALE_POLICY_REVISION),
                "round {round}"
            );
        }
        let state = policy_state(reg, world).await;
        assert_eq!(
            state.len(),
            1,
            "round {round}: one first revision: {state:?}"
        );
        assert_eq!(
            grafted_revisions(reg, world).await,
            Vec::<i64>::new(),
            "round {round}: no rules grafted onto another writer's set: {state:?}"
        );
        let read = autonomy_read(reg, world, Who::Owner).await;
        assert_ne!(read["preset"], json!("custom"), "round {round}: {read}");
    }
}

/// The workspace clock reads the entity profile's time zone and falls back to
/// UTC for one Postgres does not know; the two expiry sources and the statement
/// source then date their rows in that zone, across midnight UTC.
pub async fn coming_up_dates_in_the_workspace_zone(reg: &DbRegistry, world: &World) {
    use chrono::{NaiveDate, TimeZone, Utc};
    let s = &world.env.schema;
    let entity = world.env.entity_id;
    let set_zone = |zone: &'static str| async move {
        reg.tenant_pool
            .execute_unprepared(&format!(
                "UPDATE \"{s}\".legal_entity_profile SET accounting_timezone = '{zone}'"
            ))
            .await
            .expect("the zone is set");
    };
    let read_clock = || async {
        let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
        let tx = conn.begin().await.expect("begin");
        tx.execute_unprepared(&format!("SET LOCAL search_path TO \"{s}\", public"))
            .await
            .expect("search_path");
        let clock = coming_up::clock(&tx, &world.owner.ctx)
            .await
            .expect("the clock reads");
        tx.commit().await.expect("commit");
        clock
    };
    let local_today = |zone: &'static str| async move {
        json_rows(
            reg,
            &format!("SELECT (NOW() AT TIME ZONE '{zone}')::date::text AS d"),
        )
        .await[0]["d"]
            .as_str()
            .unwrap()
            .parse::<NaiveDate>()
            .unwrap()
    };

    set_zone("Asia/Kolkata").await;
    let (early, clock, late) = (
        local_today("Asia/Kolkata").await,
        read_clock().await,
        local_today("Asia/Kolkata").await,
    );
    assert_eq!(clock.timezone, "Asia/Kolkata");
    assert!(
        clock.today == early || clock.today == late,
        "today {} is Kolkata's date",
        clock.today
    );
    set_zone("Not/AZone").await;
    let clock = read_clock().await;
    assert_eq!(
        clock.timezone, "UTC",
        "a zone Postgres does not know reads as UTC"
    );
    set_zone("Asia/Kolkata").await;

    // Rows that fall either side of midnight UTC and of midnight in Kolkata.
    let tctx = &world.owner.tctx;
    let approval = fabricate_held(reg, world, "journal.post", world.owner.user, "zone", true)
        .await
        .key
        .trim_start_matches("approval:")
        .to_string();
    let convo = conv_store::create_conversation(reg, tctx, Some("zone"))
        .await
        .expect("a conversation");
    let run = conv_store::create_run(
        reg,
        tctx,
        convo.id,
        conv_store::NewRun {
            mode: RunMode::Act,
            provider_id: None,
            model_id: None,
            step_budget: 4,
            tool_call_budget: 4,
            token_budget: None,
            deadline: None,
            idempotency_key: None,
            profile: None,
        },
    )
    .await
    .expect("a run");
    // Dates are relative to the real day, since the approval and proposal reads
    // drop what has already lapsed by the database's own clock. `d` is a UTC
    // day a few days out: 20:30 UTC is 02:00 the next day in Kolkata, 19:00 UTC
    // is 00:30 the next day.
    let today = Utc::now().date_naive();
    let d = today + chrono::Duration::days(3);
    let approval_expires = format!("{d} 20:30:00+00");
    let proposal_expires = Utc.from_utc_datetime(
        &(d + chrono::Duration::days(1))
            .and_hms_opt(19, 0, 0)
            .unwrap(),
    );
    let proposal = park_proposal_until(reg, tctx, run.id, proposal_expires).await;
    // A statement committed at 20:00 UTC the day before the stale line is one
    // day inside the 35 days in Kolkata (local date: the stale line itself) and
    // one day outside in UTC.
    let stale_line = today - chrono::Duration::days(coming_up::STALE_STATEMENT_DAYS);
    let committed_at = format!("{} 20:00:00+00", stale_line - chrono::Duration::days(1));
    reg.tenant_pool
        .execute_unprepared(&format!(
            "UPDATE \"{s}\".ai_runs SET status = 'awaiting_approval', updated_at = NOW() \
             WHERE id = '{}'",
            run.id
        ))
        .await
        .expect("the run parks awaiting approval");
    let account = Uuid::new_v4();
    let command = Uuid::new_v4();
    as_replica(
        reg,
        world,
        vec![
            format!(
                "UPDATE approvals SET expires_at = '{approval_expires}' \
                 WHERE approval_id = '{approval}'"
            ),
            format!(
                "INSERT INTO bank_accounts (bank_account_id, entity_id, account_key, display_name, \
                 currency, external_ref_masked, connector, posting_role, status, opened_command_id, \
                 opened_by_kind, opened_by_id) \
                 VALUES ('{account}','{entity}','zone-acct','Zone Account','USD','xxxx','MANUAL', \
                 'LEDGER','ACTIVE','{command}','USER','{}')",
                world.owner.user
            ),
            format!(
                "INSERT INTO bank_imports (import_id, entity_id, bank_account_id, source_kind, \
                 source_name, source_sha256, content, content_bytes, parser_name, parser_version, \
                 mapping, status, staged_command_id, staged_by_kind, staged_by_id, committed_at) \
                 VALUES ('{}','{entity}','{account}','CSV','zone-import','{:064x}','\\x00',1, \
                 'csv',1,'{{}}','COMMITTED','{command}','USER','{}','{committed_at}')",
                Uuid::new_v4(),
                1u64,
                world.owner.user
            ),
        ],
    )
    .await;

    let on = |zone: &str| Clock {
        timezone: zone.into(),
        today,
        now: Utc::now(),
    };
    let dated = |read: &Json| -> BTreeSet<(String, String, String)> {
        read["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|i| {
                [
                    coming_up::KIND_APPROVAL_EXPIRING,
                    coming_up::KIND_PROPOSAL_EXPIRING,
                    coming_up::KIND_EXPECTED_BANK_STATEMENT,
                ]
                .iter()
                .any(|k| i["kind"] == json!(k))
                    && [
                        approval.as_str(),
                        &proposal.to_string(),
                        &account.to_string(),
                    ]
                    .contains(&i["id"].as_str().unwrap())
            })
            .map(|i| {
                (
                    i["kind"].as_str().unwrap().to_string(),
                    i["id"].as_str().unwrap().to_string(),
                    i["date"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    };
    let day = |offset: i64| (d + chrono::Duration::days(offset)).to_string();
    let expect = |approval_on: String, proposal_on: String, statement_on: Option<String>| {
        let mut rows = BTreeSet::from([
            (
                coming_up::KIND_APPROVAL_EXPIRING.to_string(),
                approval.clone(),
                approval_on,
            ),
            (
                coming_up::KIND_PROPOSAL_EXPIRING.to_string(),
                proposal.to_string(),
                proposal_on,
            ),
        ]);
        if let Some(on) = statement_on {
            rows.insert((
                coming_up::KIND_EXPECTED_BANK_STATEMENT.to_string(),
                account.to_string(),
                on,
            ));
        }
        rows
    };

    let kolkata = coming_up_read(reg, world, Who::Owner, &on("Asia/Kolkata"), 14)
        .await
        .expect("coming up reads in Kolkata");
    assert_eq!(
        dated(&kolkata),
        expect(day(1), day(2), None),
        "dated in Kolkata, where the statement is still fresh: {kolkata}"
    );
    let utc = coming_up_read(reg, world, Who::Owner, &on("UTC"), 14)
        .await
        .expect("coming up reads in UTC");
    assert_eq!(
        dated(&utc),
        expect(day(0), day(1), Some(today.to_string())),
        "the same rows dated in UTC, where the statement is stale: {utc}"
    );

    // A chat proposal is its owner's alone; the statement is the workspace's.
    let other = coming_up_read(reg, world, Who::Manager, &on("UTC"), 14)
        .await
        .expect("coming up reads for another member");
    let seen = dated(&other);
    assert!(
        seen.iter()
            .all(|(kind, _, _)| kind != coming_up::KIND_PROPOSAL_EXPIRING),
        "a chat proposal is its owner's alone: {other}"
    );
    assert!(seen.contains(&(
        coming_up::KIND_EXPECTED_BANK_STATEMENT.to_string(),
        account.to_string(),
        today.to_string()
    )));

    set_zone("UTC").await;
    as_replica(
        reg,
        world,
        vec![
            "DELETE FROM bank_imports WHERE source_name = 'zone-import'".into(),
            "DELETE FROM bank_accounts WHERE account_key = 'zone-acct'".into(),
            format!("DELETE FROM approvals WHERE approval_id = '{approval}'"),
        ],
    )
    .await;
}

// ---------------------------------------------------------------------------
// In-app notifications (3h, requirements 8.1 to 8.5)
// ---------------------------------------------------------------------------

/// `reads/workflow/inbox_state` as `who` reads it.
pub async fn inbox_state_read(reg: &DbRegistry, world: &World, who: Who) -> Json {
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        world.env.schema
    ))
    .await
    .expect("search_path");
    let out = inbox::inbox_state(&tx, reg, &world.member(who).ctx)
        .await
        .expect("the inbox reads");
    tx.commit().await.expect("commit");
    out
}

/// `workflow.inbox.mark_seen` as `ctx` under `key`: the receipt's result.
async fn mark_seen_as(
    reg: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    key: &str,
    seen_through: chrono::DateTime<chrono::Utc>,
) -> Result<Json, CommandError> {
    let exec = inbox::mark_seen(reg, ctx, key, seen_through).await?;
    let (Execution::Committed { receipt, .. } | Execution::Replay { receipt, .. }) = exec;
    assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{receipt:?}");
    Ok(receipt.result.expect("a result"))
}

fn instant(raw: &Json) -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::parse_from_rfc3339(raw.as_str().expect("a timestamp"))
        .expect("an RFC 3339 timestamp")
        .with_timezone(&chrono::Utc)
}

async fn cursor_row(reg: &DbRegistry, world: &World, who: Who) -> Option<Json> {
    json_rows(
        reg,
        &format!(
            "SELECT seen_through::text AS seen_through, row_version, entity_id::text AS entity_id, \
                    user_id::text AS user_id \
             FROM \"{}\".notification_cursors WHERE membership_id = '{}'",
            world.env.schema,
            world.member(who).ctx.membership_id()
        ),
    )
    .await
    .into_iter()
    .next()
}

/// The seen cursor over the database (Property 27's storage half, requirements
/// 8.1 to 8.5): a person who never looked has no cursor and everything is new;
/// marking the newest listed item seen leaves nothing new until a later item
/// arrives; the cursor never moves back, never passes the server's time, is
/// per person, replays under its key, is refused to a service principal with
/// nothing written, and resolves or hides no item.
pub async fn the_seen_cursor_over_the_database(reg: &DbRegistry, world: &World) {
    // No cursor yet: everything that waits is new, and nothing is stored.
    let first = suggest(reg, world, 1).await;
    let second = suggest(reg, world, 2).await;
    let before = inbox_state_read(reg, world, Who::Owner).await;
    assert_eq!(before["seen_through"], Json::Null);
    let waiting = before["count"].as_i64().unwrap();
    assert!(waiting >= 2, "the two suggestions wait for the owner");
    assert_eq!(before["unseen_count"], json!(waiting));
    let listed = before["newest"].as_array().unwrap();
    assert!(listed.len() <= inbox::NEWEST);
    assert!(
        listed
            .windows(2)
            .all(|w| instant(&w[0]["created_at"]) >= instant(&w[1]["created_at"])),
        "newest first"
    );
    assert!(item_for(listed, &format!("suggestion:{}", second.id)).is_some());
    assert!(cursor_row(reg, world, Who::Owner).await.is_none());
    let (needs_before, count_before) = needs_you_all(reg, world, Who::Owner, 50).await;

    // The client sends the newest listed item's time; the person's cursor
    // moves there and everything listed is seen.
    let newest = instant(&listed[0]["created_at"]);
    let key = format!("seen-{}", Uuid::new_v4());
    let result = mark_seen_as(reg, &world.owner.ctx, &key, newest)
        .await
        .expect("marked");
    assert_eq!(result["advanced"], json!(true));
    assert_eq!(instant(&result["seen_through"]), newest);
    let row = cursor_row(reg, world, Who::Owner).await.expect("a cursor");
    assert_eq!(row["row_version"], json!(1));
    assert_eq!(row["entity_id"], json!(world.env.entity_id.to_string()));
    assert_eq!(row["user_id"], json!(world.owner.user.to_string()));
    let after = inbox_state_read(reg, world, Who::Owner).await;
    assert_eq!(instant(&after["seen_through"]), newest);
    assert_eq!(after["unseen_count"], json!(0));
    assert_eq!(after["count"], json!(waiting), "seen hides nothing");

    // Seen state resolves and hides nothing (8.4): Needs you is unchanged.
    let (needs_after, count_after) = needs_you_all(reg, world, Who::Owner, 50).await;
    assert_eq!(needs_after, needs_before);
    assert_eq!(count_after, count_before);
    assert_eq!(suggestion_status(reg, world, first.id).await, "PENDING");

    // Another person's cursor is their own (per person per workspace).
    let manager = inbox_state_read(reg, world, Who::Manager).await;
    assert_eq!(manager["seen_through"], Json::Null);
    assert_eq!(manager["unseen_count"], manager["count"]);
    assert!(cursor_row(reg, world, Who::Manager).await.is_none());

    // The same key and time replay the first receipt without writing again.
    let replay = mark_seen_as(reg, &world.owner.ctx, &key, newest)
        .await
        .expect("replays");
    assert_eq!(replay, result);
    assert_eq!(
        cursor_row(reg, world, Who::Owner).await.unwrap()["row_version"],
        json!(1)
    );

    // An earlier time, or the same one under a new key, moves nothing.
    for earlier in [newest - chrono::Duration::days(3), newest] {
        let again = mark_seen_as(
            reg,
            &world.owner.ctx,
            &format!("seen-{}", Uuid::new_v4()),
            earlier,
        )
        .await
        .expect("accepted and ignored");
        assert_eq!(again["advanced"], json!(false));
        assert_eq!(instant(&again["seen_through"]), newest);
    }
    assert_eq!(
        cursor_row(reg, world, Who::Owner).await.unwrap()["row_version"],
        json!(1),
        "a call that does not advance writes no new version"
    );

    // A time far in the future stops at the server's time, so an item that
    // arrives afterwards still reads as new.
    let far = chrono::Utc::now() + chrono::Duration::days(30);
    let clamped = mark_seen_as(
        reg,
        &world.owner.ctx,
        &format!("seen-{}", Uuid::new_v4()),
        far,
    )
    .await
    .expect("clamped");
    assert_eq!(clamped["advanced"], json!(true));
    let stored = instant(&clamped["seen_through"]);
    assert!(stored >= newest);
    assert!(
        stored <= chrono::Utc::now(),
        "the cursor never passes the server's time: {stored}"
    );
    assert_eq!(
        cursor_row(reg, world, Who::Owner).await.unwrap()["row_version"],
        json!(2)
    );
    let third = suggest(reg, world, 3).await;
    let later = inbox_state_read(reg, world, Who::Owner).await;
    assert_eq!(later["unseen_count"], json!(1));
    assert_eq!(later["count"], json!(waiting + 1));
    assert!(item_for(
        later["newest"].as_array().unwrap(),
        &format!("suggestion:{}", third.id)
    )
    .is_some());

    // A service principal is refused before anything is written (8.5).
    let receipts = count(
        reg,
        world,
        "command_receipts WHERE operation = 'workflow.inbox.mark_seen'",
    )
    .await;
    let cursors = count(reg, world, "notification_cursors").await;
    let refused = inbox::mark_seen(
        reg,
        worker(reg, world).await,
        &format!("seen-{}", Uuid::new_v4()),
        chrono::Utc::now(),
    )
    .await
    .expect_err("a service principal cannot mark anything seen");
    assert_eq!(refused.code(), "FORBIDDEN");
    assert_eq!(refused.reason(), "person_required");
    assert_eq!(
        count(
            reg,
            world,
            "command_receipts WHERE operation = 'workflow.inbox.mark_seen'"
        )
        .await,
        receipts
    );
    assert_eq!(count(reg, world, "notification_cursors").await, cursors);
}

/// Reading the inbox writes nothing.
pub async fn reading_the_inbox_writes_nothing(reg: &DbRegistry, world: &World) {
    let cursors = count(reg, world, "notification_cursors").await;
    let receipts = count(reg, world, "command_receipts").await;
    let approvals = count(reg, world, "approvals").await;
    for who in [Who::Owner, Who::Manager, Who::Clerk, Who::Blind] {
        let _ = inbox_state_read(reg, world, who).await;
    }
    assert_eq!(count(reg, world, "notification_cursors").await, cursors);
    assert_eq!(count(reg, world, "command_receipts").await, receipts);
    assert_eq!(count(reg, world, "approvals").await, approvals);
}

// ---------------------------------------------------------------------------
// Property 24: record context validation (slice 3i, requirements 7.4 to 7.6)
// ---------------------------------------------------------------------------

/// The registration of the seeded GST draft, and another valid one.
pub const GSTIN: &str = "06AAACM5586C1ZL";
pub const OTHER_GSTIN: &str = "27AAACM5586C1ZH";

/// The AI approvals a workspace holds for `ai_action` references: a journal the
/// policy let through, a tax write, a media write and a private note of each of
/// two people.
#[derive(Debug, Clone)]
pub struct AiActions {
    pub journal: Uuid,
    pub tax: Uuid,
    pub media: Uuid,
    pub note_owner: Uuid,
    pub note_manager: Uuid,
}

/// One workspace's records for every resolvable kind, with the unique words each
/// shows, and a text no rendering may ever carry.
#[derive(Debug, Clone)]
pub struct Records {
    pub invoice: Uuid,
    pub bill: Uuid,
    pub party: Uuid,
    pub item: Uuid,
    pub bank_line: Uuid,
    pub period: String,
    pub invoice_number: String,
    pub bill_number: String,
    pub party_name: String,
    pub item_name: String,
    pub bank_description: String,
    pub ai: AiActions,
    /// Held in a private note, a party's notes and a bank detail field: it must
    /// reach no model block.
    pub secret: String,
}

fn approval_of(f: &Fabricated) -> Uuid {
    f.key
        .strip_prefix("approval:")
        .and_then(|id| Uuid::parse_str(id).ok())
        .expect("an approval key")
}

/// Seed every resolvable kind in `world`. `period` is the GST draft's month; it
/// must differ between two workspaces so each month names one workspace's draft.
pub async fn seed_records(reg: &DbRegistry, world: &World, period: &str) -> Records {
    let marker = Uuid::new_v4().simple().to_string()[..10].to_uppercase();
    let secret = format!("SECRET-{}", Uuid::new_v4().simple());
    let entity = world.env.entity_id;
    let owner = world.owner.user;
    let command = Uuid::new_v4();
    let (party, invoice, invoice_line) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let (bill, bill_header, bill_line) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let (item, price, bank_line) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let invoice_number = format!("INV-{marker}");
    let bill_number = format!("VB-{marker}");
    let party_name = format!("Acme {marker} Traders");
    let item_name = format!("Widget {marker}");
    let bank_description = format!("NEFT credit {marker}");
    let statements = vec![
        format!(
            "INSERT INTO parties (party_id, entity_id, display_name, party_kind, notes, \
             credit_limit, default_currency, tax_treatment, created_command_id, \
             created_by_kind, created_by_id) \
             VALUES ('{party}', '{entity}', '{party_name}', 'ORGANIZATION', '{secret}', \
                     5000, 'USD', 'REGISTERED', '{command}', 'USER', '{owner}')"
        ),
        format!(
            "INSERT INTO party_roles (party_role_id, entity_id, party_id, role, opened_command_id) \
             VALUES ('{}', '{entity}', '{party}', 'CUSTOMER', '{command}')",
            Uuid::new_v4()
        ),
        format!(
            "INSERT INTO party_tax_identities (tax_identity_id, entity_id, party_id, \
             jurisdiction, identity_type, identity_value) \
             VALUES ('{}', '{entity}', '{party}', 'IN', 'GSTIN', '{GSTIN}')",
            Uuid::new_v4()
        ),
        format!(
            "INSERT INTO commercial_headers_v2 (header_id, entity_id, document_kind, status, \
             party_id, document_number, temporary_ref, issue_date, due_date, currency, \
             net_total, tax_total, gross_total, created_command_id, created_by_kind, created_by_id) \
             VALUES ('{invoice}', '{entity}', 'INVOICE', 'ISSUED', '{party}', '{invoice_number}', \
                     'T-{marker}', '2020-06-15', '2020-07-15', 'USD', 100, 18, 118, \
                     '{command}', 'USER', '{owner}')"
        ),
        format!(
            "INSERT INTO commercial_lines_v2 (line_id, header_id, entity_id, ordinal, description, \
             quantity, unit_price, net_amount, tax_amount, gross_amount, tax_code) \
             VALUES ('{invoice_line}', '{invoice}', '{entity}', 1, 'Consulting {marker}', 2, 50, \
                     100, 18, 118, 'GST18')"
        ),
        format!(
            "INSERT INTO commercial_headers_v2 (header_id, entity_id, document_kind, status, \
             party_id, temporary_ref, currency, created_command_id, created_by_kind, created_by_id) \
             VALUES ('{bill_header}', '{entity}', 'BILL', 'DRAFT', '{party}', 'B-{marker}', \
                     'USD', '{command}', 'USER', '{owner}')"
        ),
        format!(
            "INSERT INTO commercial_lines_v2 (line_id, header_id, entity_id, ordinal, description, \
             quantity, unit_price, net_amount, tax_amount, gross_amount) \
             VALUES ('{bill_line}', '{bill_header}', '{entity}', 1, 'Stationery {marker}', 1, \
                     200, 200, 0, 200)"
        ),
        format!(
            "INSERT INTO ap_bills (bill_id, entity_id, header_id, party_id, vendor_reference, \
             vendor_ref_norm, vendor_invoice_date, received_channel, currency, declared_total, \
             created_command_id) \
             VALUES ('{bill}', '{entity}', '{bill_header}', '{party}', '{bill_number}', \
                     '{bill_number}', '2020-06-16', 'API', 'USD', 200, '{command}')"
        ),
        format!(
            "INSERT INTO catalog_items (catalog_item_id, entity_id, sku, label, hsn_sac, tax_category) \
             VALUES ('{item}', '{entity}', 'SKU-{marker}', '{item_name}', '9983', 'standard')"
        ),
        format!(
            "INSERT INTO prices (price_id, entity_id, catalog_item_id, price_list, currency, \
             unit_price, valid_from) \
             VALUES ('{price}', '{entity}', '{item}', 'BASE', 'USD', 12.5, '2020-01-01')"
        ),
        format!(
            "INSERT INTO bank_statement_lines (bank_line_id, import_id, staged_row_id, entity_id, \
             bank_account_id, source_row_key, line_fingerprint, booking_date, amount, currency, \
             direction, description, reference, payee, raw, commit_command_id) \
             VALUES ('{bank_line}', '{}', '{}', '{entity}', '{}', '{:064x}', '{:064x}', \
                     '2020-06-18', 75.25, 'USD', 'CREDIT', '{bank_description}', '{secret}', \
                     '{secret}', '{{}}', '{command}')",
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4().as_u128(),
            Uuid::new_v4().as_u128()
        ),
    ];
    as_replica(reg, world, statements).await;

    let draft: core_lib::tax::gst::SaveDraft = serde_json::from_value(json!({
        "period": period,
        "expected_version": 0,
        "business_name": format!("Seeded Traders {marker}"),
        "gstin": GSTIN,
        "registration_confirmed": true,
        "sales_complete": true,
    }))
    .expect("a gst draft");
    core_lib::tax::gst::save(reg, &world.owner.ctx, &format!("p24-gst-{marker}"), draft)
        .await
        .expect("the gst draft saves");

    let journal = write(reg, world, 12_000, Channel::Rest, OPEN_A)
        .await
        .approval_id;
    let manager = world.manager.user;
    let ai = AiActions {
        journal,
        tax: approval_of(
            &fabricate_held(
                reg,
                world,
                "tax.registration.enable",
                owner,
                "Enable GST",
                true,
            )
            .await,
        ),
        media: approval_of(
            &fabricate_held(reg, world, "media.delete", owner, "Delete a file", true).await,
        ),
        note_owner: approval_of(
            &fabricate_held(reg, world, "agent.memory.record", owner, &secret, true).await,
        ),
        note_manager: approval_of(
            &fabricate_held(reg, world, "agent.memory.record", manager, &secret, true).await,
        ),
    };
    Records {
        invoice,
        bill,
        party,
        item,
        bank_line,
        period: period.to_string(),
        invoice_number,
        bill_number,
        party_name,
        item_name,
        bank_description,
        ai,
        secret,
    }
}

/// What a generated ref names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefState {
    /// A record of the caller's workspace.
    Real,
    /// An id that is not well formed for its kind.
    Malformed,
    /// A well formed id that names nothing.
    Unknown,
    /// A record of another workspace.
    Foreign,
}

/// One generated resolvable ref: a kind (0 to 6 in `record_context::Kind::ALL`
/// order), what it names, and for an `ai_action` which of the seeded actions.
#[derive(Debug, Clone, Copy)]
pub struct RefSpec {
    pub kind: usize,
    pub state: RefState,
    pub action: usize,
}

/// Who starts the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caller {
    /// The owner, holding every read scope.
    Owner,
    /// Another member who can read the ledger and media but not tax.
    Reader,
    /// A member whose token holds no read scope at all.
    Blind,
}

#[derive(Debug, Clone)]
pub struct ContextCase {
    pub caller: Caller,
    pub refs: Vec<RefSpec>,
    /// How many audit-only refs (kinds the server never resolves) ride along.
    pub others: usize,
}

const AUDIT_ONLY_KINDS: [&str; 4] = ["media", "journal_entry", "evidence_version", "account"];

fn ai_operation(records: &Records, action: usize, world: &World) -> (Uuid, &'static str, Uuid) {
    let ai = &records.ai;
    match action % 5 {
        0 => (ai.journal, "journal.post", world.owner.user),
        1 => (ai.tax, "tax.registration.enable", world.owner.user),
        2 => (ai.media, "media.delete", world.owner.user),
        3 => (ai.note_owner, "agent.memory.record", world.owner.user),
        _ => (ai.note_manager, "agent.memory.record", world.manager.user),
    }
}

fn ref_for(
    spec: &RefSpec,
    world: &World,
    here: &Records,
    there: &Records,
) -> (ContextRef, bool, String) {
    let kind = record_context::Kind::ALL[spec.kind % record_context::Kind::ALL.len()];
    let pick = |r: &Records| -> String {
        match kind {
            record_context::Kind::Invoice => r.invoice.to_string(),
            record_context::Kind::Bill => r.bill.to_string(),
            record_context::Kind::Party => r.party.to_string(),
            record_context::Kind::Item => r.item.to_string(),
            record_context::Kind::BankLine => r.bank_line.to_string(),
            record_context::Kind::GstReturn => r.period.clone(),
            record_context::Kind::AiAction => ai_operation(r, spec.action, world).0.to_string(),
        }
    };
    let id = match spec.state {
        RefState::Real => pick(here),
        RefState::Foreign => pick(there),
        RefState::Unknown => {
            if kind == record_context::Kind::GstReturn {
                "2019-01".to_string()
            } else {
                Uuid::new_v4().to_string()
            }
        }
        RefState::Malformed => {
            if kind == record_context::Kind::GstReturn {
                "2026-4".to_string()
            } else {
                "not-a-record".to_string()
            }
        }
    };
    (
        ContextRef {
            kind: kind.as_str().to_string(),
            id: id.clone(),
            label: Some("shown to people only".into()),
        },
        spec.state == RefState::Real,
        id,
    )
}

/// Property 24: record context validation. For generated refs (resolvable kinds
/// naming real, malformed, unknown and foreign records, every kind of AI action
/// including private notes of two people; refs of kinds the server never
/// resolves; counts around 3 and 32) and generated callers (full, without tax,
/// without any read scope), a run starts iff the count limits hold and every
/// resolvable ref names a record of this workspace the caller may read (an AI
/// action: one `activity::visible` admits), and a refused start leaves no run and
/// no message. A started run stores every ref verbatim; its record section names
/// only the resolvable records, shows their words and never the private note,
/// party notes or bank reference text; audit-only refs are never shown.
pub async fn p24_record_context(
    reg: &Arc<DbRegistry>,
    world: &World,
    here: &Records,
    there: &Records,
    case: &ContextCase,
) {
    let who = match case.caller {
        Caller::Owner => &world.owner,
        Caller::Reader => &world.manager,
        Caller::Blind => &world.blind,
    };
    let scopes: Vec<&str> = match case.caller {
        Caller::Owner => OWNER_SCOPES.to_vec(),
        Caller::Reader => vec!["copilot:write", "ledger:read", "media:read"],
        Caller::Blind => vec!["copilot:write"],
    };
    let_unused_claims_lapse(reg).await;
    let tctx = tctx_for(&world.env, who.user, &scopes);
    let ctx = resolve(reg, &world.env, &tctx).await;

    let mut refs: Vec<ContextRef> = Vec::new();
    let mut every_resolvable_passes = true;
    let mut resolvable = 0usize;
    let mut named: Vec<(record_context::Kind, String)> = Vec::new();
    for spec in &case.refs {
        let (reference, real, id) = ref_for(spec, world, here, there);
        let kind = record_context::Kind::parse(&reference.kind).unwrap();
        resolvable += 1;
        let passes = real
            && match kind {
                record_context::Kind::GstReturn => ctx.has_scope("tax:read"),
                record_context::Kind::AiAction => {
                    let (_, op, owner) = ai_operation(here, spec.action, world);
                    activity::visible(&ctx, op, &json!({"kind": "USER", "id": owner.to_string()}))
                }
                _ => ctx.has_scope("ledger:read"),
            };
        every_resolvable_passes &= passes;
        if passes {
            named.push((kind, id));
        }
        refs.push(reference);
    }
    for i in 0..case.others {
        refs.push(ContextRef {
            kind: AUDIT_ONLY_KINDS[i % AUDIT_ONLY_KINDS.len()].to_string(),
            id: format!("audit-only-{i}-{}", Uuid::new_v4().simple()),
            label: None,
        });
    }
    let expected_ok = resolvable <= record_context::MAX_RESOLVABLE_REFS
        && refs.len() <= 32
        && every_resolvable_passes;

    let engine = RunnerEngine::new(Arc::clone(reg), None, Fanout::default());
    let convo = conv_store::create_conversation(reg, &tctx, None)
        .await
        .expect("a conversation");
    let (runs, messages) = (
        count(reg, world, "ai_runs").await,
        count(reg, world, "ai_messages").await,
    );
    let outcome = engine
        .start_run(
            &tctx,
            convo.id,
            StartRunRequest {
                message: "what is this?".into(),
                mode: Some("ask".into()),
                model_id: None,
                context_refs: Some(refs.clone()),
                attachment_ids: None,
                idempotency_key: None,
                step_budget: None,
                tool_call_budget: None,
                token_budget: None,
                profile: None,
            },
        )
        .await;
    assert_eq!(
        outcome.is_ok(),
        expected_ok,
        "{case:?}: a run starts iff the limits hold and every resolvable ref passes: {outcome:?}"
    );
    if !expected_ok {
        assert_eq!(
            count(reg, world, "ai_runs").await,
            runs,
            "{case:?}: no run row"
        );
        assert_eq!(
            count(reg, world, "ai_messages").await,
            messages,
            "{case:?}: no message row"
        );
        if let Err(core_lib::copilot::conversations::runner::StartError::Invalid(why)) = &outcome {
            assert!(
                why == record_context::REFUSAL
                    || why.starts_with("context accepts at most")
                    || why.contains("exceeds"),
                "{case:?}: {why}"
            );
        }
        return;
    }
    let stored = conv_store::list_messages(reg, &tctx, convo.id, 10)
        .await
        .expect("messages");
    let user = stored
        .iter()
        .find(|m| m.role == "user")
        .expect("the message");
    assert_eq!(
        user.context_refs,
        serde_json::to_value(&refs).unwrap(),
        "{case:?}: every ref is stored as sent"
    );
    let section = record_context::render(reg, &tctx, &user.context_refs).await;
    if resolvable == 0 {
        assert!(
            section.is_none(),
            "{case:?}: audit-only refs are never shown"
        );
        return;
    }
    let section = section.unwrap_or_else(|| panic!("{case:?}: a section"));
    assert!(section.starts_with(record_context::PREAMBLE));
    assert!(section.len() <= record_context::PER_MESSAGE_BYTES);
    assert_eq!(
        section.matches("<record kind=").count(),
        named.len(),
        "{case:?}: one block per resolvable record: {section}"
    );
    for (kind, id) in &named {
        assert!(
            section.contains(&format!("<record kind=\"{}\" id=\"{id}\">", kind.as_str())),
            "{case:?}: {section}"
        );
    }
    for text in [&here.secret, &there.secret] {
        assert!(
            !section.contains(text.as_str()),
            "{case:?}: a secret reached the model"
        );
    }
    for r in &refs {
        if !record_context::is_resolvable(&r.kind) {
            assert!(
                !section.contains(&r.id),
                "{case:?}: an audit-only id was shown"
            );
        }
    }
    for (kind, words) in [
        (record_context::Kind::Invoice, &here.invoice_number),
        (record_context::Kind::Bill, &here.bill_number),
        (record_context::Kind::Party, &here.party_name),
        (record_context::Kind::Item, &here.item_name),
        (record_context::Kind::BankLine, &here.bank_description),
    ] {
        // A party's name is also the customer of a named invoice and the
        // supplier of a named bill.
        let wanted = named.iter().any(|(k, _)| {
            *k == kind
                || (kind == record_context::Kind::Party
                    && matches!(
                        k,
                        record_context::Kind::Invoice | record_context::Kind::Bill
                    ))
        });
        assert_eq!(
            section.contains(words.as_str()),
            wanted,
            "{case:?}: {kind:?} is shown iff it was named and readable"
        );
    }
    for foreign in [
        &there.invoice_number,
        &there.bill_number,
        &there.party_name,
        &there.item_name,
        &there.bank_description,
    ] {
        assert!(
            !section.contains(foreign.as_str()),
            "{case:?}: another workspace's record"
        );
    }
}

pub fn corpus_context() -> Vec<ContextCase> {
    let real = |kind: usize| RefSpec {
        kind,
        state: RefState::Real,
        action: 0,
    };
    let action = |action: usize, state: RefState| RefSpec {
        kind: 6,
        state,
        action,
    };
    vec![
        // Nothing resolvable: audit-only refs ride along, up to the item cap.
        ContextCase {
            caller: Caller::Owner,
            refs: vec![],
            others: 12,
        },
        // Every kind at once is one over the limit of three.
        ContextCase {
            caller: Caller::Owner,
            refs: (0..4).map(real).collect(),
            others: 0,
        },
        ContextCase {
            caller: Caller::Owner,
            refs: (0..3).map(real).collect(),
            others: 29,
        },
        ContextCase {
            caller: Caller::Owner,
            refs: (0..3).map(real).collect(),
            others: 30,
        },
        // Each kind alone, real.
        ContextCase {
            caller: Caller::Owner,
            refs: vec![real(0), real(1), real(2)],
            others: 1,
        },
        ContextCase {
            caller: Caller::Owner,
            refs: vec![real(3), real(4), real(5)],
            others: 0,
        },
        ContextCase {
            caller: Caller::Owner,
            refs: vec![
                action(0, RefState::Real),
                action(1, RefState::Real),
                action(2, RefState::Real),
            ],
            others: 2,
        },
        // A private note: its owner may start with it, another person may not.
        ContextCase {
            caller: Caller::Owner,
            refs: vec![action(3, RefState::Real), action(4, RefState::Real)],
            others: 0,
        },
        ContextCase {
            caller: Caller::Owner,
            refs: vec![action(3, RefState::Real)],
            others: 0,
        },
        ContextCase {
            caller: Caller::Reader,
            refs: vec![action(4, RefState::Real)],
            others: 0,
        },
        ContextCase {
            caller: Caller::Reader,
            refs: vec![action(3, RefState::Real)],
            others: 0,
        },
        // The reader has no tax:read: a GST return and a tax write are refused.
        ContextCase {
            caller: Caller::Reader,
            refs: vec![real(5)],
            others: 0,
        },
        ContextCase {
            caller: Caller::Reader,
            refs: vec![action(1, RefState::Real)],
            others: 0,
        },
        ContextCase {
            caller: Caller::Reader,
            refs: vec![real(0), real(2)],
            others: 3,
        },
        // No read scope at all: nothing resolvable passes, audit-only refs still do.
        ContextCase {
            caller: Caller::Blind,
            refs: vec![real(0)],
            others: 0,
        },
        ContextCase {
            caller: Caller::Blind,
            refs: vec![],
            others: 5,
        },
        // Malformed, unknown and foreign ids, one kind at a time.
        ContextCase {
            caller: Caller::Owner,
            refs: vec![RefSpec {
                kind: 0,
                state: RefState::Malformed,
                action: 0,
            }],
            others: 0,
        },
        ContextCase {
            caller: Caller::Owner,
            refs: vec![RefSpec {
                kind: 5,
                state: RefState::Malformed,
                action: 0,
            }],
            others: 0,
        },
        ContextCase {
            caller: Caller::Owner,
            refs: vec![RefSpec {
                kind: 3,
                state: RefState::Unknown,
                action: 0,
            }],
            others: 0,
        },
        ContextCase {
            caller: Caller::Owner,
            refs: vec![RefSpec {
                kind: 5,
                state: RefState::Unknown,
                action: 0,
            }],
            others: 0,
        },
        ContextCase {
            caller: Caller::Owner,
            refs: vec![RefSpec {
                kind: 1,
                state: RefState::Foreign,
                action: 0,
            }],
            others: 0,
        },
        ContextCase {
            caller: Caller::Owner,
            refs: vec![RefSpec {
                kind: 5,
                state: RefState::Foreign,
                action: 0,
            }],
            others: 0,
        },
        ContextCase {
            caller: Caller::Owner,
            refs: vec![RefSpec {
                kind: 6,
                state: RefState::Foreign,
                action: 0,
            }],
            others: 0,
        },
        ContextCase {
            caller: Caller::Owner,
            refs: vec![
                real(0),
                RefSpec {
                    kind: 4,
                    state: RefState::Unknown,
                    action: 0,
                },
            ],
            others: 0,
        },
    ]
}

/// Example: an AI action shows the model what it did and how it ended, and
/// never the rule that let it through (requirement 3.5 reaching 7.5). The same
/// entry carries the rule in words for people, so the withholding is the
/// context's, not the entry's.
pub async fn an_ai_action_renders_its_words_and_never_its_rule(
    reg: &Arc<DbRegistry>,
    world: &World,
) {
    let written = write(reg, world, 12_000, Channel::Rest, OPEN_A).await;
    let entries = log_all(
        reg,
        world,
        &world.owner.ctx,
        &Filter {
            approval: Some(written.approval_id),
            ..Filter::default()
        },
        10,
        wide(),
    )
    .await;
    assert_eq!(entries.len(), 1, "{entries:?}");
    let for_people = serde_json::to_string(&entries[0]["rule"]).unwrap();
    assert!(
        for_people.contains("Post journals up to 1000.0000 USD"),
        "the log tells a person the rule: {for_people}"
    );

    let refs = json!([{"kind": "ai_action", "id": written.approval_id.to_string()}]);
    let section = record_context::render(reg, &world.owner.tctx, &refs)
        .await
        .expect("a section");
    assert!(section.contains("<record kind=\"ai_action\""), "{section}");
    assert!(section.contains("What Copilot did:"), "{section}");
    assert!(section.contains("Result: Done on its own"), "{section}");
    assert!(section.contains("Ledger accounts:"), "{section}");
    assert!(
        !section.contains("1000.0000") && !section.contains("Post journals up to"),
        "the rule never reaches the model: {section}"
    );

    // A person who cannot read the ledger gets a status line, not the action.
    let blind = record_context::render(reg, &world.blind.tctx, &refs)
        .await
        .expect("a status line");
    assert!(blind.contains("could not be shown"), "{blind}");
    assert!(!blind.contains("What Copilot did"), "{blind}");
}
