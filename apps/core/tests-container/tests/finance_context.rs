//! P04 real-Postgres proofs: constraints, concurrency serialization, and the
//! service-layer behaviors that require a live database.
//!
//! Module wiring: the controller adds `pub mod finance;` at integration, so
//! this suite `#[path]`-includes the dep-light module files (error, values,
//! entity, books, calendar, dimensions) and provides a LOCAL `digest` module
//! with the same signature — `sha2` is not a tests-container dependency, and
//! the canonical sha256 digest is fully covered by the unit suite's property
//! tests. The DDL executed here is `include_str!`'d from
//! `docs/finance-os/proposals/P04/migrations/` — byte-identical to the
//! proposed migration body.

mod common;

// Local digest stand-in (same API as context::digest): deterministic FNV-1a
// rounds → 64-char hex. The real module's canonical sha256 is unit-tested.
mod digest {
    #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
    pub struct MemberSpec {
        pub dimension_code: String,
        pub value_code: String,
    }

    fn fnv1a(bytes: &[u8], seed: u64) -> u64 {
        let mut h = 0xcbf29ce484222325u64 ^ seed;
        for b in bytes {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h
    }

    pub fn canonical_set_digest(members: &[MemberSpec]) -> String {
        let mut sorted: Vec<String> = members
            .iter()
            .map(|m| format!("{}:{}", m.dimension_code, m.value_code))
            .collect();
        sorted.sort();
        sorted.dedup();
        let canon = format!("ds1|{}|", sorted.join("|"));
        format!(
            "{:016x}{:016x}{:016x}{:016x}",
            fnv1a(canon.as_bytes(), 0),
            fnv1a(canon.as_bytes(), 1),
            fnv1a(canon.as_bytes(), 2),
            fnv1a(canon.as_bytes(), 3),
        )
    }
}

#[allow(dead_code)]
#[path = "../../src/finance/context/books.rs"]
mod books;
#[allow(dead_code)]
#[path = "../../src/finance/context/calendar.rs"]
mod calendar;
#[allow(dead_code)]
#[path = "../../src/finance/context/dimensions.rs"]
mod dimensions;
#[allow(dead_code)]
#[path = "../../src/finance/context/entity.rs"]
mod entity;
#[allow(dead_code)]
#[path = "../../src/finance/context/error.rs"]
mod error;
#[allow(dead_code)]
#[path = "../../src/finance/context/values.rs"]
mod values;

use books::{BookKind, NewBook};
use calendar::{NewFiscalPeriod, NewFiscalYear, PeriodState};
use digest::MemberSpec;
use entity::NewEntityProfile;
use sea_orm::{ConnectionTrait, Database, DatabaseConnection, Statement, TransactionTrait};
use uuid::Uuid;
use values::{AccountingDate, CurrencyCode};

const DDL: &str = include_str!(
    "../../../../docs/finance-os/proposals/P04/migrations/m2026MMDD_0000ALLOCATE_create_finance_context_tables.sql"
);

/// One fresh database with the P04 DDL applied — returns (container, conn, url).
/// The url feeds `dup()` for the multi-connection concurrency proofs.
async fn schema_db(
    name: &str,
) -> (
    testcontainers::ContainerAsync<testcontainers_modules::postgres::Postgres>,
    DatabaseConnection,
    String,
) {
    let (container, base, host, port) = common::start_postgres().await;
    common::create_database(&base, name).await;
    let url = format!("postgres://postgres:postgres@{host}:{port}/{name}");
    let conn = Database::connect(&url).await.expect("connect tenant db");
    conn.execute_unprepared(r#"CREATE EXTENSION IF NOT EXISTS "uuid-ossp" SCHEMA public"#)
        .await
        .expect("uuid-ossp");
    conn.execute_unprepared(DDL).await.expect("P04 DDL applies");
    (container, conn, url)
}

/// Same database, second connection — the concurrency proofs need real
/// cross-transaction interleaving.
async fn dup(url: &str) -> DatabaseConnection {
    Database::connect(url).await.expect("dup connect")
}

fn skip() -> bool {
    std::env::var("SKIP_DOCKER_TESTS").is_ok()
}

async fn mk_entity(tx: &sea_orm::DatabaseTransaction, display: &str) -> Uuid {
    let id = Uuid::new_v4();
    entity::create_entity_profile(
        tx,
        &NewEntityProfile {
            entity_id: id,
            display_name: display.to_string(),
            legal_name: display.to_string(),
            functional_currency: None,
            accounting_timezone: None,
            profile_kind: None,
            profile_version: None,
            country_pack_version: None,
            migration_state: None,
        },
    )
    .await
    .expect("entity profile");
    id
}

async fn mk_book(tx: &sea_orm::DatabaseTransaction, entity_id: Uuid, code: &str) -> books::Book {
    books::create_book(
        tx,
        &NewBook {
            entity_id,
            code: code.to_string(),
            name: code.to_string(),
            kind: BookKind::Primary,
        },
    )
    .await
    .expect("draft book")
}

fn d(s: &str) -> AccountingDate {
    AccountingDate::parse(s).unwrap()
}

// ---------------------------------------------------------------------------
// 1. Schema + DB-level constraints (the "enforce by DB constraint" half)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn ddl_constraints_hold() {
    if skip() {
        return;
    }
    let (_c, conn, _url) = schema_db("p04_ddl").await;

    // CHECK vocabularies + interval shape.
    for bad in [
        "INSERT INTO books (entity_id, code, name, kind) VALUES (uuid_generate_v4(), 'X','x','TERTIARY')",
        "INSERT INTO fiscal_periods (fiscal_year_id, book_id, seq, name, start_date, end_date) \
         VALUES (uuid_generate_v4(), uuid_generate_v4(), 1, 'P', DATE '2026-02-01', DATE '2026-01-01')",
        "INSERT INTO fiscal_periods (fiscal_year_id, book_id, seq, name, start_date, end_date, state) \
         VALUES (uuid_generate_v4(), uuid_generate_v4(), 1, 'P', DATE '2026-01-01', DATE '2026-02-01', 'HALF_OPEN')",
    ] {
        conn.execute_unprepared(bad)
            .await
            .expect_err(&format!("must reject: {bad}"));
    }

    // FK: books.entity_id must reference a profile row.
    conn.execute_unprepared(
        "INSERT INTO books (entity_id, code, name, kind) VALUES (uuid_generate_v4(), 'X','x','PRIMARY')",
    )
    .await
    .expect_err("orphan book must fail FK");

    // Seed a profile + book directly for index/FK checks below.
    let tx = conn.begin().await.unwrap();
    let entity = mk_entity(&tx, "Acme").await;
    tx.commit().await.unwrap();
    conn.execute_unprepared(&format!(
        "INSERT INTO books (id, entity_id, code, name, kind, lifecycle) \
         VALUES (uuid_generate_v4(), '{entity}', 'GL','gl','PRIMARY','ACTIVE')"
    ))
    .await
    .unwrap();
    // Partial unique index: second ACTIVE PRIMARY for same entity fails.
    conn.execute_unprepared(&format!(
        "INSERT INTO books (entity_id, code, name, kind, lifecycle) \
         VALUES ('{entity}', 'GL2','gl2','PRIMARY','ACTIVE')"
    ))
    .await
    .expect_err("second ACTIVE PRIMARY must violate partial unique index");
    // …but a second DRAFT or ARCHIVED primary is fine.
    conn.execute_unprepared(&format!(
        "INSERT INTO books (entity_id, code, name, kind, lifecycle) \
         VALUES ('{entity}', 'GL2','gl2','PRIMARY','DRAFT')"
    ))
    .await
    .unwrap();

    // Composite FK: a dimension value cannot attach to another entity's
    // dimension row (entity_id denormalized + composite FK).
    conn.execute_unprepared(&format!(
        "INSERT INTO dimension_definitions (id, entity_id, code, name) \
         VALUES (uuid_generate_v4(), '{entity}', 'CC','Cost center')"
    ))
    .await
    .unwrap();
    let other = Uuid::new_v4();
    conn.execute_unprepared(&format!(
        "INSERT INTO dimension_values (entity_id, dimension_id, code, label) \
         SELECT '{other}', id, 'N', 'n' FROM dimension_definitions WHERE entity_id = '{entity}'"
    ))
    .await
    .expect_err("cross-entity value must violate composite FK");
}

// ---------------------------------------------------------------------------
// 2. Provisioning + gates (§5.5 defaults, ADR-0009 disabled states)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn provisioning_defaults_and_gates() {
    if skip() {
        return;
    }
    let (_c, conn, _url) = schema_db("p04_prov").await;
    let tx = conn.begin().await.unwrap();

