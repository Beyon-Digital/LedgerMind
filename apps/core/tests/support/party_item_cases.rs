//! Shared proofs for party and item data (roadmap Phase 4,
//! `.kiro/specs/party-item-data/`). Included by BOTH
//! `tests/party_item_data_db.rs` (any Postgres, no Docker) and
//! `tests-container/tests/party_item_data.rs` (Docker suite). Each case takes
//! the registry plus one freshly provisioned owner tenant and asserts through
//! the public `core_lib` API and the v2 read queries only.

#![allow(dead_code)]

use core_lib::auth::TenantContext;
use core_lib::db::DbRegistry;
use core_lib::finance::authorization::ResolvedExecutionContext;
use core_lib::finance::commands::uow::Execution;
use core_lib::finance::commercial::master_data::service as md;
use core_lib::finance::commercial::master_data::types::{
    AddressInput, AddressKind, ChannelInput, ChannelKind, PartyCreateSpec, PartyKind,
    PartyRoleKind, PartyUpdateSpec, TaxIdentityInput, TermsSpec,
};
use sea_orm::{ConnectionTrait, DatabaseBackend, Statement, TransactionTrait, Value};
use serde_json::Value as Json;

/// A provisioned pool tenant: its schema, a `TenantContext` and a resolved
/// owner execution context (entity, primary book, owner scopes).
pub struct Tenant {
    pub schema: String,
    pub tctx: TenantContext,
    pub ctx: ResolvedExecutionContext,
}

pub fn committed(execution: Execution, what: &str) -> Json {
    match execution {
        Execution::Committed { receipt, .. } => {
            assert_eq!(receipt.state.as_str(), "SUCCEEDED", "{what}: {receipt:?}");
            receipt.result.clone().expect("result")
        }
        Execution::Replay { .. } => panic!("{what}: unexpected replay"),
    }
}

/// Run one of the v2 suite read queries inside the tenant's schema.
pub async fn read(reg: &DbRegistry, t: &Tenant, name: &str, params: Vec<Value>) -> Vec<Json> {
    let (_, sql, order) = core_lib::api::v2::suite::reads::all_queries()
        .into_iter()
        .find(|(n, _, _)| n == name)
        .unwrap_or_else(|| panic!("no query named {name}"));
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        t.schema
    ))
    .await
    .expect("search_path");
    let wrapped = format!("SELECT to_jsonb(t)::text AS j FROM ({sql}) t ORDER BY {order}");
    let rows = tx
        .query_all(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            &wrapped,
            params,
        ))
        .await
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    let out = rows
        .iter()
        .map(|r| serde_json::from_str(&r.try_get::<String>("", "j").unwrap()).unwrap())
        .collect();
    tx.rollback().await.ok();
    out
}

pub async fn count(reg: &DbRegistry, t: &Tenant, query: &str) -> i64 {
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        t.schema
    ))
    .await
    .expect("search_path");
    let n = tx
        .query_one(Statement::from_string(
            DatabaseBackend::Postgres,
            query.to_string(),
        ))
        .await
        .expect("count query")
        .expect("count row")
        .try_get("", "n")
        .expect("n");
    tx.rollback().await.ok();
    n
}

pub fn text(v: &str) -> Value {
    Value::String(Some(Box::new(v.to_string())))
}

pub async fn get_party(reg: &DbRegistry, t: &Tenant, party_id: &str) -> Json {
    let rows = read(
        reg,
        t,
        "get_party",
        vec![text(&t.ctx.entity_id().to_string()), text(party_id)],
    )
    .await;
    assert_eq!(rows.len(), 1, "party {party_id} readable");
    rows.into_iter().next().unwrap()
}

pub fn address(
    kind: AddressKind,
    key: &str,
    line1: &str,
    region: &str,
    primary: bool,
) -> AddressInput {
    AddressInput {
        address_id: None,
        address_key: key.into(),
        address_kind: kind,
        line1: line1.into(),
        line2: None,
        city: Some("Pune".into()),
        region: Some(region.into()),
        postal_code: Some("411001".into()),
        country_code: "IN".into(),
        is_primary: primary,
    }
}

pub fn channel(kind: ChannelKind, key: &str, value: &str, primary: bool) -> ChannelInput {
    ChannelInput {
        channel_id: None,
        channel_key: key.into(),
        channel: kind,
        channel_value: value.into(),
        is_primary: primary,
    }
}

