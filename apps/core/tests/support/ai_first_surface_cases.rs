//! Shared proofs for Done for you, undo and "Looks right" (roadmap phase 3d,
//! requirements 1.1 to 1.8, `.kiro/specs/ai-first-surface/`). Included by BOTH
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
use std::sync::Mutex;

use core_lib::auth::TenantContext;
use core_lib::db::DbRegistry;
use core_lib::finance::authorization::{self, ResolvedExecutionContext};
use core_lib::finance::commands::error::CommandError;
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::copilot::act_gate::{self, ActVerdict, Origin};
use core_lib::finance::copilot::activity::{self, Cursor};
use core_lib::finance::copilot::presets;
use core_lib::finance::workflow::service as workflow_service;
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
