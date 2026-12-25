//! Database-backed proofs for Done for you, undo and "Looks right" (roadmap
//! phase 3d, requirements 1.1 to 1.8) and for Needs you, the held-approval guard
//! and the suggestion lifecycle (phase 3e, requirements 2.1 to 2.10), under
//! `.kiro/specs/ai-first-surface/`, and for the AI activity log (phase 3f,
//! requirements 6.1 to 6.6), and for Coming up and the autonomy settings (phase 3g,
//! requirements 4.1 to 4.5 and 5.1 to 5.6).
//!
//! Runs against ANY reachable Postgres, like `usable_core_db.rs`:
//!
//! ```text
//! LEDGERMIND_TEST_PG_HOST=localhost LEDGERMIND_TEST_PG_USER=postgres \
//! LEDGERMIND_TEST_PG_PASSWORD=postgres CARGO_INCREMENTAL=0 \
//! cargo test --test ai_first_surface_db
//! ```
//!
//! With the host unset every test prints a notice and passes. The assertions
//! live in `tests/support/ai_first_surface_cases.rs`, shared with the container
//! suite (`tests-container/tests/ai_first_surface.rs`). Properties 6, 9, 10, 11, 13,
//! 15, 17, 18, 19, 22, 23 and 24 are driven here by proptest over one shared database each.
//! Those that list everything a workspace holds (6, 11, 18 and 19) get a new workspace
//! every [`CASES_PER_WORLD`] cases; a long history is proved by `the_log_corpus_holds`.

#[path = "support/ai_first_surface_cases.rs"]
mod cases;

use cases::{
    AckCall, AckCase, Applier, Attempt, Call, Caller, Channel, ComingCase, ContextCase, Expected,
    FilterSpec, Held, HeldCase, IsolationCase, LogCase, MembershipCase, Outcome, PresetCase,
    PresetStep, Proposal, ProposalStep, ProspectiveCase, RefSpec, RefState, Rev, SuggestionCall,
    SuggestionCase, UndoCase, VisibilityCase, When, Who, World, CAP_UNITS,
};
use core_lib::config::{DbTarget, Settings};
use core_lib::db::{provision_startup_pool_tenant, DbRegistry};
use core_lib::finance::authorization;
use proptest::prelude::*;
use proptest::test_runner::{Config, TestRunner};
use sea_orm::{ConnectionTrait, Database, DatabaseConnection};
use sea_orm_migration::MigratorTrait;
use std::cell::{Cell, RefCell};
use std::sync::Arc;
use uuid::Uuid;

/// How many cases of a property that lists a whole workspace share one. Each
/// case lists all that the cases before it left, down to one item a page, so
/// with one workspace for all the time grows with the square of their number.
/// A new workspace takes about as long as one such case.
const CASES_PER_WORLD: u32 = 10;

struct TestDb {
    admin: DatabaseConnection,
    name: String,
    registry: Arc<DbRegistry>,
}

impl TestDb {
    async fn create() -> Option<TestDb> {
        let Ok(host) = std::env::var("LEDGERMIND_TEST_PG_HOST") else {
            eprintln!("ai_first_surface_db: LEDGERMIND_TEST_PG_HOST not set, skipping");
            return None;
        };
        let port: u16 = std::env::var("LEDGERMIND_TEST_PG_PORT")
            .ok()
            .and_then(|p| p.parse().ok())
            .unwrap_or(5432);
        let user = std::env::var("LEDGERMIND_TEST_PG_USER").unwrap_or_else(|_| "postgres".into());
        let password = std::env::var("LEDGERMIND_TEST_PG_PASSWORD").unwrap_or_default();
        let target = |db: &str| DbTarget::new(&host, port, db, &user, &password);
        let admin = Database::connect(target("postgres").url())
            .await
            .expect("connect to the admin database");
        let name = format!("lm_afs_{}", &Uuid::new_v4().simple().to_string()[..12]);
        admin
            .execute_unprepared(&format!("CREATE DATABASE \"{name}\""))
            .await
            .expect("create the scratch database");
        let settings = Settings {
            global_catalog: target(&name),
            tenant_pool: target(&name),
        };
        let registry = Arc::new(
            DbRegistry::from_settings(&settings)
                .await
                .expect("registry"),
        );
        registry
            .catalog
            .execute_unprepared(
                "CREATE EXTENSION IF NOT EXISTS \"uuid-ossp\" WITH SCHEMA public; \
                 CREATE SCHEMA IF NOT EXISTS global_catalog;",
            )
            .await
            .expect("extension and schema");
        global_catalog_migration::Migrator::up(&registry.catalog, None)
            .await
            .expect("global catalog migrates");
        registry
            .catalog
            .execute_unprepared(authorization::ddl::CATALOG_DDL)
            .await
            .expect("catalog authorization ddl");
        Some(TestDb {
            admin,
            name,
            registry,
        })
    }