pub fn spec(name: &str) -> PartyCreateSpec {
    PartyCreateSpec {
        display_name: name.into(),
        party_kind: PartyKind::Organization,
        external_ref: None,
        notes: String::new(),
        default_payment_terms_id: None,
        roles: vec![PartyRoleKind::Customer],
        addresses: vec![],
        channels: vec![],
        tax_identities: vec![],
    }
}

pub fn update(party_id: uuid::Uuid, version: i64) -> PartyUpdateSpec {
    PartyUpdateSpec {
        party_id,
        expected_version: version,
        display_name: None,
        status: None,
        notes: None,
        default_payment_terms_id: None,
        open_roles: vec![],
        close_roles: vec![],
        addresses: vec![],
        channels: vec![],
        tax_identities: vec![],
    }
}

pub async fn make_terms(reg: &DbRegistry, t: &Tenant, code: &str, days: i32) -> String {
    let out = committed(
        md::upsert_terms(
            reg,
            &t.ctx,
            &format!("terms-{code}"),
            TermsSpec {
                code: code.into(),
                label: format!("Net {days}"),
                due_days: days,
                discount_percent: None,
                discount_days: None,
            },
        )
        .await
        .expect("terms"),
        "terms",
    );
    out["payment_terms_id"].as_str().unwrap().to_string()
}

pub async fn make_party(
    reg: &DbRegistry,
    t: &Tenant,
    key: &str,
    spec: PartyCreateSpec,
) -> (uuid::Uuid, i64) {
    let out = committed(
        md::create_party(reg, &t.ctx, key, spec)
            .await
            .expect("create party"),
        "create party",
    );
    (
        out["party_id"].as_str().unwrap().parse().unwrap(),
        out["row_version"].as_i64().unwrap(),
    )
}

// ---------------------------------------------------------------------------
// P1 — a valid create spec round-trips through the party record read.
// ---------------------------------------------------------------------------
pub async fn p1_party_record_round_trips(reg: &DbRegistry, t: &Tenant) {
    let terms = make_terms(reg, t, "NET30", 30).await;
    let mut s = spec("Acme Traders");
    s.notes = "Prefers email".into();
    s.default_payment_terms_id = Some(terms.parse().unwrap());
    s.roles = vec![PartyRoleKind::Customer, PartyRoleKind::Payee];
    s.addresses = vec![
        address(
            AddressKind::Billing,
            "b",
            "1 Market Road",
            "Maharashtra",
            true,
        ),
        address(AddressKind::Shipping, "s", "9 Dock Lane", "Gujarat", false),
    ];
    s.channels = vec![
        channel(ChannelKind::Email, "email", "ap@acme.test", true),
        channel(ChannelKind::Phone, "phone", "+91 20 5550100", true),
    ];
    s.tax_identities = vec![TaxIdentityInput {
        jurisdiction: "IN".into(),
        identity_type: "GSTIN".into(),
        identity_value: "27AAPFU0939F1ZV".into(),
        valid_from: None,
        valid_to: None,
    }];
    let (id, version) = make_party(reg, t, "p1-create", s).await;
    assert_eq!(version, 1);

    let p = get_party(reg, t, &id.to_string()).await;
    assert_eq!(p["display_name"], "Acme Traders");
    assert_eq!(p["notes"], "Prefers email");
    assert_eq!(p["roles"], serde_json::json!(["CUSTOMER", "PAYEE"]));
    assert_eq!(p["default_payment_terms_id"], terms);
    assert_eq!(p["default_payment_terms"]["code"], "NET30");
    assert_eq!(p["default_payment_terms"]["due_days"], 30);
    let addrs = p["addresses"].as_array().unwrap();
    assert_eq!(addrs.len(), 2);
    let kinds: Vec<_> = addrs
        .iter()
        .map(|a| a["address_kind"].as_str().unwrap())
        .collect();
    assert!(kinds.contains(&"BILLING") && kinds.contains(&"SHIPPING"));
    assert!(addrs.iter().all(|a| a["address_id"].is_string()));
    let ch = p["channels"].as_array().unwrap();
    assert_eq!(ch.len(), 2);
    let tax = p["tax_identities"].as_array().unwrap();
    assert_eq!(tax.len(), 1);
    assert_eq!(tax[0]["identity_value"], "27AAPFU0939F1ZV");
    assert!(tax[0]["tax_identity_id"].is_string());
}