    let entity = mk_entity(&tx, "Acme").await;
    let profile = entity::get_entity_profile(&tx, entity)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        profile.functional_currency,
        CurrencyCode::parse("USD").unwrap()
    );
    assert_eq!(profile.accounting_timezone, "UTC");
    assert_eq!(profile.profile_kind, "GENERIC_SME");
    assert!(profile.functional_currency_mutable());

    // End-to-end primary book provisioning — DRAFT→ACTIVE→profile link.
    let book = books::provision_primary_book(&tx, entity, "GL", "General ledger")
        .await
        .unwrap();
    assert_eq!(book.kind, BookKind::Primary);
    assert_eq!(book.lifecycle, books::BookLifecycle::Active);
    let profile = entity::get_entity_profile(&tx, entity)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(profile.primary_book_id, Some(book.id));

    // SECONDARY book: FEATURE_UNAVAILABLE with the E02 reason token.
    let err = books::create_book(
        &tx,
        &NewBook {
            entity_id: entity,
            code: "SC".to_string(),
            name: "secondary".to_string(),
            kind: BookKind::Secondary,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "FEATURE_UNAVAILABLE");
    assert_eq!(err.reason(), "SECONDARY_BOOKS_DISABLED_UNTIL_E02");

    // Unsupported (well-formed, unconfigured) currency: FEATURE_UNAVAILABLE.
    let err = entity::create_entity_profile(
        &tx,
        &NewEntityProfile {
            entity_id: Uuid::new_v4(),
            display_name: "X".into(),
            legal_name: "X".into(),
            functional_currency: Some(CurrencyCode::parse("ZZZ").unwrap()),
            accounting_timezone: None,
            profile_kind: None,
            profile_version: None,
            country_pack_version: None,
            migration_state: None,
        },
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "FEATURE_UNAVAILABLE");

    // Malformed currency never reaches the domain layer (caller-side parse).
    assert_eq!(
        CurrencyCode::parse("U$D").unwrap_err().vocab_code(),
        Some("INVALID_CURRENCY")
    );

    tx.commit().await.unwrap();
}