    async fn finish(self) {
        let TestDb {
            admin,
            name,
            registry,
        } = self;
        drop(registry);
        let _ = admin
            .execute_unprepared(&format!("DROP DATABASE IF EXISTS \"{name}\" WITH (FORCE)"))
            .await;
    }
}

async fn setup_world(db: &TestDb) -> World {
    let reg = &db.registry;
    let tenant_id = Uuid::new_v4();
    let schema = format!("tenant_{}", &tenant_id.simple().to_string()[..10]);
    reg.catalog
        .execute_unprepared(&format!(
            "INSERT INTO global_catalog.tenants (id,name,tier,db_connection_string,target_schema_name) \
             VALUES ('{tenant_id}','Surface','STARTUP_POOL',NULL,'{schema}')"
        ))
        .await
        .unwrap();
    let provisioned = provision_startup_pool_tenant(reg, tenant_id, &schema)
        .await
        .expect("provision");
    assert!(provisioned.success, "{provisioned:?}");
    cases::provision(reg, tenant_id, &schema).await
}

/// The examples that are not properties, each on the one tenant.
#[tokio::test]
async fn the_examples_hold_against_real_postgres() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let world = setup_world(&db).await;
    let reg = &db.registry;
    cases::an_ai_action_renders_its_words_and_never_its_rule(reg, &world).await;
    cases::a_service_principal_cannot_undo_or_acknowledge(reg, &world).await;
    cases::a_borrowed_key_changes_nothing(reg, &world).await;
    cases::looks_right_needs_write_authority(reg, &world).await;
    cases::concurrent_undo_takes_effect_once(reg, &world).await;
    cases::what_is_not_done_for_you_is_not_found(reg, &world).await;
    cases::a_failure_between_the_compensator_and_the_follow_up_is_completed_by_a_retry(reg, &world)
        .await;
    cases::the_guard_leaves_ordinary_approvals_alone(reg, &world).await;
    cases::only_a_person_with_copilot_write_can_reject(reg, &world).await;
    cases::a_reject_replays_under_its_key(reg, &world).await;
    cases::racing_accepts_and_rejects_never_split(reg, &world).await;
    cases::a_refused_accept_leaves_the_suggestion_for_the_next_person_who_can(reg, &world).await;
    cases::an_accept_settles_the_suggestion_only_when_the_journal_posted(reg, &world).await;
    cases::reading_needs_you_writes_nothing(reg, &world).await;
    cases::the_autonomy_settings_read_writes_nothing(reg, &world).await;
    cases::the_routine_scenario_on_the_journal_path(reg, &world).await;
    cases::a_draft_activated_later_is_attributed_to_who_activated_it(reg, &world).await;
    cases::writers_of_the_default_set_serialise(reg, &world).await;
    cases::coming_up_dates_in_the_workspace_zone(reg, &world).await;
    cases::reading_the_inbox_writes_nothing(reg, &world).await;
    cases::the_seen_cursor_over_the_database(reg, &world).await;
    let fresh = setup_world(&db).await;
    cases::a_first_ai_write_and_a_first_preset_do_not_graft(reg, &fresh).await;
    db.finish().await;
}