// ---------------------------------------------------------------------------
// P2 — editing an address or channel by id updates in place.
// ---------------------------------------------------------------------------
pub async fn p2_editing_an_address_or_channel_by_id_never_adds_a_row(reg: &DbRegistry, t: &Tenant) {
    let mut s = spec("Bright Supplies");
    s.addresses = vec![address(
        AddressKind::Billing,
        "b",
        "5 Old Street",
        "Karnataka",
        true,
    )];
    s.channels = vec![channel(
        ChannelKind::Email,
        "email",
        "old@bright.test",
        true,
    )];
    let (id, v) = make_party(reg, t, "p2-create", s).await;

    let p = get_party(reg, t, &id.to_string()).await;
    let addr_id: uuid::Uuid = p["addresses"][0]["address_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let chan_id: uuid::Uuid = p["channels"][0]["channel_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // Edit both in place, twice, through distinct commands.
    let mut version = v;
    for (i, (line, email)) in [
        ("7 New Street", "new@bright.test"),
        ("8 Newer Street", "newer@bright.test"),
    ]
    .iter()
    .enumerate()
    {
        let mut u = update(id, version);
        let mut a = address(AddressKind::Billing, "b", line, "Karnataka", true);
        a.address_id = Some(addr_id);
        let mut c = channel(ChannelKind::Email, "email", email, true);
        c.channel_id = Some(chan_id);
        u.addresses = vec![a];
        u.channels = vec![c];
        let out = committed(
            md::update_party(reg, &t.ctx, &format!("p2-edit-{i}"), u)
                .await
                .expect("update"),
            "edit",
        );
        version = out["row_version"].as_i64().unwrap();
    }

    let p = get_party(reg, t, &id.to_string()).await;
    assert_eq!(
        p["addresses"].as_array().unwrap().len(),
        1,
        "no second address row"
    );
    assert_eq!(
        p["channels"].as_array().unwrap().len(),
        1,
        "no second channel row"
    );
    assert_eq!(p["addresses"][0]["address_id"], addr_id.to_string());
    assert_eq!(p["addresses"][0]["line1"], "8 Newer Street");
    assert_eq!(p["channels"][0]["channel_value"], "newer@bright.test");
    let n = count(
        reg,
        t,
        &format!("SELECT row_version AS n FROM party_addresses WHERE address_id = '{addr_id}'"),
    )
    .await;
    assert_eq!(n, 3, "two in-place edits advance the address row version");

    // A second primary of the same kind demotes the first; both stay.
    let mut u = update(id, version);
    u.addresses = vec![address(
        AddressKind::Billing,
        "b2",
        "2 Annex Road",
        "Karnataka",
        true,
    )];
    committed(
        md::update_party(reg, &t.ctx, "p2-second-primary", u)
            .await
            .expect("update"),
        "second primary",
    );
    let p = get_party(reg, t, &id.to_string()).await;
    let addrs = p["addresses"].as_array().unwrap();
    assert_eq!(addrs.len(), 2);
    assert_eq!(
        addrs.iter().filter(|a| a["is_primary"] == true).count(),
        1,
        "one primary per kind"
    );

    // An id that belongs to another party is not found, never created.
    let (other, ov) = make_party(reg, t, "p2-other", spec("Other Co")).await;
    let mut u = update(other, ov);
    let mut a = address(AddressKind::Billing, "b", "x", "Karnataka", false);
    a.address_id = Some(addr_id);
    u.addresses = vec![a];
    let err = md::update_party(reg, &t.ctx, "p2-foreign", u).await;
    match err {
        Ok(Execution::Committed { receipt, .. }) => {
            assert_ne!(
                receipt.state.as_str(),
                "SUCCEEDED",
                "foreign address id must not succeed"
            )
        }
        Ok(_) => {}
        Err(_) => {}
    }
    assert_eq!(
        get_party(reg, t, &other.to_string()).await["addresses"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
}

// ---------------------------------------------------------------------------
// Default terms must be a payment_terms row of the same entity.
// ---------------------------------------------------------------------------
pub async fn p1b_default_terms_must_exist_in_the_entity(reg: &DbRegistry, t: &Tenant) {
    let mut s = spec("Terms Test");
    s.default_payment_terms_id = Some(uuid::Uuid::new_v4());
    let r = md::create_party(reg, &t.ctx, "p1b-missing", s).await;
    let rejected = match r {
        Err(_) => true,
        Ok(Execution::Committed { receipt, .. }) => receipt.state.as_str() != "SUCCEEDED",
        Ok(_) => false,
    };
    assert!(rejected, "a terms id that does not exist is refused");
    assert_eq!(
        count(
            reg,
            t,
            "SELECT count(*) AS n FROM parties WHERE display_name = 'Terms Test'"
        )
        .await,
        0
    );
}