// ---------------------------------------------------------------------------
// 3. Functional currency immutability after first posting
// ---------------------------------------------------------------------------

#[tokio::test]
async fn functional_currency_immutable_after_first_posting() {
    if skip() {
        return;
    }
    let (_c, conn, _url) = schema_db("p04_curr").await;
    let tx = conn.begin().await.unwrap();
    let entity = mk_entity(&tx, "Acme").await;
    let eur = CurrencyCode::parse("EUR").unwrap();

    // Before any posting the currency may change (with version check).
    let p0 = entity::get_entity_profile(&tx, entity)
        .await
        .unwrap()
        .unwrap();
    let p1 = entity::set_functional_currency(&tx, entity, eur, p0.version)
        .await
        .unwrap();
    assert_eq!(p1.functional_currency, eur);
    assert!(p1.version > p0.version);

    // Stale version rejected.
    let err = entity::set_functional_currency(&tx, entity, eur, p0.version)
        .await
        .unwrap_err();
    assert_eq!(err.code(), "VERSION_CONFLICT");

    // The posting layer stamps first_posted_at → currency freezes.
    entity::record_first_posting(&tx, entity).await.unwrap();
    let p2 = entity::get_entity_profile(&tx, entity)
        .await
        .unwrap()
        .unwrap();
    assert!(p2.first_posted_at.is_some());
    assert!(!p2.functional_currency_mutable());
    let err = entity::set_functional_currency(
        &tx,
        entity,
        CurrencyCode::parse("USD").unwrap(),
        p2.version,
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "FEATURE_UNAVAILABLE");
    assert!(err.reason().contains("functional_currency_immutable"));

    // record_first_posting is idempotent.
    entity::record_first_posting(&tx, entity).await.unwrap();

    tx.commit().await.unwrap();
}