/// The fixed corpus: the property cases the generators are built around, once.
#[tokio::test]
async fn the_corpus_holds() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let world = setup_world(&db).await;
    for case in cases::corpus_membership() {
        cases::p11_membership(&db.registry, &world, &case).await;
    }
    for case in cases::corpus_undo() {
        cases::p13_undo_once(&db.registry, &world, &case).await;
    }
    for case in cases::corpus_ack() {
        cases::p15_acknowledge_once(&db.registry, &world, &case).await;
    }
    for case in cases::corpus_held() {
        cases::p9_held_ai_approvals_are_not_approvable(&db.registry, &world, &case).await;
    }
    for case in cases::corpus_suggestions() {
        cases::p10_suggestion_lifecycle(&db.registry, &world, &case).await;
    }
    let other = setup_world(&db).await;
    let expected = Expected::default();
    for case in cases::corpus_isolation() {
        cases::p6_needs_you_isolation(&db.registry, [&world, &other], &expected, &case).await;
    }
    let (here, there) = (
        cases::seed_records(&db.registry, &world, "2026-04").await,
        cases::seed_records(&db.registry, &other, "2026-05").await,
    );
    for case in cases::corpus_context() {
        cases::p24_record_context(&db.registry, &world, &here, &there, &case).await;
    }
    for case in cases::corpus_presets() {
        cases::p22_preset_application(&db.registry, &world, &case).await;
    }
    for case in cases::corpus_prospective() {
        cases::p23_a_preset_change_is_prospective(&db.registry, &world, &case).await;
    }
    for case in cases::corpus_coming() {
        cases::p17_coming_up_over_the_database(&db.registry, &world, &case).await;
    }
    db.finish().await;
}

/// The fixed corpus of the activity log, on a workspace of its own. The last case
/// reads a history longer than one page and one chunk of the default scan hold.
#[tokio::test]
async fn the_log_corpus_holds() {
    let Some(db) = TestDb::create().await else {
        return;
    };
    let world = setup_world(&db).await;
    for case in cases::corpus_log() {
        cases::p18_activity_entries(&db.registry, &world, &case).await;
    }
    for case in cases::corpus_visibility() {
        cases::p19_visibility(&db.registry, &world, &case).await;
    }
    cases::lengthen_log(&db.registry, &world, 220).await;
    let case = cases::corpus_log()
        .into_iter()
        .find(|case| case.page == 5 && case.chunk == 4)
        .expect("a case with a middling page");
    cases::p18_activity_entries(&db.registry, &world, &case).await;
    db.finish().await;
}

fn who() -> impl Strategy<Value = Who> {
    prop_oneof![
        3 => Just(Who::Owner),
        2 => Just(Who::Manager),
        2 => Just(Who::Clerk),
        1 => Just(Who::Blind),
    ]
}

fn outcome() -> impl Strategy<Value = Outcome> {
    prop_oneof![
        3 => Just(Outcome::AllowedByPolicy(Channel::Rest)),
        3 => Just(Outcome::AllowedByPolicy(Channel::Mcp)),
        2 => Just(Outcome::ApprovedByPerson),
        2 => Just(Outcome::Held),
        1 => Just(Outcome::Refused),
        1 => Just(Outcome::Failed),
        1 => Just(Outcome::Forged),
    ]
}

/// Run `body` once per generated case on one shared database and world.
fn drive<T: std::fmt::Debug>(
    cases: u32,
    strategy: impl Strategy<Value = T>,
    body: impl Fn(&tokio::runtime::Runtime, &Arc<DbRegistry>, &World, T),
) {
    drive_renewing(cases, cases, strategy, body);
}

/// [`drive`] with a new world every `per_world` cases.
fn drive_renewing<T: std::fmt::Debug>(
    cases: u32,
    per_world: u32,
    strategy: impl Strategy<Value = T>,
    body: impl Fn(&tokio::runtime::Runtime, &Arc<DbRegistry>, &World, T),
) {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let Some(db) = runtime.block_on(TestDb::create()) else {
        return;
    };
    let world: RefCell<Option<World>> = RefCell::new(None);
    let ran = Cell::new(0_u32);
    let mut runner = TestRunner::new(Config {
        cases,
        max_shrink_iters: 8,
        failure_persistence: None,
        ..Config::default()
    });
    let outcome = runner.run(&strategy, |case| {
        if ran.replace(ran.get() + 1).is_multiple_of(per_world) {
            world.replace(Some(runtime.block_on(setup_world(&db))));
        }
        let world = world.borrow();
        let world = world.as_ref().expect("made before the first case");
        body(&runtime, &db.registry, world, case);
        Ok(())
    });
    runtime.block_on(db.finish());
    if let Err(failure) = outcome {
        panic!("{failure}");
    }
}

