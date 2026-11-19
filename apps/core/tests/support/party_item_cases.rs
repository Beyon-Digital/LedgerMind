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
use core_lib::finance::commercial::master_data::import::{
    BulkPatch, CommitRow, ImportRow, PreviewItem,
};
use core_lib::finance::commercial::master_data::service as md;
use core_lib::finance::commercial::master_data::types::{
    AddressInput, AddressKind, CatalogItemKind, CatalogItemSpec, CatalogLinkSpec, ChannelInput,
    ChannelKind, PartyClearField, PartyCreateSpec, PartyKind, PartyMergeSpec, PartyRoleKind,
    PartyStatus, PartyUpdateSpec, TaxIdentityInput, TaxIdentityKey, TaxTreatment, TermsSpec,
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
    core_lib::api::v2::suite::reads::with_derived_party_facts(rows.into_iter().next().unwrap())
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
        credit_limit: None,
        default_currency: None,
        tax_treatment: None,
        acknowledge_duplicates: false,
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
        credit_limit: None,
        default_currency: None,
        tax_treatment: None,
        clear_fields: vec![],
        remove_address_ids: vec![],
        remove_channel_ids: vec![],
        remove_tax_identities: vec![],
        acknowledge_duplicates: false,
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

/// True when a command was refused: an error, or a receipt that is not SUCCEEDED.
pub fn refused(
    r: &Result<Execution, core_lib::finance::commercial::master_data::MasterDataError>,
) -> bool {
    match r {
        Err(_) => true,
        Ok(Execution::Committed { receipt, .. }) => receipt.state.as_str() != "SUCCEEDED",
        Ok(_) => false,
    }
}

pub fn tax(jurisdiction: &str, ty: &str, value: &str) -> TaxIdentityInput {
    TaxIdentityInput {
        jurisdiction: jurisdiction.into(),
        identity_type: ty.into(),
        identity_value: value.into(),
        valid_from: None,
        valid_to: None,
    }
}

// ---------------------------------------------------------------------------
// P3 (stored) — tax identities are checked per type and stored normalized.
// ---------------------------------------------------------------------------
pub async fn p3_tax_identities_are_validated_and_stored_normalized(reg: &DbRegistry, t: &Tenant) {
    // A GSTIN with a wrong check digit is refused and nothing is created.
    let mut bad = spec("Bad Gstin Co");
    bad.tax_identities = vec![tax("IN", "GSTIN", "27AAPFU0939F1ZA")];
    assert!(
        refused(&md::create_party(reg, &t.ctx, "p3-bad", bad).await),
        "bad checksum refused"
    );
    assert_eq!(
        count(
            reg,
            t,
            "SELECT count(*) AS n FROM parties WHERE display_name = 'Bad Gstin Co'"
        )
        .await,
        0,
        "a refused command leaves no party behind"
    );

    // Lower case and spaces are normalized before storing.
    let mut ok = spec("Good Gstin Co");
    ok.tax_identities = vec![
        tax("IN", "gstin", " 27aapfu0939f1zv "),
        tax("IN", "PAN", "aapfu0939f"),
    ];
    let (id, v) = make_party(reg, t, "p3-ok", ok).await;
    let p = get_party(reg, t, &id.to_string()).await;
    let ids = p["tax_identities"].as_array().unwrap();
    assert_eq!(ids.len(), 2);
    let gstin = ids
        .iter()
        .find(|i| i["identity_type"] == "GSTIN")
        .expect("GSTIN stored upper-case");
    assert_eq!(gstin["identity_value"], "27AAPFU0939F1ZV");
    assert_eq!(gstin["state_name"], "Maharashtra");
    assert_eq!(gstin["pan"], "AAPFU0939F");
    assert_eq!(gstin["checksum_valid"], true);

    // An update with an invalid PAN is refused and the old value survives.
    let mut u = update(id, v);
    u.tax_identities = vec![tax("IN", "PAN", "NOTAPAN")];
    assert!(refused(&md::update_party(reg, &t.ctx, "p3-upd", u).await));
    let p = get_party(reg, t, &id.to_string()).await;
    assert_eq!(
        p["row_version"], v,
        "a refused update does not advance the version"
    );
    assert!(p["tax_identities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["identity_value"] == "AAPFU0939F"));
}

// ---------------------------------------------------------------------------
// P4 — state derivation and mismatch warnings reach the record and the receipt.
// ---------------------------------------------------------------------------
pub async fn p4_state_mismatch_and_missing_gstin_are_warnings_not_errors(
    reg: &DbRegistry,
    t: &Tenant,
) {
    let mut s = spec("Mismatch Traders");
    s.tax_treatment = Some(TaxTreatment::Registered);
    s.addresses = vec![address(
        AddressKind::Billing,
        "b",
        "1 Lake Road",
        "Karnataka",
        true,
    )];
    s.tax_identities = vec![tax("IN", "GSTIN", "27AAPFU0939F1ZV")];
    let out = committed(
        md::create_party(reg, &t.ctx, "p4-create", s)
            .await
            .expect("a mismatch is not an error"),
        "create",
    );
    let warnings = out["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0]["code"], "state_mismatch");
    let id = out["party_id"].as_str().unwrap().to_string();

    let p = get_party(reg, t, &id).await;
    let w = p["warnings"].as_array().unwrap();
    assert_eq!(w.len(), 1);
    assert_eq!(w[0]["address_id"], p["addresses"][0]["address_id"]);

    // Fixing the region clears the warning.
    let addr_id: uuid::Uuid = p["addresses"][0]["address_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let mut u = update(id.parse().unwrap(), p["row_version"].as_i64().unwrap());
    let mut a = address(
        AddressKind::Billing,
        "b",
        "1 Lake Road",
        "Maharashtra",
        true,
    );
    a.address_id = Some(addr_id);
    u.addresses = vec![a];
    let out = committed(
        md::update_party(reg, &t.ctx, "p4-fix", u).await.unwrap(),
        "fix",
    );
    assert_eq!(out["warnings"].as_array().unwrap().len(), 0);

    // Registered with no GSTIN at all warns; an overseas party does not.
    let mut r = spec("No Gstin Co");
    r.tax_treatment = Some(TaxTreatment::Registered);
    r.addresses = vec![address(
        AddressKind::Billing,
        "b",
        "2 Hill Road",
        "Gujarat",
        true,
    )];
    let out = committed(
        md::create_party(reg, &t.ctx, "p4-nogstin", r)
            .await
            .unwrap(),
        "no gstin",
    );
    assert_eq!(out["warnings"][0]["code"], "missing_gstin");
    let mut o = spec("Overseas Co");
    o.tax_treatment = Some(TaxTreatment::Overseas);
    let out = committed(
        md::create_party(reg, &t.ctx, "p4-overseas", o)
            .await
            .unwrap(),
        "overseas",
    );
    assert_eq!(out["warnings"].as_array().unwrap().len(), 0);
}

// ---------------------------------------------------------------------------
// P5 (stored) — credit limit, default currency and tax treatment round-trip exactly.
// ---------------------------------------------------------------------------
pub async fn p5_credit_limit_currency_and_treatment_round_trip(reg: &DbRegistry, t: &Tenant) {
    let mut s = spec("Credit Co");
    s.credit_limit = Some("125000.5".into());
    s.default_currency = Some("INR".into());
    s.tax_treatment = Some(TaxTreatment::Composition);
    let (id, v) = make_party(reg, t, "p5-create", s).await;
    let p = get_party(reg, t, &id.to_string()).await;
    assert_eq!(
        p["credit_limit"], "125000.5000",
        "exact four-digit decimal text, never a float"
    );
    assert_eq!(p["default_currency"], "INR");
    assert_eq!(p["tax_treatment"], "COMPOSITION");

    // An update changes only what it names.
    let mut u = update(id, v);
    u.credit_limit = Some("0.0001".into());
    committed(
        md::update_party(reg, &t.ctx, "p5-upd", u).await.unwrap(),
        "update",
    );
    let p = get_party(reg, t, &id.to_string()).await;
    assert_eq!(p["credit_limit"], "0.0001");
    assert_eq!(p["default_currency"], "INR");
    assert_eq!(p["tax_treatment"], "COMPOSITION");

    // Refused: negative, five fractional digits, bad currency. Nothing changes.
    for (i, (limit, cur)) in [
        (Some("-1"), None),
        (Some("1.00001"), None),
        (None, Some("inr")),
        (None, Some("RUPEE")),
    ]
    .iter()
    .enumerate()
    {
        let mut u = update(id, p["row_version"].as_i64().unwrap());
        u.credit_limit = limit.map(str::to_string);
        u.default_currency = cur.map(str::to_string);
        assert!(
            refused(&md::update_party(reg, &t.ctx, &format!("p5-bad-{i}"), u).await),
            "case {i}"
        );
    }
    let after = get_party(reg, t, &id.to_string()).await;
    assert_eq!(after["credit_limit"], "0.0001");
    assert_eq!(after["row_version"], p["row_version"]);
}

/// Run raw SQL in the tenant's schema (test fixtures: documents, open items).
pub async fn exec(reg: &DbRegistry, t: &Tenant, sql: &str) {
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        t.schema
    ))
    .await
    .expect("search_path");
    tx.execute_unprepared(sql)
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
    tx.commit().await.expect("commit");
}

pub async fn text_of(reg: &DbRegistry, t: &Tenant, query: &str) -> String {
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        t.schema
    ))
    .await
    .expect("search_path");
    let v: String = tx
        .query_one(Statement::from_string(
            DatabaseBackend::Postgres,
            query.to_string(),
        ))
        .await
        .expect("query")
        .expect("row")
        .try_get("", "v")
        .expect("v");
    tx.rollback().await.ok();
    v
}

fn warning_codes(out: &Json) -> Vec<String> {
    out["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["code"].as_str().unwrap().to_string())
        .collect()
}

// ---------------------------------------------------------------------------
// P7 — the normalized name key ignores case, punctuation, spacing and legal suffixes.
// ---------------------------------------------------------------------------
pub async fn p7_name_key_ignores_case_punctuation_spacing_and_legal_suffixes(
    reg: &DbRegistry,
    t: &Tenant,
) {
    let same: &[(&str, &str)] = &[
        ("Acme Traders Pvt. Ltd.", "ACME  traders private limited"),
        ("Smith & Sons", "smith and sons"),
        ("Tata Consultancy Services Ltd", "tata consultancy services"),
        ("Bright-Side Inc.", "bright side"),
        ("  Zen   Co  ", "zen"),
    ];
    for (a, b) in same {
        let n = text_of(
            reg,
            t,
            &format!("SELECT (party_name_key('{a}') = party_name_key('{b}'))::text AS v"),
        )
        .await;
        assert_eq!(n, "true", "{a} == {b}");
        // Idempotent.
        let again = text_of(
            reg,
            t,
            &format!(
                "SELECT (party_name_key(party_name_key('{a}')) = party_name_key('{a}'))::text AS v"
            ),
        )
        .await;
        assert_eq!(again, "true", "idempotent for {a}");
    }
    let different: &[(&str, &str)] = &[
        ("Acme Traders", "Acme Trading"),
        ("North Star", "South Star"),
        ("Co", "Inc"),
    ];
    for (a, b) in different {
        let n = text_of(
            reg,
            t,
            &format!("SELECT (party_name_key('{a}') = party_name_key('{b}'))::text AS v"),
        )
        .await;
        // A name made only of suffixes falls back to its plain folded form.
        assert_eq!(n, "false", "{a} != {b}");
    }
}

// ---------------------------------------------------------------------------
// P6 — duplicate detection on create and update.
// ---------------------------------------------------------------------------
pub async fn p6_duplicates_are_found_by_tax_number_name_and_email(reg: &DbRegistry, t: &Tenant) {
    let mut a = spec("Acme Traders Pvt Ltd");
    a.channels = vec![channel(ChannelKind::Email, "email", "AP@Acme.test", true)];
    a.tax_identities = vec![tax("IN", "GSTIN", "27AAPFU0939F1ZV")];
    let (a_id, a_v) = make_party(reg, t, "p6-a", a).await;

    // A different party raises nothing.
    let out = committed(
        md::create_party(reg, &t.ctx, "p6-unrelated", spec("Zenith Logistics"))
            .await
            .unwrap(),
        "unrelated",
    );
    assert!(warning_codes(&out).is_empty(), "{out}");

    // Same normalized name: a warning, never a block.
    let out = committed(
        md::create_party(reg, &t.ctx, "p6-name", spec("ACME traders private limited"))
            .await
            .unwrap(),
        "name",
    );
    assert_eq!(warning_codes(&out), vec!["duplicate_name"]);
    assert_eq!(out["warnings"][0]["party_ids"][0], a_id.to_string());

    // Same email in another case: a warning.
    let mut c = spec("Completely Different Name");
    c.channels = vec![channel(ChannelKind::Email, "email", "ap@acme.TEST", true)];
    let out = committed(
        md::create_party(reg, &t.ctx, "p6-email", c).await.unwrap(),
        "email",
    );
    assert_eq!(warning_codes(&out), vec!["duplicate_email"]);

    // Same tax number: refused, nothing is created.
    let mut d = spec("Gstin Twin");
    d.tax_identities = vec![tax("IN", "GSTIN", "27AAPFU0939F1ZV")];
    assert!(refused(
        &md::create_party(reg, &t.ctx, "p6-tax", d.clone()).await
    ));
    assert_eq!(
        count(
            reg,
            t,
            "SELECT count(*) AS n FROM parties WHERE display_name = 'Gstin Twin'"
        )
        .await,
        0
    );
    // Acknowledged: created, and the duplicate is still reported.
    d.acknowledge_duplicates = true;
    let out = committed(
        md::create_party(reg, &t.ctx, "p6-tax-ack", d)
            .await
            .unwrap(),
        "ack",
    );
    assert!(
        warning_codes(&out).contains(&"duplicate_tax_id".to_string()),
        "{out}"
    );

    // An update that touches nothing duplicate-relevant never trips on one that
    // already exists.
    let mut u = update(a_id, a_v);
    u.notes = Some("A note".into());
    let out = committed(
        md::update_party(reg, &t.ctx, "p6-note", u).await.unwrap(),
        "note",
    );
    assert!(
        !warning_codes(&out)
            .iter()
            .any(|c| c.starts_with("duplicate_")),
        "an unrelated edit is not noisy: {out}"
    );

    // Renaming onto an existing name warns; party never matches itself.
    let (z, zv) = make_party(reg, t, "p6-z", spec("Quiet Co")).await;
    let mut u = update(z, zv);
    u.display_name = Some("Acme Traders".into());
    let out = committed(
        md::update_party(reg, &t.ctx, "p6-rename", u).await.unwrap(),
        "rename",
    );
    assert!(warning_codes(&out).contains(&"duplicate_name".to_string()));
}

// ---------------------------------------------------------------------------
// P8 + P9 — merge keeps history, rewrites nothing posted, and reads follow the alias.
// ---------------------------------------------------------------------------
pub async fn p8_merge_unions_records_and_rewrites_no_posted_document(reg: &DbRegistry, t: &Tenant) {
    let entity = t.ctx.entity_id();
    let mut src = spec("Old Name Traders");
    src.roles = vec![PartyRoleKind::Customer];
    src.credit_limit = Some("5000".into());
    src.channels = vec![
        channel(ChannelKind::Email, "email", "old@traders.test", true),
        channel(ChannelKind::Phone, "phone", "+91 20 5550101", true),
    ];
    src.addresses = vec![address(
        AddressKind::Billing,
        "b",
        "1 Old Road",
        "Gujarat",
        true,
    )];
    src.tax_identities = vec![
        tax("IN", "PAN", "AAPFU0939F"),
        tax("IN", "TAN", "PNEA12345B"),
    ];
    let (s_id, s_v) = make_party(reg, t, "p8-src", src).await;

    let mut tgt = spec("New Name Traders");
    tgt.roles = vec![PartyRoleKind::Vendor];
    tgt.channels = vec![channel(
        ChannelKind::Email,
        "email",
        "OLD@traders.test",
        true,
    )];
    tgt.tax_identities = vec![tax("IN", "PAN", "AAACM5586C")];
    let (t_id, t_v) = make_party(reg, t, "p8-tgt", tgt).await;

    // A posted-looking document and line on the source, fingerprinted.
    exec(
        reg,
        t,
        &format!(
            "INSERT INTO commercial_headers_v2(header_id, entity_id, document_kind, status, party_id, temporary_ref, currency, created_command_id, created_by_kind, created_by_id) \
              VALUES ('eeeeeeee-0000-0000-0000-0000000000a1','{entity}','INVOICE','DRAFT','{s_id}','DRAFT-P8','INR','cccccccc-0000-0000-0000-000000000002','USER','dddddddd-0000-0000-0000-000000000001'); \
             INSERT INTO commercial_lines_v2(line_id, header_id, entity_id, ordinal, description, quantity, unit_price, extended, tax_base, net_amount, tax_amount, gross_amount) \
              VALUES ('eeeeeeee-0000-0000-0000-0000000000b1','eeeeeeee-0000-0000-0000-0000000000a1','{entity}',1,'Consulting',1,100,100,100,100,18,118);"
        ),
    )
    .await;
    let fingerprint = "SELECT md5((SELECT h::text FROM commercial_headers_v2 h WHERE header_id = 'eeeeeeee-0000-0000-0000-0000000000a1') \
                              || (SELECT l::text FROM commercial_lines_v2 l WHERE line_id = 'eeeeeeee-0000-0000-0000-0000000000b1')) AS v";
    let before = text_of(reg, t, fingerprint).await;

    // Refusals first: self, stale version, wrong entity-less id.
    let m = |sv, tv| PartyMergeSpec {
        source_party_id: s_id,
        target_party_id: t_id,
        expected_source_version: sv,
        expected_target_version: tv,
    };
    assert!(
        refused(
            &md::merge_parties(
                reg,
                &t.ctx,
                "p8-self",
                PartyMergeSpec {
                    source_party_id: s_id,
                    target_party_id: s_id,
                    expected_source_version: s_v,
                    expected_target_version: s_v,
                }
            )
            .await
        ),
        "a party cannot merge into itself"
    );
    assert!(
        refused(&md::merge_parties(reg, &t.ctx, "p8-stale", m(s_v + 5, t_v)).await),
        "stale version refused"
    );
    assert_eq!(
        count(reg, t, "SELECT count(*) AS n FROM party_aliases").await,
        0,
        "refusals leave no alias"
    );

    let out = committed(
        md::merge_parties(reg, &t.ctx, "p8-merge", m(s_v, t_v))
            .await
            .expect("merge"),
        "merge",
    );
    assert_eq!(out["roles_copied"], 1);
    assert_eq!(
        out["channels_copied"], 1,
        "the shared email is not duplicated"
    );
    assert_eq!(out["addresses_copied"], 1);
    assert_eq!(out["tax_identities_copied"], 1, "TAN is new, PAN conflicts");
    assert_eq!(out["tax_identities_conflicting"], 1);

    // The posted document and line are byte-identical.
    assert_eq!(
        text_of(reg, t, fingerprint).await,
        before,
        "no posted row was rewritten"
    );
    assert_eq!(
        count(reg, t, "SELECT count(*) AS n FROM party_aliases").await,
        1
    );

    // The source is history: inactive, annotated, readable, pointing at the survivor.
    let src = get_party(reg, t, &s_id.to_string()).await;
    assert_eq!(src["status"], "INACTIVE");
    assert_eq!(src["merged_into"]["party_id"], t_id.to_string());
    assert!(src["notes"]
        .as_str()
        .unwrap()
        .contains("Merged into New Name Traders"));

    // The survivor holds the union and keeps its own PAN.
    let tgt = get_party(reg, t, &t_id.to_string()).await;
    assert_eq!(tgt["roles"], serde_json::json!(["CUSTOMER", "VENDOR"]));
    assert_eq!(
        tgt["credit_limit"], "5000.0000",
        "empty commercial field filled from the source"
    );
    assert_eq!(
        tgt["channels"].as_array().unwrap().len(),
        2,
        "email shared, phone copied"
    );
    assert_eq!(tgt["addresses"].as_array().unwrap().len(), 1);
    let pan = tgt["tax_identities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["identity_type"] == "PAN")
        .unwrap();
    assert_eq!(
        pan["identity_value"], "AAACM5586C",
        "the target's value wins"
    );
    assert!(tgt["tax_identities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["identity_type"] == "TAN"));
    assert_eq!(tgt["merged_from"][0]["party_id"], s_id.to_string());

    // Replay returns the original receipt; it does not merge twice.
    let replay = md::merge_parties(reg, &t.ctx, "p8-merge", m(s_v, t_v))
        .await
        .expect("replay");
    assert!(
        matches!(replay, Execution::Replay { .. }),
        "same key replays"
    );
    assert_eq!(
        count(reg, t, "SELECT count(*) AS n FROM party_aliases").await,
        1
    );

    // A merged-away party cannot be merged again, edited, or reactivated.
    let (other, ov) = make_party(reg, t, "p8-other", spec("Other Traders")).await;
    let again = PartyMergeSpec {
        source_party_id: s_id,
        target_party_id: other,
        expected_source_version: s_v + 1,
        expected_target_version: ov,
    };
    assert!(refused(
        &md::merge_parties(reg, &t.ctx, "p8-again", again).await
    ));
    let mut u = update(s_id, s_v + 1);
    u.status = Some(PartyStatus::Active);
    assert!(
        refused(&md::update_party(reg, &t.ctx, "p8-react", u).await),
        "merged parties cannot be reactivated"
    );
    let mut u = update(s_id, s_v + 1);
    u.notes = Some("edit".into());
    assert!(
        refused(&md::update_party(reg, &t.ctx, "p8-edit", u).await),
        "merged parties are read-only"
    );
    // An inactive target is refused.
    let (inactive, iv) = make_party(reg, t, "p8-inactive", spec("Dormant Co")).await;
    let mut u = update(inactive, iv);
    u.status = Some(PartyStatus::Inactive);
    committed(
        md::update_party(reg, &t.ctx, "p8-deact", u).await.unwrap(),
        "deactivate",
    );
    let (x, xv) = make_party(reg, t, "p8-x", spec("Fresh Co")).await;
    let into_inactive = PartyMergeSpec {
        source_party_id: x,
        target_party_id: inactive,
        expected_source_version: xv,
        expected_target_version: iv + 1,
    };
    assert!(refused(
        &md::merge_parties(reg, &t.ctx, "p8-into-inactive", into_inactive).await
    ));

    // P9: party-scoped reads for the survivor include the source's documents,
    // and a document started on the old id lands on the survivor.
    for who in [t_id, s_id] {
        let headers = read(
            reg,
            t,
            "list_headers",
            vec![
                text(&entity.to_string()),
                Value::String(None),
                Value::String(None),
                text(&who.to_string()),
                Value::String(None),
                Value::String(None),
                Value::String(None),
                Value::String(None),
                Value::String(None),
                Value::BigInt(Some(50)),
            ],
        )
        .await;
        assert!(
            headers
                .iter()
                .any(|h| h["header_id"] == "eeeeeeee-0000-0000-0000-0000000000a1"),
            "reading by {who} finds the source's document"
        );
    }
    let conn = reg.dedicated_tenant_pool_connection().await.unwrap();
    let tx = conn.begin().await.unwrap();
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        t.schema
    ))
    .await
    .unwrap();
    let resolved = core_lib::finance::commercial::documents::rows::resolve_party_alias(&tx, s_id)
        .await
        .unwrap();
    assert_eq!(
        resolved, t_id,
        "a draft started on the merged-away id goes to the survivor"
    );
    assert_eq!(
        core_lib::finance::commercial::documents::rows::resolve_party_alias(&tx, t_id)
            .await
            .unwrap(),
        t_id
    );
    tx.rollback().await.ok();
}

// ---------------------------------------------------------------------------
// P10 + P11 — clearing and removing really remove; reactivation restores.
// ---------------------------------------------------------------------------
pub async fn p10_clearing_and_removing_fields_removes_them_everywhere(
    reg: &DbRegistry,
    t: &Tenant,
) {
    let terms = make_terms(reg, t, "NET45", 45).await;
    let mut s = spec("Clearable Co");
    s.default_payment_terms_id = Some(terms.parse().unwrap());
    s.credit_limit = Some("900".into());
    s.default_currency = Some("INR".into());
    s.tax_treatment = Some(TaxTreatment::Unregistered);
    s.channels = vec![
        channel(ChannelKind::Email, "email", "c@clear.test", true),
        channel(ChannelKind::Phone, "phone", "+91 11 5550102", true),
    ];
    s.addresses = vec![address(
        AddressKind::Billing,
        "b",
        "3 Clear Road",
        "Kerala",
        true,
    )];
    s.tax_identities = vec![tax("IN", "PAN", "AAPFU0939F")];
    let (id, v) = make_party(reg, t, "p10-create", s).await;
    let p = get_party(reg, t, &id.to_string()).await;
    let chan = |kind: &str| -> uuid::Uuid {
        p["channels"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["channel"] == kind)
            .unwrap()["channel_id"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap()
    };
    let addr: uuid::Uuid = p["addresses"][0]["address_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // Setting and clearing one field together is refused.
    let mut bad = update(id, v);
    bad.credit_limit = Some("1".into());
    bad.clear_fields = vec![PartyClearField::CreditLimit];
    assert!(refused(
        &md::update_party(reg, &t.ctx, "p10-conflict", bad).await
    ));

    // A row that is not this party's is refused and nothing else is applied.
    let (other, ov) = make_party(reg, t, "p10-other", spec("Neighbour Co")).await;
    let mut foreign = update(other, ov);
    foreign.remove_address_ids = vec![addr];
    foreign.notes = Some("must not stick".into());
    assert!(refused(
        &md::update_party(reg, &t.ctx, "p10-foreign", foreign).await
    ));
    assert_eq!(get_party(reg, t, &other.to_string()).await["notes"], "");
    assert_eq!(
        get_party(reg, t, &id.to_string()).await["addresses"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // Remove the email, the address and the tax number; clear the commercial fields.
    let mut u = update(id, v);
    u.remove_channel_ids = vec![chan("EMAIL")];
    u.remove_address_ids = vec![addr];
    u.remove_tax_identities = vec![TaxIdentityKey {
        jurisdiction: "IN".into(),
        identity_type: "pan".into(),
    }];
    u.clear_fields = vec![
        PartyClearField::CreditLimit,
        PartyClearField::DefaultCurrency,
        PartyClearField::TaxTreatment,
        PartyClearField::DefaultPaymentTerms,
    ];
    let out = committed(
        md::update_party(reg, &t.ctx, "p10-clear", u).await.unwrap(),
        "clear",
    );
    assert_eq!(
        out["row_version"],
        v + 1,
        "one version for the whole change"
    );
    let p = get_party(reg, t, &id.to_string()).await;
    assert_eq!(
        p["channels"].as_array().unwrap().len(),
        1,
        "only the phone is left"
    );
    assert_eq!(p["channels"][0]["channel"], "PHONE");
    assert_eq!(p["addresses"].as_array().unwrap().len(), 0);
    assert_eq!(p["tax_identities"].as_array().unwrap().len(), 0);
    assert!(
        p["credit_limit"].is_null()
            && p["default_currency"].is_null()
            && p["tax_treatment"].is_null()
    );
    assert!(p["default_payment_terms_id"].is_null() && p["default_payment_terms"].is_null());
    // Search and the contacts list read the same absence.
    let found = read(
        reg,
        t,
        "search_parties",
        vec![
            text(&t.ctx.entity_id().to_string()),
            Value::String(None),
            Value::String(None),
            text("%Clearable%"),
            Value::String(None),
            Value::String(None),
            Value::BigInt(Some(10)),
        ],
    )
    .await;
    assert_eq!(found.len(), 1);
    assert!(
        found[0]["email"].is_null(),
        "the removed email is gone from search"
    );
    assert!(found[0]["tax_id"].is_null());

    // Setting them again restores them.
    let mut u = update(id, v + 1);
    u.credit_limit = Some("42".into());
    u.channels = vec![channel(
        ChannelKind::Email,
        "email",
        "back@clear.test",
        true,
    )];
    committed(
        md::update_party(reg, &t.ctx, "p10-restore", u)
            .await
            .unwrap(),
        "restore",
    );
    let p = get_party(reg, t, &id.to_string()).await;
    assert_eq!(p["credit_limit"], "42.0000");
    assert_eq!(p["channels"].as_array().unwrap().len(), 2);
}

pub async fn p11_reactivating_restores_the_same_party(reg: &DbRegistry, t: &Tenant) {
    let mut s = spec("Sleepy Co");
    s.channels = vec![channel(ChannelKind::Email, "email", "z@sleepy.test", true)];
    let (id, v) = make_party(reg, t, "p11-create", s).await;
    let mut u = update(id, v);
    u.status = Some(PartyStatus::Inactive);
    let off = committed(
        md::update_party(reg, &t.ctx, "p11-off", u).await.unwrap(),
        "off",
    );
    assert_eq!(off["status"], "INACTIVE");
    let mut u = update(id, v + 1);
    u.status = Some(PartyStatus::Active);
    let on = committed(
        md::update_party(reg, &t.ctx, "p11-on", u).await.unwrap(),
        "on",
    );
    assert_eq!(on["status"], "ACTIVE");
    assert_eq!(on["party_id"], id.to_string(), "same id");
    let p = get_party(reg, t, &id.to_string()).await;
    assert_eq!(p["channels"].as_array().unwrap().len(), 1, "history intact");
    assert_eq!(p["row_version"], v + 2);
}

// ---------------------------------------------------------------------------
// P12 — the import preview writes nothing; the commit applies exactly the
// previewed create and update rows; a re-import creates nothing.
// ---------------------------------------------------------------------------
async fn preview_rows(reg: &DbRegistry, t: &Tenant, rows: &[ImportRow]) -> Vec<PreviewItem> {
    let conn = reg.dedicated_tenant_pool_connection().await.expect("conn");
    let tx = conn.begin().await.expect("begin");
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        t.schema
    ))
    .await
    .expect("search_path");
    let out =
        core_lib::finance::commercial::master_data::import::preview(&tx, t.ctx.entity_id(), rows)
            .await
            .expect("preview");
    tx.rollback().await.ok();
    out
}

fn irow(row: i64, name: &str) -> ImportRow {
    ImportRow {
        row,
        name: name.into(),
        roles: vec!["CUSTOMER".into()],
        ..Default::default()
    }
}

fn commit_rows(rows: &[ImportRow], items: &[PreviewItem]) -> Vec<CommitRow> {
    items
        .iter()
        .filter(|i| i.action == "create" || (i.action == "update" && !i.changes.is_empty()))
        .map(|i| CommitRow {
            row: rows.iter().find(|r| r.row == i.row).unwrap().clone(),
            create: i.action == "create",
            party_id: i.party_id,
            expected_version: i.row_version,
        })
        .collect()
}

pub async fn p12_import_previews_without_writing_and_commits_exactly_the_preview(
    reg: &DbRegistry,
    t: &Tenant,
) {
    make_terms(reg, t, "NET30", 30).await;
    let mut acme = spec("Acme Traders");
    acme.tax_identities = vec![tax("IN", "GSTIN", "27AAPFU0939F1ZV")];
    make_party(reg, t, "p12-acme", acme).await;
    make_party(reg, t, "p12-bright", spec("Bright Supplies")).await;

    let mut new = irow(2, "Cobalt Works");
    new.email = Some("hello@cobalt.test".into());
    new.tax_number = Some("06AAACM5586C1ZL".into());
    new.payment_terms = Some("NET30".into());
    new.credit_limit = Some("1000".into());
    new.address_line1 = Some("4 Forge Lane".into());
    new.address_region = Some("Karnataka".into());
    let mut by_tax = irow(3, "Acme Traders Pvt Ltd");
    by_tax.tax_number = Some("27AAPFU0939F1ZV".into());
    by_tax.email = Some("ap@acme.test".into());
    let mut by_name = irow(4, "BRIGHT supplies");
    by_name.phone = Some("+91 80 5550103".into());
    let no_name = irow(5, "");
    let repeat = {
        let mut r = irow(6, "Cobalt Works");
        r.tax_number = Some("06AAACM5586C1ZL".into());
        r
    };
    let mut bad_terms = irow(7, "Delta Co");
    bad_terms.payment_terms = Some("NET99".into());
    let rows = vec![new, by_tax, by_name, no_name, repeat, bad_terms];

    let parties_before = count(reg, t, "SELECT count(*) AS n FROM parties").await;
    let first = preview_rows(reg, t, &rows).await;
    let second = preview_rows(reg, t, &rows).await;
    assert_eq!(first, second, "the same file previews the same way");
    assert_eq!(
        count(reg, t, "SELECT count(*) AS n FROM parties").await,
        parties_before,
        "preview writes nothing"
    );
    let actions: Vec<_> = first.iter().map(|i| i.action).collect();
    assert_eq!(
        actions,
        vec![
            "create",
            "update",
            "update",
            "invalid",
            "duplicate",
            "invalid"
        ],
        "{first:#?}"
    );
    assert_eq!(
        first[1].changes,
        vec!["email"],
        "matched by tax number; only the email differs"
    );
    assert_eq!(
        first[2].changes,
        vec!["phone"],
        "matched by normalized name"
    );
    assert!(first[3].errors[0].contains("Name is required"));
    assert!(
        first[4].errors[0].contains("row 2"),
        "repeat in the file points at the first row"
    );
    assert!(first[5].errors[0].contains("NET99"));

    // Commit exactly the previewed create and update rows.
    let chosen = commit_rows(&rows, &first);
    assert_eq!(chosen.len(), 3);
    let echo = serde_json::json!({"rows": chosen.iter().map(|c| c.row.row).collect::<Vec<_>>()});
    let out = committed(
        md::import_party_rows(reg, &t.ctx, "p12-import", echo.clone(), chosen.clone())
            .await
            .expect("import"),
        "import",
    );
    assert_eq!(
        (out["created"].as_i64(), out["updated"].as_i64()),
        (Some(1), Some(2))
    );
    assert_eq!(
        count(reg, t, "SELECT count(*) AS n FROM parties").await,
        parties_before + 1
    );
    let cobalt = count(reg, t, "SELECT count(*) AS n FROM parties p JOIN party_addresses a USING (party_id) JOIN party_contact_channels c USING (party_id) JOIN party_tax_identities x USING (party_id) WHERE p.display_name = 'Cobalt Works' AND p.credit_limit = 1000 AND p.default_payment_terms_id IS NOT NULL").await;
    assert_eq!(cobalt, 1, "the new record carries every imported cell");

    // The same file again: nothing is new, nothing changes.
    let again = preview_rows(reg, t, &rows).await;
    let actions: Vec<_> = again.iter().map(|i| i.action).collect();
    assert_eq!(actions[..3], ["update", "update", "update"], "{again:#?}");
    assert!(
        again[..3].iter().all(|i| i.changes.is_empty()),
        "already up to date: {again:#?}"
    );
    assert!(
        commit_rows(&rows, &again).is_empty(),
        "there is nothing left to import"
    );
    // Replaying the first commit returns its receipt and does not import twice.
    let replay = md::import_party_rows(reg, &t.ctx, "p12-import", echo, chosen)
        .await
        .expect("replay");
    assert!(matches!(replay, Execution::Replay { .. }));
    assert_eq!(
        count(reg, t, "SELECT count(*) AS n FROM parties").await,
        parties_before + 1
    );

    // Atomic: one bad row among good ones imports none of them.
    let (_, version) = make_party(reg, t, "p12-edge", spec("Edge Co")).await;
    let mut good = irow(2, "Fresh Co One");
    good.email = Some("one@fresh.test".into());
    let mut stale = irow(3, "Edge Co");
    stale.phone = Some("+91 11 5550104".into());
    let before = count(reg, t, "SELECT count(*) AS n FROM parties").await;
    let all_or_nothing = vec![
        CommitRow {
            row: good,
            create: true,
            party_id: None,
            expected_version: None,
        },
        CommitRow {
            row: stale,
            create: false,
            party_id: Some(
                uuid::Uuid::parse_str(
                    &text_of(
                        reg,
                        t,
                        "SELECT party_id::text AS v FROM parties WHERE display_name = 'Edge Co'",
                    )
                    .await,
                )
                .unwrap(),
            ),
            expected_version: Some(version + 9),
        },
    ];
    assert!(refused(
        &md::import_party_rows(
            reg,
            &t.ctx,
            "p12-atomic",
            serde_json::json!({}),
            all_or_nothing
        )
        .await
    ));
    assert_eq!(
        count(reg, t, "SELECT count(*) AS n FROM parties").await,
        before,
        "nothing was imported"
    );
}

// ---------------------------------------------------------------------------
// P13 — bulk edit applies to every current party and skips, rather than fails on, the rest.
// ---------------------------------------------------------------------------
pub async fn p13_bulk_update_applies_and_reports_skipped_parties(reg: &DbRegistry, t: &Tenant) {
    let (a, av) = make_party(reg, t, "p13-a", spec("Bulk A")).await;
    let (b, bv) = make_party(reg, t, "p13-b", spec("Bulk B")).await;
    let (c, cv) = make_party(reg, t, "p13-c", spec("Bulk C")).await;
    // C moves on after the list was read.
    let mut u = update(c, cv);
    u.notes = Some("changed elsewhere".into());
    committed(
        md::update_party(reg, &t.ctx, "p13-move", u).await.unwrap(),
        "move",
    );

    let patch = BulkPatch {
        status: Some(PartyStatus::Inactive),
        add_roles: vec![PartyRoleKind::Payee],
        ..Default::default()
    };
    let out = committed(
        md::bulk_update_parties(
            reg,
            &t.ctx,
            "p13-bulk",
            serde_json::json!({}),
            vec![(a, av), (b, bv), (c, cv)],
            patch,
        )
        .await
        .expect("bulk"),
        "bulk",
    );
    assert_eq!(out["updated"].as_array().unwrap().len(), 2);
    let skipped = out["skipped"].as_array().unwrap();
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0]["party_id"], c.to_string());
    assert!(
        skipped[0]["reason"].as_str().unwrap().contains("parties"),
        "{skipped:?}"
    );
    for id in [a, b] {
        let p = get_party(reg, t, &id.to_string()).await;
        assert_eq!(p["status"], "INACTIVE");
        assert_eq!(p["roles"], serde_json::json!(["CUSTOMER", "PAYEE"]));
    }
    let untouched = get_party(reg, t, &c.to_string()).await;
    assert_eq!(
        untouched["status"], "ACTIVE",
        "a skipped party is left exactly as it was"
    );
    assert_eq!(untouched["row_version"], cv + 1);

    // Removing a party's only role is skipped, not applied halfway.
    let (d, dv) = make_party(reg, t, "p13-d", spec("Bulk D")).await;
    let out = committed(
        md::bulk_update_parties(
            reg,
            &t.ctx,
            "p13-roles",
            serde_json::json!({"n": 2}),
            vec![(d, dv)],
            BulkPatch {
                remove_roles: vec![PartyRoleKind::Customer],
                status: Some(PartyStatus::Inactive),
                ..Default::default()
            },
        )
        .await
        .unwrap(),
        "roles",
    );
    assert_eq!(out["updated"].as_array().unwrap().len(), 0);
    assert!(out["skipped"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("party_needs_at_least_one_role"));
    let d_after = get_party(reg, t, &d.to_string()).await;
    assert_eq!(
        (d_after["status"].as_str(), d_after["row_version"].as_i64()),
        (Some("ACTIVE"), Some(dv))
    );

    // An empty patch is refused.
    assert!(refused(
        &md::bulk_update_parties(
            reg,
            &t.ctx,
            "p13-empty",
            serde_json::json!({"n": 3}),
            vec![(d, dv)],
            BulkPatch::default()
        )
        .await
    ));
}

// ---------------------------------------------------------------------------
// P14 + P15 — one item master: HSN/SAC and tax category on the item, at most one
// stock item per catalog item, and editing an item never rewrites a document line.
// ---------------------------------------------------------------------------
fn item_spec(
    sku: &str,
    label: &str,
    kind: CatalogItemKind,
    hsn: Option<&str>,
    category: Option<&str>,
) -> CatalogItemSpec {
    CatalogItemSpec {
        sku: sku.into(),
        label: label.into(),
        description: String::new(),
        item_kind: kind,
        uom: None,
        price: None,
        hsn_sac: hsn.map(str::to_string),
        tax_category: category.map(str::to_string),
    }
}

async fn catalog_rows(reg: &DbRegistry, t: &Tenant) -> Vec<Json> {
    read(
        reg,
        t,
        "list_catalog_items",
        vec![
            text(&t.ctx.entity_id().to_string()),
            Value::String(None),
            Value::String(None),
            Value::String(None),
            Value::String(None),
            Value::String(None),
            Value::BigInt(Some(50)),
        ],
    )
    .await
}

pub async fn p14_item_master_links_codes_and_stock(reg: &DbRegistry, t: &Tenant) {
    let entity = t.ctx.entity_id();
    let up = |key: &str, spec: CatalogItemSpec| {
        let key = key.to_string();
        async move { md::upsert_catalog_item(reg, &t.ctx, &key, spec).await }
    };

    // HSN/SAC is 4, 6 or 8 digits; a category is a lowercase slug. Nothing is stored on refusal.
    for (i, bad) in ["847", "84711", "847112345", "84A1", " 8471"]
        .iter()
        .enumerate()
    {
        assert!(
            refused(
                &up(
                    &format!("p14-hsn-{i}"),
                    item_spec("BAD-1", "Bad", CatalogItemKind::Good, Some(bad), None)
                )
                .await
            ),
            "{bad}"
        );
    }
    for (i, bad) in ["Goods", "1goods", "has space", "x".repeat(32).as_str()]
        .iter()
        .enumerate()
    {
        assert!(
            refused(
                &up(
                    &format!("p14-cat-{i}"),
                    item_spec("BAD-2", "Bad", CatalogItemKind::Good, None, Some(bad))
                )
                .await
            ),
            "{bad}"
        );
    }
    assert_eq!(
        count(reg, t, "SELECT count(*) AS n FROM catalog_items").await,
        0,
        "refusals store nothing"
    );

    // Stored, left alone when absent, cleared by an empty string.
    let out = committed(
        up(
            "p14-1",
            item_spec(
                "WID-1",
                "Widget",
                CatalogItemKind::Good,
                Some("8471"),
                Some("goods"),
            ),
        )
        .await
        .unwrap(),
        "create",
    );
    let item_id: uuid::Uuid = out["catalog_item_id"].as_str().unwrap().parse().unwrap();
    let rows = catalog_rows(reg, t).await;
    assert_eq!(
        (
            rows[0]["hsn_sac"].as_str(),
            rows[0]["tax_category"].as_str()
        ),
        (Some("8471"), Some("goods"))
    );
    committed(
        up(
            "p14-2",
            item_spec("WID-1", "Widget renamed", CatalogItemKind::Good, None, None),
        )
        .await
        .unwrap(),
        "rename keeps codes",
    );
    let rows = catalog_rows(reg, t).await;
    assert_eq!(rows[0]["label"], "Widget renamed");
    assert_eq!(
        rows[0]["hsn_sac"], "8471",
        "an absent value leaves the stored one"
    );
    let out = committed(
        up(
            "p14-3",
            item_spec(
                "WID-1",
                "Widget renamed",
                CatalogItemKind::Good,
                Some(""),
                Some(""),
            ),
        )
        .await
        .unwrap(),
        "clear",
    );
    let rows = catalog_rows(reg, t).await;
    assert!(rows[0]["hsn_sac"].is_null() && rows[0]["tax_category"].is_null());
    let mut version = out["row_version"].as_i64().unwrap();
    committed(
        up(
            "p14-4",
            item_spec(
                "WID-1",
                "Widget renamed",
                CatalogItemKind::Good,
                Some("847130"),
                Some("goods"),
            ),
        )
        .await
        .unwrap(),
        "restore",
    );
    version += 1;

    // Stock items to link to.
    exec(
        reg,
        t,
        &format!(
            "INSERT INTO chart_of_accounts(account_number, account_name, account_type) VALUES \
              ('1200','Inventory','ASSET'),('5000','Cost of goods sold','EXPENSE'),('5100','Stock adjustments','EXPENSE'); \
             INSERT INTO inv_items(item_id, entity_id, sku, name, base_uom, stock_policy, inventory_account_id, cogs_account_id, adjustment_account_id, created_command_id) \
              SELECT v.id::uuid, '{entity}', v.sku, v.name, 'EA', 'NON_NEGATIVE', \
                     (SELECT id FROM chart_of_accounts WHERE account_number = '1200'), \
                     (SELECT id FROM chart_of_accounts WHERE account_number = '5000'), \
                     (SELECT id FROM chart_of_accounts WHERE account_number = '5100'), \
                     'cccccccc-0000-0000-0000-000000000001' \
              FROM (VALUES ('aaaaaaaa-1111-0000-0000-000000000001','WID-1','Widget stock'), \
                           ('aaaaaaaa-1111-0000-0000-000000000002','OTHER-1','Other stock')) AS v(id, sku, name);"
        ),
    )
    .await;
    let stock = uuid::Uuid::parse_str("aaaaaaaa-1111-0000-0000-000000000001").unwrap();
    let other = uuid::Uuid::parse_str("aaaaaaaa-1111-0000-0000-000000000002").unwrap();
    let link = |key: &str, inv: Option<uuid::Uuid>, v: i64| {
        let key = key.to_string();
        async move {
            md::link_catalog_stock(
                reg,
                &t.ctx,
                &key,
                CatalogLinkSpec {
                    catalog_item_id: item_id,
                    inv_item_id: inv,
                    expected_version: v,
                },
            )
            .await
        }
    };
    assert!(
        refused(&link("p14-l1", Some(other), version).await),
        "a stock item with another SKU is refused"
    );
    assert!(
        refused(&link("p14-l2", Some(stock), version + 7).await),
        "a stale version is refused"
    );
    assert!(
        refused(&link("p14-l3", Some(uuid::Uuid::new_v4()), version).await),
        "an unknown stock item is refused"
    );
    // A service cannot be tracked in stock.
    let svc = committed(
        up(
            "p14-svc",
            item_spec(
                "SVC-1",
                "Consulting",
                CatalogItemKind::Service,
                Some("998314"),
                Some("services"),
            ),
        )
        .await
        .unwrap(),
        "service",
    );
    let svc_id: uuid::Uuid = svc["catalog_item_id"].as_str().unwrap().parse().unwrap();
    assert!(refused(
        &md::link_catalog_stock(
            reg,
            &t.ctx,
            "p14-l4",
            CatalogLinkSpec {
                catalog_item_id: svc_id,
                inv_item_id: Some(stock),
                expected_version: svc["row_version"].as_i64().unwrap()
            },
        )
        .await
    ));

    let out = committed(
        link("p14-link", Some(stock), version).await.unwrap(),
        "link",
    );
    assert_eq!(out["inv_item_id"], stock.to_string());
    let rows = catalog_rows(reg, t).await;
    let widget = rows.iter().find(|r| r["sku"] == "WID-1").unwrap();
    assert_eq!(widget["inv_item_id"], stock.to_string());
    assert_eq!(widget["stock_name"], "Widget stock");
    // A stock item belongs to at most one catalog item, even past the command checks.
    let direct = reg.dedicated_tenant_pool_connection().await.unwrap();
    let tx = direct.begin().await.unwrap();
    tx.execute_unprepared(&format!(
        "SET LOCAL search_path TO \"{}\", public",
        t.schema
    ))
    .await
    .unwrap();
    let dup = tx
        .execute_unprepared(&format!(
            "UPDATE catalog_items SET inv_item_id = '{stock}' WHERE sku = 'SVC-1'"
        ))
        .await;
    assert!(
        dup.is_err(),
        "the database refuses a second catalog item for one stock item"
    );
    tx.rollback().await.ok();
    // The reverse link shows on the stock list.
    let stock_rows = read(
        reg,
        t,
        "list_items",
        vec![
            text(&entity.to_string()),
            Value::String(None),
            Value::String(None),
            Value::String(None),
            Value::String(None),
            Value::BigInt(Some(50)),
        ],
    )
    .await;
    let s = stock_rows.iter().find(|r| r["sku"] == "WID-1").unwrap();
    assert_eq!(s["catalog_item_id"], item_id.to_string());
    assert!(
        stock_rows.iter().find(|r| r["sku"] == "OTHER-1").unwrap()["catalog_item_id"].is_null()
    );

    // Unlink.
    let out = committed(
        link("p14-unlink", None, version + 1).await.unwrap(),
        "unlink",
    );
    assert!(out["inv_item_id"].is_null());
}

pub async fn p15_editing_an_item_never_rewrites_a_document_line(reg: &DbRegistry, t: &Tenant) {
    let entity = t.ctx.entity_id();
    let out = committed(
        md::upsert_catalog_item(
            reg,
            &t.ctx,
            "p15-item",
            item_spec(
                "LINE-1",
                "Line item",
                CatalogItemKind::Good,
                Some("8471"),
                Some("goods"),
            ),
        )
        .await
        .unwrap(),
        "item",
    );
    let item_id = out["catalog_item_id"].as_str().unwrap().to_string();
    let (party, _) = make_party(reg, t, "p15-party", spec("Line Customer")).await;
    exec(
        reg,
        t,
        &format!(
            "INSERT INTO commercial_headers_v2(header_id, entity_id, document_kind, status, party_id, temporary_ref, currency, created_command_id, created_by_kind, created_by_id) \
              VALUES ('eeeeeeee-0000-0000-0000-0000000000c1','{entity}','INVOICE','DRAFT','{party}','DRAFT-P15','INR','cccccccc-0000-0000-0000-000000000002','USER','dddddddd-0000-0000-0000-000000000001'); \
             INSERT INTO commercial_lines_v2(line_id, header_id, entity_id, ordinal, description, catalog_item_id, uom_code, quantity, unit_price, extended, tax_base, net_amount, tax_amount, gross_amount) \
              VALUES ('eeeeeeee-0000-0000-0000-0000000000d1','eeeeeeee-0000-0000-0000-0000000000c1','{entity}',1,'Line item as typed','{item_id}',NULL,2,100,200,200,200,36,236);"
        ),
    )
    .await;
    let fingerprint = "SELECT md5(l::text) AS v FROM commercial_lines_v2 l WHERE line_id = 'eeeeeeee-0000-0000-0000-0000000000d1'";
    let before = text_of(reg, t, fingerprint).await;
    // Change everything about the item.
    committed(
        md::upsert_catalog_item(
            reg,
            &t.ctx,
            "p15-edit",
            item_spec(
                "LINE-1",
                "Renamed completely",
                CatalogItemKind::Good,
                Some("998314"),
                Some("services"),
            ),
        )
        .await
        .unwrap(),
        "edit",
    );
    assert_eq!(
        text_of(reg, t, fingerprint).await,
        before,
        "the line is byte-identical after the item changed"
    );
    assert_eq!(
        text_of(reg, t, "SELECT catalog_item_id::text AS v FROM commercial_lines_v2 WHERE line_id = 'eeeeeeee-0000-0000-0000-0000000000d1'").await,
        item_id,
        "the line still names its item"
    );
    assert_eq!(
        text_of(reg, t, "SELECT description AS v FROM commercial_lines_v2 WHERE line_id = 'eeeeeeee-0000-0000-0000-0000000000d1'").await,
        "Line item as typed"
    );
}