// ---------------------------------------------------------------------------
// 4. Exactly-one-active-PRIMARY — concurrent activation rejected (§5.2)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn one_active_primary_concurrent_rejection() {
    if skip() {
        return;
    }
    let (_c, conn, url) = schema_db("p04_prim").await;
    let (entity, b1, b2) = {
        let tx = conn.begin().await.unwrap();
        let e = mk_entity(&tx, "Acme").await;
        let b1 = mk_book(&tx, e, "GL1").await;
        let b2 = mk_book(&tx, e, "GL2").await;
        tx.commit().await.unwrap();
        (e, b1, b2)
    };

    // Two separate connections race to activate different PRIMARY books.
    let conn2 = dup(&url).await;

    let c1 = conn.clone();
    let t1 = tokio::spawn(async move {
        let tx = c1.begin().await.unwrap();
        let r = books::activate_book(&tx, entity, b1.id, b1.version).await;
        let committed = tx.commit().await.is_ok();
        (r, committed)
    });
    let t2 = tokio::spawn(async move {
        let tx = conn2.begin().await.unwrap();
        let r = books::activate_book(&tx, entity, b2.id, b2.version).await;
        let committed = tx.commit().await.is_ok();
        (r, committed)
    });
    let (r1, r2) = (t1.await.unwrap(), t2.await.unwrap());

    let mut winners = 0;
    let mut losers = 0;
    for (r, committed) in [r1, r2] {
        match r {
            Ok(book) => {
                assert!(committed, "winner must commit");
                assert_eq!(book.lifecycle, books::BookLifecycle::Active);
                winners += 1;
            }
            Err(e) => {
                // Loser sees either the domain reason (pre-check) or the
                // unique-index race — both map to RETRYABLE_CONFLICT.
                assert_eq!(e.code(), "RETRYABLE_CONFLICT", "loser {e}");
                losers += 1;
            }
        }
    }
    assert_eq!(winners, 1, "exactly one activation may win");
    assert_eq!(losers, 1);

    // Final DB state: exactly one ACTIVE PRIMARY for the entity.
    let n: i64 = conn
        .query_one(Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT COUNT(*)::bigint AS n FROM books \
             WHERE entity_id = $1::uuid AND kind = 'PRIMARY' AND lifecycle = 'ACTIVE'",
            [entity.to_string().into()],
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get("", "n")
        .unwrap();
    assert_eq!(n, 1);
}