/// Property 11: done-for-you membership. For generated outcomes (allowed by
/// policy over REST and MCP, approved by a person, held, refused, failed, and a
/// forged request that borrows the markers), an approval is listed iff it is an
/// AI approval (`copilot:` reference on the copilot channel) decided by a POLICY
/// step and consumed by a SUCCEEDED receipt.
/// Validates: Requirements 1.2, 1.1.
#[test]
fn p11_done_for_you_membership() {
    drive_renewing(
        100,
        CASES_PER_WORLD,
        (
            prop::collection::vec((outcome(), 1u64..=25_000_000), 1..=4),
            1usize..=5,
        )
            .prop_map(|(steps, page)| MembershipCase { steps, page }),
        |rt, reg, world, case| rt.block_on(cases::p11_membership(reg, world, &case)),
    );
}

fn when() -> impl Strategy<Value = When> {
    prop_oneof![
        3 => Just(When::Default),
        3 => Just(When::OpenB),
        1 => Just(When::Closed),
        1 => Just(When::Uncovered),
    ]
}

/// Property 13: undo once, by state. For generated interleavings of
/// `agent.activity.undo` calls by generated members with generated keys and
/// dates (including refused dates followed by retries), there is at most one
/// compensating effect per approval; an UNDONE follow-up exists only if the
/// record is compensated; every call after compensation answers "already
/// undone"; a refused attempt writes nothing; a member without the
/// compensator's capability changes nothing.
/// Validates: Requirements 1.3, 1.5, 1.8.
#[test]
fn p13_undo_once_by_state() {
    drive(
        120,
        (
            1u64..=CAP_UNITS,
            prop::bool::weighted(0.15),
            prop::bool::weighted(0.2),
            prop::collection::vec(
                (who(), when(), 0usize..3).prop_map(|(who, when, slot)| Call { who, when, slot }),
                1..=5,
            ),
        )
            .prop_map(|(units, tax, separately, calls)| UndoCase {
                units,
                tax,
                separately,
                calls,
            }),
        |rt, reg, world, case| rt.block_on(cases::p13_undo_once(reg, world, &case)),
    );
}

/// Property 15: acknowledge is append-only and once. For generated sequences of
/// acknowledge calls by generated members with generated keys, exactly one
/// REVIEWED row exists per approval with the first caller as actor; later calls
/// change nothing and report the first; UPDATE and DELETE on
/// `ai_activity_followups` are refused by the trigger.
/// Validates: Requirements 1.7.
#[test]
fn p15_acknowledge_is_append_only_and_once() {
    drive(
        100,
        (
            1usize..=2,
            prop::collection::vec(
                (who(), 0usize..3, 0usize..2).prop_map(|(who, slot, target)| AckCall {
                    who,
                    slot,
                    target,
                }),
                1..=6,
            ),
        )
            .prop_map(|(writes, calls)| AckCase { writes, calls }),
        |rt, reg, world, case| rt.block_on(cases::p15_acknowledge_once(reg, world, &case)),
    );
}

fn held() -> impl Strategy<Value = Held> {
    prop_oneof![Just(Held::Rest), Just(Held::Mcp), Just(Held::ChatSod),]
}

/// Property 9: held AI approvals are not approvable. For generated held AI
/// approvals (REST, MCP, and a chat click held by separation of duties) and
/// generated deciders, `workflow.approval.decide` APPROVE is refused with
/// `ai_write_has_no_executor` and the approval, its steps and the receipts are
/// unchanged; REJECT succeeds; the Needs you item's `decide` is `reject_only`.
/// Validates: Requirements 2.9, 2.5.
#[test]
fn p9_held_ai_approvals_are_not_approvable() {
    drive(
        100,
        (
            prop::collection::vec((held(), 1u64..=20_000_000), 1..=2),
            prop::collection::vec(who(), 1..=3),
        )
            .prop_map(|(holds, deciders)| HeldCase { holds, deciders }),
        |rt, reg, world, case| {
            rt.block_on(cases::p9_held_ai_approvals_are_not_approvable(
                reg, world, &case,
            ))
        },
    );
}

fn proposal() -> impl Strategy<Value = Proposal> {
    prop_oneof![
        3 => Just(Proposal::ChatPending),
        1 => Just(Proposal::ChatResolved),
        2 => Just(Proposal::TriggerAwaiting),
        2 => Just(Proposal::TriggerFailed),
    ]
}

/// Property 6: Needs you isolation. For generated workspaces, members,
/// conversations and proposals, no chat or trigger proposal of user A appears
/// for user B, and nothing appears across workspaces.
/// Validates: Requirements 2.3.
#[test]
fn p6_needs_you_isolation() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let Some(db) = runtime.block_on(TestDb::create()) else {
        return;
    };
    // Two workspaces, and what each of their members must be shown.
    let worlds: RefCell<Option<([World; 2], Expected)>> = RefCell::new(None);
    let ran = Cell::new(0_u32);
    let step = (0usize..2, who(), proposal()).prop_map(|(workspace, owner, shape)| ProposalStep {
        workspace,
        owner,
        shape,
    });
    let mut runner = TestRunner::new(Config {
        cases: 100,
        max_shrink_iters: 8,
        failure_persistence: None,
        ..Config::default()
    });
    let outcome = runner.run(
        &prop::collection::vec(step, 1..=4).prop_map(|steps| IsolationCase { steps }),
        |case| {
            if ran.replace(ran.get() + 1).is_multiple_of(CASES_PER_WORLD) {
                let both = [
                    runtime.block_on(setup_world(&db)),
                    runtime.block_on(setup_world(&db)),
                ];
                worlds.replace(Some((both, Expected::default())));
            }
            let held = worlds.borrow();
            let (worlds, expected) = held.as_ref().expect("made before the first case");
            runtime.block_on(cases::p6_needs_you_isolation(
                &db.registry,
                [&worlds[0], &worlds[1]],
                expected,
                &case,
            ));
            Ok(())
        },
    );
    runtime.block_on(db.finish());
    if let Err(failure) = outcome {
        panic!("{failure}");
    }
}

/// Property 24: record context validation. For generated refs (resolvable kinds
/// naming real, malformed, unknown and foreign records, every kind of AI action;
/// kinds the server never resolves; counts around 3 and 32) and generated callers,
/// a run starts iff the limits hold and every resolvable ref names a record the
/// caller may read, and a refused start leaves no run and no message.
/// Validates: Requirements 7.4.
#[test]
fn p24_record_context_validation() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let Some(db) = runtime.block_on(TestDb::create()) else {
        return;
    };
    let world = runtime.block_on(setup_world(&db));
    let other = runtime.block_on(setup_world(&db));
    let here = runtime.block_on(cases::seed_records(&db.registry, &world, "2026-04"));
    let there = runtime.block_on(cases::seed_records(&db.registry, &other, "2026-05"));
    let reference = (
        0usize..7,
        prop_oneof![
            6 => Just(RefState::Real),
            1 => Just(RefState::Malformed),
            1 => Just(RefState::Unknown),
            1 => Just(RefState::Foreign),
        ],
        0usize..5,
    )
        .prop_map(|(kind, state, action)| RefSpec {
            kind,
            state,
            action,
        });
    let caller = prop_oneof![
        3 => Just(Caller::Owner),
        2 => Just(Caller::Reader),
        1 => Just(Caller::Blind),
    ];
    let mut runner = TestRunner::new(Config {
        cases: 100,
        max_shrink_iters: 8,
        failure_persistence: None,
        ..Config::default()
    });
    let outcome = runner.run(
        &(
            caller,
            prop::collection::vec(reference, 0..=5),
            prop_oneof![3 => 0usize..=6, 1 => 26usize..=36],
        )
            .prop_map(|(caller, refs, others)| ContextCase {
                caller,
                refs,
                others,
            }),
        |case| {
            runtime.block_on(cases::p24_record_context(
                &db.registry,
                &world,
                &here,
                &there,
                &case,
            ));
            Ok(())
        },
    );
    runtime.block_on(db.finish());
    if let Err(failure) = outcome {
        panic!("{failure}");
    }
}