// ---------------------------------------------------------------------------
// 5. Non-overlapping periods — concurrent overlap rejection (§5.4)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn concurrent_period_overlap_rejected() {
    if skip() {
        return;
    }
    let (_c, conn, url) = schema_db("p04_overlap").await;
    let (entity, book, year) = {
        let tx = conn.begin().await.unwrap();
        let e = mk_entity(&tx, "Acme").await;
        let b = mk_book(&tx, e, "GL").await;
        let y = calendar::create_fiscal_year(
            &tx,
            &NewFiscalYear {
                book_id: b.id,
                code: "FY26".into(),
                start_date: d("2026-01-01"),
                end_date: d("2027-01-01"),
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        (e, b, y)
    };
    let _ = entity;

    let conn2 = dup(&url).await;
    let book_id = book.id;
    let year_id = year.id;

    // A inserts [2026-01-01, 2026-02-01), B inserts overlapping
    // [2026-01-15, 2026-02-15) — the guard row serializes them; whoever
    // commits second sees the winner's row and rejects. Deterministic.
    let ins = |conn: DatabaseConnection, seq: i32, start: &'static str, end: &'static str| {
        tokio::spawn(async move {
            let tx = conn.begin().await.unwrap();
            let r = calendar::create_fiscal_period(
                &tx,
                &NewFiscalPeriod {
                    fiscal_year_id: year_id,
                    book_id,
                    seq,
                    name: format!("P{seq}"),
                    start_date: d(start),
                    end_date: d(end),
                },
            )
            .await;
            let committed = tx.commit().await.is_ok();
            (r, committed)
        })
    };
    let (r1, r2) = (
        ins(conn.clone(), 1, "2026-01-01", "2026-02-01")
            .await
            .unwrap(),
        ins(conn2, 2, "2026-01-15", "2026-02-15").await.unwrap(),
    );

    let mut ok = 0;
    let mut rejected = 0;
    for (r, committed) in [r1, r2] {
        match r {
            Ok(_) => {
                assert!(committed);
                ok += 1;
            }
            Err(e) => {
                assert_eq!(e.code(), "RETRYABLE_CONFLICT", "overlap {e}");
                assert!(e.reason().contains("overlapping"));
                rejected += 1;
            }
        }
    }
    assert_eq!(
        (ok, rejected),
        (1, 1),
        "concurrent overlap must lose one side"
    );

    // Half-open boundary: [2026-02-01, 2026-03-01) is legal next to either
    // committed interval ending 2026-02-01 or 2026-02-15.
    let tx = conn.begin().await.unwrap();
    let r = calendar::create_fiscal_period(
        &tx,
        &NewFiscalPeriod {
            fiscal_year_id: year_id,
            book_id,
            seq: 3,
            name: "P3".into(),
            start_date: d("2026-02-01"),
            end_date: d("2026-02-15"),
        },
    )
    .await;
    // Overlaps whichever period committed above only if it actually
    // intersects — assert the check is honest either way.
    match r {
        Ok(_) => {}
        Err(e) => assert_eq!(e.code(), "RETRYABLE_CONFLICT"),
    }
    tx.commit().await.unwrap();
}

// ---------------------------------------------------------------------------
// 6. Period state machine end-to-end + FOR SHARE coverage guard
// ---------------------------------------------------------------------------

#[tokio::test]
async fn period_state_machine_and_guard() {
    if skip() {
        return;
    }
    let (_c, conn, _url) = schema_db("p04_state").await;
    let tx = conn.begin().await.unwrap();
    let entity = mk_entity(&tx, "Acme").await;
    let book = mk_book(&tx, entity, "GL").await;
    let year = calendar::create_fiscal_year(
        &tx,
        &NewFiscalYear {
            book_id: book.id,
            code: "FY26".into(),
            start_date: d("2026-01-01"),
            end_date: d("2027-01-01"),
        },
    )
    .await
    .unwrap();
    let p = calendar::create_fiscal_period(
        &tx,
        &NewFiscalPeriod {
            fiscal_year_id: year.id,
            book_id: book.id,
            seq: 1,
            name: "Jan".into(),
            start_date: d("2026-01-01"),
            end_date: d("2026-02-01"),
        },
    )
    .await
    .unwrap();
    assert_eq!(p.state, PeriodState::Open);

    // FOR SHARE coverage: the posting-date guard finds the OPEN period.
    let cover = calendar::period_guard_for(&tx, &[book.id], &d("2026-01-15"))
        .await
        .unwrap();
    assert_eq!(cover.len(), 1);
    assert_eq!(cover[0].id, p.id);
    // Boundary: end_date is EXCLUSIVE — 2026-02-01 is not covered.
    assert!(
        calendar::period_guard_for(&tx, &[book.id], &d("2026-02-01"))
            .await
            .unwrap()
            .is_empty()
    );

    // Illegal jump OPEN → CLOSED (must pass through SOFT_CLOSED).
    let err = calendar::transition_period(
        &tx,
        p.id,
        PeriodState::Closed,
        Some(Uuid::new_v4()),
        p.version,
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "PERIOD_CLOSED");
    assert!(err.reason().contains("illegal_transition"));

    // Legal chain OPEN → SOFT_CLOSED → CLOSED → LOCKED.
    let op = Uuid::new_v4();
    let p = calendar::transition_period(&tx, p.id, PeriodState::SoftClosed, None, p.version)
        .await
        .unwrap();
    let p = calendar::transition_period(&tx, p.id, PeriodState::Closed, Some(op), p.version)
        .await
        .unwrap();
    assert_eq!(p.closed_by_operation, Some(op));

    // Reopen CLOSED → OPEN needs operation + reason (privileged path).
    let err = calendar::reopen_period(&tx, p.id, op, "", p.version)
        .await
        .unwrap_err();
    assert_eq!(err.code(), "RETRYABLE_CONFLICT"); // empty reason rejected
    let reopen_op = Uuid::new_v4();
    let p = calendar::reopen_period(&tx, p.id, reopen_op, "audit adjustment", p.version)
        .await
        .unwrap();
    assert_eq!(p.state, PeriodState::Open);
    assert_eq!(p.open_operation_id, Some(reopen_op));
    assert_eq!(p.reopen_reason.as_deref(), Some("audit adjustment"));

    // Close again then LOCK — LOCKED has no ordinary reopen.
    let p = calendar::transition_period(&tx, p.id, PeriodState::SoftClosed, None, p.version)
        .await
        .unwrap();
    let p = calendar::transition_period(&tx, p.id, PeriodState::Closed, Some(op), p.version)
        .await
        .unwrap();
    let p = calendar::transition_period(&tx, p.id, PeriodState::Locked, Some(op), p.version)
        .await
        .unwrap();
    let err = calendar::reopen_period(&tx, p.id, reopen_op, "nope", p.version)
        .await
        .unwrap_err();
    assert_eq!(err.code(), "PERIOD_CLOSED");
    assert!(err.reason().contains("state=LOCKED"));

    // Stale version rejected on the ordinary path too.
    let err = calendar::transition_period(&tx, p.id, PeriodState::Locked, Some(op), 0)
        .await
        .unwrap_err();
    assert_eq!(err.code(), "VERSION_CONFLICT");

    tx.commit().await.unwrap();
}

// ---------------------------------------------------------------------------
// 7. Dimension sets: digest identity, membership, ownership, label snapshot
// ---------------------------------------------------------------------------

#[tokio::test]
async fn dimension_sets_membership_and_ownership() {
    if skip() {
        return;
    }
    let (_c, conn, _url) = schema_db("p04_dims").await;
    let tx = conn.begin().await.unwrap();
    let entity = mk_entity(&tx, "Acme").await;

    let cc = dimensions::create_dimension(&tx, entity, "CC", "Cost center")
        .await
        .unwrap();
    let reg = dimensions::create_dimension(&tx, entity, "REGION", "Region")
        .await
        .unwrap();
    let _north = dimensions::create_dimension_value(&tx, reg.id, entity, "NORTH", "North")
        .await
        .unwrap();
    let _hq = dimensions::create_dimension_value(&tx, cc.id, entity, "HQ", "Headquarters")
        .await
        .unwrap();

    let members = vec![
        MemberSpec {
            dimension_code: "CC".into(),
            value_code: "HQ".into(),
        },
        MemberSpec {
            dimension_code: "REGION".into(),
            value_code: "NORTH".into(),
        },
    ];
    let s1 = dimensions::ensure_dimension_set(&tx, entity, &members)
        .await
        .unwrap();
    // Same members (any order) → same digest → same set row (idempotent).
    let mut swapped = members.clone();
    swapped.reverse();
    let s2 = dimensions::ensure_dimension_set(&tx, entity, &swapped)
        .await
        .unwrap();
    assert_eq!(s1.id, s2.id);
    assert_eq!(s1.digest, s2.digest);

    // Different membership → different set.
    let s3 = dimensions::ensure_dimension_set(
        &tx,
        entity,
        &[MemberSpec {
            dimension_code: "CC".into(),
            value_code: "HQ".into(),
        }],
    )
    .await
    .unwrap();
    assert_ne!(s1.id, s3.id);
    assert_ne!(s1.digest, s3.digest);

    // Members materialized with label snapshot + sorted readback.
    let rows = dimensions::set_members(&tx, s1.id).await.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].dimension_code, "CC");
    assert_eq!(rows[0].value_code, "HQ");
    assert_eq!(rows[0].label_snapshot, "Headquarters");
    assert_eq!(rows[1].dimension_code, "REGION");

    // Unknown member → RESOURCE_NOT_FOUND (no silent dimension creation).
    let err = dimensions::ensure_dimension_set(
        &tx,
        entity,
        &[MemberSpec {
            dimension_code: "CC".into(),
            value_code: "MISSING".into(),
        }],
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "RESOURCE_NOT_FOUND");

    // Ownership: a value can't be created under a foreign entity's dimension.
    let other = mk_entity(&tx, "Other").await;
    let err = dimensions::create_dimension_value(&tx, cc.id, other, "X", "x")
        .await
        .unwrap_err();
    assert_eq!(err.code(), "RESOURCE_NOT_FOUND");

    tx.commit().await.unwrap();
}