/// Property 10: suggestion lifecycle. For generated sequences of accept and
/// reject calls by generated members with generated keys (including concurrent
/// pairs), a suggestion ends in exactly one of PENDING, ACCEPTED, REJECTED; at
/// most one journal is posted per suggestion; once it is not PENDING it never
/// changes again; an accept after a reject and a reject after an accept are
/// refused and change nothing.
/// Validates: Requirements 2.6.
#[test]
fn p10_suggestion_lifecycle() {
    let call = (who(), any::<bool>(), 0usize..3, 0usize..3, any::<bool>()).prop_map(
        |(who, accept, target, slot, with_next)| SuggestionCall {
            who,
            accept,
            target,
            slot,
            with_next,
        },
    );
    drive(
        100,
        (1usize..=3, prop::collection::vec(call, 1..=5))
            .prop_map(|(suggestions, calls)| SuggestionCase { suggestions, calls }),
        |rt, reg, world, case| rt.block_on(cases::p10_suggestion_lifecycle(reg, world, &case)),
    );
}

fn attempt() -> impl Strategy<Value = Attempt> {
    prop_oneof![
        3 => Just(Attempt::Allowed(Channel::Rest)),
        3 => Just(Attempt::Allowed(Channel::Mcp)),
        1 => Just(Attempt::Undone),
        1 => Just(Attempt::ReversedByHand),
        2 => Just(Attempt::ApprovedByPerson),
        2 => (0u8..2).prop_map(Attempt::Held),
        1 => Just(Attempt::Rejected),
        1 => Just(Attempt::Expired),
        1 => Just(Attempt::Withdrawn),
        1 => Just(Attempt::DidNotCommit),
        1 => Just(Attempt::ApprovedBeforeGuard),
        3 => (0u8..2).prop_map(Attempt::Refused),
        1 => Just(Attempt::Failed),
        2 => (0u8..4).prop_map(Attempt::Tool),
    ]
}

/// Property 18: activity entries. For generated attempt sequences (identical and
/// distinct payloads; held, allowed, denied, approved, rejected, expired,
/// withdrawn, failed, undone and approved before the guard), each approval
/// appears exactly once with the mapped outcome, each approval-less decision
/// exactly once flagged grouped, filters return exactly the matching subset, and
/// paging under any page size, chunk size and scan budget concatenates without
/// duplicate or gap.
/// Validates: Requirements 6.1, 6.2, 6.3.
#[test]
fn p18_activity_entries() {
    let spec = (
        prop::option::of(0usize..12),
        prop::option::of(0usize..4),
        prop::option::of(-1i64..=1),
        prop::option::of(-1i64..=1),
    )
        .prop_map(|(outcome, channel, from, to)| FilterSpec {
            outcome,
            channel,
            from,
            to,
        });
    drive_renewing(
        100,
        CASES_PER_WORLD,
        (
            prop::collection::vec(attempt(), 1..=5),
            1usize..=5,
            1usize..=4,
            1usize..=3,
            spec,
        )
            .prop_map(|(attempts, page, chunk, chunks, filter)| LogCase {
                attempts,
                page,
                chunk,
                chunks,
                filter,
            }),
        |rt, reg, world, case| rt.block_on(cases::p18_activity_entries(reg, world, &case)),
    );
}

/// Property 19: activity visibility. For generated members with generated scopes
/// and generated entries across domains and private notes, an entry is visible
/// iff `activity::visible` holds, a private note is visible only to its owner
/// and never carries its text, and an ungated tool call is listed only to a
/// member who holds the tool's read scope.
/// Validates: Requirements 6.4, 6.6.
#[test]
fn p19_activity_visibility() {
    drive_renewing(
        100,
        CASES_PER_WORLD,
        (
            prop_oneof![Just(Who::Owner), Just(Who::Manager)],
            any::<bool>(),
            any::<bool>(),
            any::<bool>(),
        )
            .prop_map(|(reader, ledger, tax, media)| VisibilityCase {
                reader,
                ledger,
                tax,
                media,
            }),
        |rt, reg, world, case| rt.block_on(cases::p19_visibility(reg, world, &case)),
    );
}

fn applier() -> impl Strategy<Value = Applier> {
    prop_oneof![
        5 => Just(Applier::Owner),
        1 => Just(Applier::Manager),
        1 => Just(Applier::Clerk),
        1 => Just(Applier::Worker),
    ]
}

fn preset_step() -> impl Strategy<Value = PresetStep> {
    (
        applier(),
        prop::sample::select(cases::PRESETS.to_vec()),
        prop::option::weighted(0.8, prop::sample::select(cases::CAPS.to_vec())),
        prop::option::weighted(0.8, prop::sample::select(cases::CURRENCIES.to_vec())),
        prop_oneof![
            6 => Just(Rev::Current),
            2 => Just(Rev::Stale),
            1 => Just(Rev::Missing),
        ],
    )
        .prop_map(|(who, preset, cap, currency, rev)| PresetStep {
            who,
            preset,
            cap,
            currency,
            rev,
        })
}

/// Property 22: preset application. For generated presets, caps (valid, zero,
/// negative, five decimals, not numbers), currencies (base and not), revisions
/// (current, stale, missing) and principals, `apply_preset` either activates
/// exactly the builder's set with the canonical cap, or changes nothing.
/// Validates: Requirements 5.2, 5.3, 5.4.
#[test]
fn p22_preset_application() {
    drive(
        120,
        prop::collection::vec(preset_step(), 1..=4).prop_map(|steps| PresetCase { steps }),
        |rt, reg, world, case| rt.block_on(cases::p22_preset_application(reg, world, &case)),
    );
}

/// Property 23: a preset change is prospective. For generated held approvals
/// and recorded decisions made before a generated preset change, their rows are
/// byte-identical after it, and evaluations after it cite the new revision.
/// Validates: Requirements 5.6.
#[test]
fn p23_a_preset_change_is_prospective() {
    drive(
        100,
        (
            prop::collection::vec((any::<bool>(), 1u64..=25_000_000), 0..=3),
            prop::collection::vec((any::<bool>(), 1u64..=50_000_000), 0..=3),
            1u64..=60_000_000,
        )
            .prop_map(|(before, changes, after_units)| ProspectiveCase {
                before,
                changes,
                after_units,
            }),
        |rt, reg, world, case| {
            rt.block_on(cases::p23_a_preset_change_is_prospective(reg, world, &case))
        },
    );
}

/// Property 17: Coming up over the database. For generated books and a fixed
/// date, `coming_up` returns the same list on repeated calls and equals the pure
/// source functions applied to the rows written.
/// Validates: Requirements 4.4.
#[test]
fn p17_coming_up_over_the_database() {
    let supplier_bill = (0usize..4, -110i64..20, 0usize..7);
    let account = (
        any::<bool>(),
        prop::collection::vec((0i64..70, 0usize..4), 0..=3),
    );
    drive(
        100,
        (
            (5u32..=7, 1u32..=28, 1i64..=60),
            prop::collection::vec((-60i64..80, 1u64..=2_000_000_000, any::<bool>()), 0..=5),
            prop::collection::vec(
                (
                    -60i64..80,
                    1u64..=2_000_000_000,
                    any::<bool>(),
                    any::<bool>(),
                ),
                0..=5,
            ),
            prop::collection::vec(supplier_bill, 0..=12),
            prop::collection::vec(account, 0..=3),
        )
            .prop_map(
                |((month, day, days), receivables, payables, bills, accounts)| ComingCase {
                    month,
                    day,
                    days,
                    receivables,
                    payables,
                    bills,
                    accounts,
                },
            ),
        |rt, reg, world, case| {
            rt.block_on(cases::p17_coming_up_over_the_database(reg, world, &case))
        },
    );
}
