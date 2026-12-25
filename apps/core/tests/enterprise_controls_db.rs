//! Enterprise controls through the mounted routes and the worker's own steps
//! (spec `.kiro/specs/enterprise-controls`): custom roles and a firm's ceiling,
//! the duty report, API keys, exports and webhooks.
//!
//! Runs against any reachable Postgres, like `onboarding_db.rs`:
//!
//! ```text
//! LEDGERMIND_TEST_PG_HOST=127.0.0.1 LEDGERMIND_TEST_PG_PORT=55461 \
//! LEDGERMIND_TEST_PG_USER=postgres LEDGERMIND_TEST_PG_PASSWORD=postgres \
//! cargo test --test enterprise_controls_db
//! ```
//!
//! With the host unset every test prints a notice and passes.

#[path = "support/onboarding_world.rs"]
mod world;

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use core_lib::enterprise::{exports, webhooks};
use core_lib::finance::authorization::{resolve_rest, RequestSelection, ResolvedExecutionContext};
use core_lib::firms::{self, LinkKind};
use core_lib::media::MediaBackend;
use core_lib::workspaces::{members, schema_name, OWNER_SCOPES};
use serde_json::{json, Value};
use uuid::Uuid;
use world::{id, token_for, world, World};

/// Any 32 bytes, base64: seals the workspace's data key.
const KEY: &str = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=";

async fn call(world: &World, token: &str, method: &str, path: &str, body: Value) -> (u16, Value) {
    let payload = if body.is_null() {
        Body::empty()
    } else {
        Body::from(body.to_string())
    };
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(payload)
        .unwrap();
    let (status, body) = world.request(request).await;
    (status.as_u16(), body)
}

async fn done(world: &World, method: &str, path: &str, body: Value) -> Value {
    let (status, answer) = call(world, &world.token, method, path, body).await;
    assert!(
        (200..300).contains(&status),
        "{method} {path}: {status} {answer}"
    );
    answer["data"].clone()
}

async fn context(world: &World, person: Uuid) -> ResolvedExecutionContext {
    let ctx = core_lib::auth::TenantContext {
        user_id: person.to_string(),
        tenant_id: world.tenant.to_string(),
        schema_name: schema_name(world.tenant),
        scopes: OWNER_SCOPES.iter().map(|s| s.to_string()).collect(),
    };
    resolve_rest(&world.registry, &ctx, &RequestSelection::default())
        .await
        .expect("a member")
}

/// Put `person` in the workspace with a built-in role; their membership.
async fn join(world: &World, person: Uuid, role: &str) -> Uuid {
    let scopes: Vec<String> = members::default_scopes(role);
    let list = scopes
        .iter()
        .map(|s| format!("'{s}'"))
        .collect::<Vec<_>>()
        .join(",");
    let membership = Uuid::new_v4();
    world
        .exec(&format!(
            "INSERT INTO global_catalog.tenant_assignments \
               (user_id, tenant_id, assigned_role, granted_scopes) \
             VALUES ('{person}', '{}', '{role}', ARRAY[{list}]); \
             INSERT INTO global_catalog.entity_memberships \
               (id, entity_id, user_id, role, granted_scopes, tenant_assignment_id) \
             SELECT '{membership}', '{}', '{person}', '{role}', ARRAY[{list}], id \
               FROM global_catalog.tenant_assignments WHERE user_id = '{person}'",
            world.tenant, world.entity
        ))
        .await;
    membership
}

#[tokio::test]
async fn a_custom_role_is_decided_where_every_role_is() {
    let Some(world) = world("IN", "service").await else {
        return;
    };
    let roles = "/api/v2/workspace/roles";
    let clerk = json!({"name": "Bill clerk", "description": "Enters bills",
                       "capabilities": ["party:read", "bill:draft"]});

    // What may not be chosen.
    for (role, code) in [
        (
            json!({"name": "A", "capabilities": ["organization:manage"]}),
            "CAPABILITY_NOT_GRANTABLE",
        ),
        (
            json!({"name": "A", "capabilities": ["everything"]}),
            "INVALID_REQUEST",
        ),
        (json!({"name": "A", "capabilities": []}), "INVALID_REQUEST"),
        (
            json!({"name": "data_entry", "capabilities": ["party:read"]}),
            "INVALID_REQUEST",
        ),
    ] {
        let (status, body) = call(&world, &world.token, "POST", roles, role).await;
        assert!((400..500).contains(&status), "{body}");
        assert_eq!(body["error"]["code"], code);
    }

    let made = done(&world, "POST", roles, clerk.clone()).await["role"].clone();
    let role = id(&made["id"]);
    let (status, _) = call(&world, &world.token, "POST", roles, clerk.clone()).await;
    assert_eq!(status, 409, "the name is taken");

    // Given to somebody, it is exactly what the resolver answers.
    let person = world.person().await;
    let membership = join(&world, person, "EXTERNAL_AUDITOR").await;
    let change = format!("/api/v2/finance/identity/members/{membership}/role");
    done(
        &world,
        "POST",
        &change,
        json!({"expected_version": 1, "custom_role_id": role}),
    )
    .await;
    let ctx = context(&world, person).await;
    assert_eq!(
        (ctx.role(), ctx.capabilities()),
        (
            "CUSTOM",
            &["party:read".to_string(), "bill:draft".to_string()][..]
        )
    );
    let token = token_for(person, world.tenant);
    assert_eq!(call(&world, &token, "GET", roles, Value::Null).await.0, 403);

    // A change reaches them with their next request.
    let wider = json!({"expected_version": 1, "role": {"name": "Bill clerk",
        "capabilities": ["party:read", "bill:draft", "bill:approve", "entity:manage"]}});
    let changed = done(&world, "POST", &format!("{roles}/{role}"), wider.clone()).await;
    assert_eq!(
        (&changed["people"], &changed["role"]["version"]),
        (&json!(1), &json!(2))
    );
    assert_eq!(
        call(
            &world,
            &world.token,
            "POST",
            &format!("{roles}/{role}"),
            wider
        )
        .await
        .0,
        409
    );
    let ctx = context(&world, person).await;
    assert!(ctx.has_capability("bill:approve") && ctx.has_capability("entity:manage"));
    // Managing people, keys and exports stays the owner's, whatever they hold.
    for path in [
        "/api/v2/finance/identity/members",
        "/api/v2/workspace/api-keys",
        "/api/v2/workspace/exports",
        "/api/v2/workspace/webhooks",
    ] {
        assert_eq!(
            call(&world, &token, "GET", path, Value::Null).await.0,
            403,
            "{path}"
        );
    }

    // The report names them, in words, and not the clerk's old self.
    let report = done(
        &world,
        "GET",
        "/api/v2/workspace/duty-conflicts",
        Value::Null,
    )
    .await;
    let named = report["people"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["user_id"] == json!(person))
        .expect("the clerk is named");
    assert_eq!(named["role_name"], "Bill clerk");
    assert_eq!(named["conflicts"][0]["code"], "create_and_approve_bill");
    assert_eq!(named["conflicts"].as_array().unwrap().len(), 1);

    // Held, it stays; let go, it can be archived.
    let archive = format!("{roles}/{role}/archive");
    let version = json!({"expected_version": 2});
    assert_eq!(
        call(&world, &world.token, "POST", &archive, version.clone())
            .await
            .0,
        409
    );
    done(
        &world,
        "POST",
        &change,
        json!({"expected_version": 3, "role": "DATA_ENTRY"}),
    )
    .await;
    done(&world, "POST", &archive, version).await;
    let log = world
        .sql("SELECT action FROM global_catalog.membership_audit ORDER BY id")
        .await;
    let actions: Vec<&str> = log.iter().map(|r| r["action"].as_str().unwrap()).collect();
    assert_eq!(
        actions,
        [
            "ROLE_CREATED",
            "MEMBER_ROLE_CHANGED",
            "ROLE_CHANGED",
            "MEMBER_ROLE_CHANGED",
            "ROLE_ARCHIVED"
        ]
    );
    world.finish().await;
}

#[tokio::test]
async fn a_firms_ceiling_holds_for_custom_roles() {
    let Some(world) = world("IN", "service").await else {
        return;
    };
    let reg = &world.registry;
    let (partner, staff) = (world.person().await, world.person().await);
    let firm = firms::create_firm(reg, partner, "https://issuer.test", "Rao & Co")
        .await
        .expect("firm");
    let firm = id(&firm["id"]);
    let link = firms::create_link(
        reg,
        firm,
        partner,
        LinkKind::Member { firm_role: "STAFF" },
        None,
        None,
    )
    .await
    .expect("member link");
    firms::join_firm(reg, staff, "https://issuer.test", &link.token)
        .await
        .expect("join");
    let link = firms::create_link(reg, firm, partner, LinkKind::Client, None, None)
        .await
        .expect("client link");
    firms::attach_with_link(reg, world.owner, world.tenant, &link.token, "DATA_ENTRY")
        .await
        .expect("attach");

    let roles = "/api/v2/workspace/roles";
    let new = |name: &str, caps: Value| json!({"name": name, "capabilities": caps});
    let within = done(
        &world,
        "POST",
        roles,
        new("Drafts", json!(["bill:draft", "party:read"])),
    )
    .await;
    let above = done(
        &world,
        "POST",
        roles,
        new("Checks", json!(["bill:approve", "party:read"])),
    )
    .await;
    let (within, above) = (id(&within["role"]["id"]), id(&above["role"]["id"]));
    // Tax work is a scope with no capability: it counts against the ceiling too.
    let tax = json!({"name": "Tax work", "capabilities": ["bill:draft", "party:read"],
                     "extra_scopes": ["tax:write"]});
    let tax = done(&world, "POST", roles, tax).await;
    let tax = id(&tax["role"]["id"]);

    let offered = firms::custom_roles(reg, partner, firm, world.tenant)
        .await
        .unwrap();
    assert_eq!(offered.len(), 1);
    assert_eq!(offered[0]["name"], "Drafts");
    assert!(
        firms::assign_custom(reg, partner, firm, world.tenant, staff, above)
            .await
            .is_err()
    );
    assert!(
        firms::assign_custom(reg, partner, firm, world.tenant, staff, tax)
            .await
            .is_err()
    );
    firms::assign_custom(reg, partner, firm, world.tenant, staff, within)
        .await
        .expect("within the ceiling");
    assert_eq!(context(&world, staff).await.role(), "CUSTOM");

    // Nor may the owner lift one of the firm's people above it by hand: the
    // ceiling is what the owner raises.
    let held = members::list_members(reg, world.tenant, world.entity, world.owner)
        .await
        .unwrap()
        .into_iter()
        .find(|m| m["user_id"] == json!(staff))
        .expect("the member");
    let version = i32::try_from(held["version"].as_i64().unwrap()).unwrap();
    let scopes: Vec<String> = OWNER_SCOPES.iter().map(|s| s.to_string()).collect();
    for (role, extra) in [
        ("COMPANY_OWNER", None),
        ("FINANCE_MANAGER", None),
        (
            "DATA_ENTRY",
            Some(vec!["ledger:read".into(), "tax:write".into()]),
        ),
    ] {
        let raised = members::change_role(
            reg,
            world.tenant,
            world.entity,
            world.owner,
            &scopes,
            id(&held["membership_id"]),
            version,
            role,
            extra,
        )
        .await;
        assert!(raised.is_err(), "{role} is above the ceiling");
    }

    // The role cannot grow past the ceiling while the firm's people hold it.
    let grow = json!({"expected_version": 1, "role": new("Drafts", json!(["bill:draft", "bill:approve"]))});
    let (status, body) = call(
        &world,
        &world.token,
        "POST",
        &format!("{roles}/{within}"),
        grow,
    )
    .await;
    assert_eq!(status, 409, "{body}");
    let grow = json!({"expected_version": 1, "role": {"name": "Drafts",
        "capabilities": ["bill:draft", "party:read"], "extra_scopes": ["copilot:write"]}});
    let path = format!("{roles}/{within}");
    let (status, body) = call(&world, &world.token, "POST", &path, grow).await;
    assert_eq!(status, 409, "{body}");
    // A lower ceiling takes the role away from whoever no longer fits.
    let lowered = firms::set_highest_role(reg, world.owner, firm, world.tenant, "EXTERNAL_AUDITOR")
        .await
        .expect("lower");
    assert_eq!(lowered, 1);
    assert_eq!(context(&world, staff).await.role(), "EXTERNAL_AUDITOR");
    world.finish().await;
}

#[tokio::test]
async fn an_api_key_works_within_its_list_and_never_as_a_person() {
    let Some(mut world) = world("IN", "service").await else {
        return;
    };
    let keys = "/api/v2/workspace/api-keys";
    for refused in [
        "payment:release",
        "payment:approve",
        "bill:approve",
        "policy:manage",
    ] {
        let (status, body) = call(
            &world,
            &world.token,
            "POST",
            keys,
            json!({"name": "Shop", "capabilities": [refused]}),
        )
        .await;
        assert_eq!(
            (status, body["error"]["code"].as_str()),
            (403, Some("CAPABILITY_NOT_GRANTABLE"))
        );
    }
    let made = done(
        &world,
        "POST",
        keys,
        json!({"name": "Shop", "expires_in_days": 30,
        "capabilities": ["party:read", "party:write"]}),
    )
    .await;
    let key = made["key"].as_str().unwrap().to_string();
    assert!(
        key.starts_with("lmk_") && key.starts_with(made["api_key"]["prefix"].as_str().unwrap())
    );
    let stored = world
        .sql("SELECT to_jsonb(k)::text AS row FROM global_catalog.api_keys k")
        .await;
    assert!(
        !stored[0]["row"].as_str().unwrap().contains(&key),
        "only a hash is kept"
    );

    let owner = std::mem::replace(&mut world.token, key.clone());
    let party = world.party("Made by the shop", "CUSTOMER").await;
    let receipt = world
        .sql(
            "SELECT principal_kind, principal_id::text AS id FROM command_receipts \
              WHERE operation = 'commercial.party.create'",
        )
        .await;
    assert_eq!(
        receipt[0],
        json!({"principal_kind": "SERVICE_PRINCIPAL", "id": made["api_key"]["id"]})
    );

    // Outside its list, needing a person, or naming no capability.
    let entry = json!({"book_id": world.book, "accounting_date": world::today(),
        "description": "Not the shop's to post", "lines": [
            {"account_number": "1000", "debit": "5.0000", "credit": "0.0000"},
            {"account_number": "3000", "debit": "0.0000", "credit": "5.0000"}]});
    assert!(world
        .refused("journal.post", entry)
        .await
        .contains("journal:post"));
    for operation in [
        "payments.release",
        "payments.run.export",
        "workflow.approval.decide",
        "journal.reverse",
    ] {
        assert_eq!(
            world.refused(operation, json!({})).await,
            "person_required",
            "{operation}"
        );
    }
    // Not a person anywhere else.
    for path in [
        keys,
        "/api/v2/finance/identity/members",
        "/api/v2/finance/capabilities",
    ] {
        assert_eq!(
            call(&world, &key, "GET", path, Value::Null).await.0,
            403,
            "{path}"
        );
    }
    assert_eq!(
        call(&world, &key, "GET", "/api/v2/ai-activity", Value::Null)
            .await
            .0,
        401
    );
    // Another workspace by name.
    let elsewhere = Request::builder()
        .method("POST")
        .uri("/api/v2/finance/commands/commercial.party.create")
        .header("authorization", format!("Bearer {key}"))
        .header("x-tenant-id", Uuid::new_v4().to_string())
        .body(Body::from(
            json!({"idempotency_key": "k", "payload": {}}).to_string(),
        ))
        .unwrap();
    assert_eq!(world.request(elsewhere).await.0, StatusCode::FORBIDDEN);

    world.token = owner;
    let listed = done(&world, "GET", keys, Value::Null).await;
    assert!(listed["items"][0]["last_used_at"].is_string());
    let key_id = made["api_key"]["id"].as_str().unwrap();
    done(
        &world,
        "POST",
        &format!("{keys}/{key_id}/revoke"),
        Value::Null,
    )
    .await;
    world.token = key;
    let (status, _) = world.submit("commercial.party.create", json!({})).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let _ = party;
    world.finish().await;
}

/// Every file of an archive, read by its local headers.
fn unzip(bytes: &[u8]) -> Vec<(String, String)> {
    let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let (mut at, mut files) = (0, Vec::new());
    while u32_at(at) == 0x0403_4B50 {
        let (size, name) = (u32_at(at + 18) as usize, bytes[at + 26] as usize);
        let start = at + 30 + name;
        files.push((
            String::from_utf8(bytes[at + 30..start].to_vec()).unwrap(),
            String::from_utf8_lossy(&bytes[start..start + size]).into_owned(),
        ));
        at = start + size;
    }
    files
}

#[tokio::test]
async fn a_workspace_is_exported_whole_and_without_secrets() {
    let Some(world) = world("IN", "service").await else {
        return;
    };
    let folder = std::env::temp_dir().join(format!("lm-export-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&folder).unwrap();
    let media = Arc::new(MediaBackend::Local {
        root: folder.clone(),
    });
    let ctx = context(&world, world.owner).await;
    world.party("Quoted \"Name\", Ltd", "CUSTOMER").await;
    world.party("=1+1", "CUSTOMER").await;
    world.journal("1000", "3000", "750.0000").await;
    // Two documents: one is there, one has lost its file.
    let (kept, lost) = (Uuid::from_u128(1), Uuid::from_u128(2));
    media
        .put("doc/one", "text/plain", b"the receipt")
        .await
        .unwrap();
    for (document, key) in [(kept, "doc/one"), (lost, "doc/two")] {
        world.exec(&format!(
            "INSERT INTO media_objects (id, bucket, object_key, content_type, size_bytes, \
                                        checksum_sha256, original_filename) \
             VALUES ('{document}', 'media', '{key}', 'text/plain', 11, repeat('0', 64), 'receipt one.txt')"
        )).await;
    }

    let made = exports::request(
        &world.registry,
        &ctx,
        world.owner,
        exports::Kind::Workspace,
        None,
        None,
    )
    .await
    .expect("asked");
    let again = exports::request(
        &world.registry,
        &ctx,
        world.owner,
        exports::Kind::Workspace,
        None,
        None,
    )
    .await;
    assert!(again.is_err(), "one at a time");
    let export = id(&made["id"]);
    let mut steps = 0;
    while exports::step(&world.registry, &ctx, &media)
        .await
        .expect("a step")
    {
        steps += 1;
        assert!(steps < 10, "it ends");
    }
    let listed = exports::list(&world.registry, &ctx).await.unwrap();
    assert_eq!(listed[0]["status"], "ready", "{listed:?}");
    let names: Vec<&str> = listed[0]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "books-1.zip",
            "books-2.zip",
            "documents-1.zip",
            "manifest.json"
        ]
    );

    let file =
        |name: &str| exports::download(&world.registry, &ctx, &media, export, name.to_string());
    let books = unzip(&file("books-1.zip").await.unwrap());
    let csv = |name: &str| {
        &books
            .iter()
            .find(|(n, _)| n == name)
            .unwrap_or_else(|| panic!("{name}"))
            .1
    };
    assert!(csv("data/parties.csv").contains("\"Quoted \"\"Name\"\", Ltd\""));
    let parties = csv("data/parties.csv");
    assert!(parties.contains("'=1+1") && !parties.contains(",=1+1"));
    assert!(csv("data/book_journal_lines.csv").contains("750.0000"));
    assert!(!books
        .iter()
        .any(|(n, _)| n.contains("secrets") || n.contains("webhook_endpoints")));
    let access = unzip(&file("books-2.zip").await.unwrap());
    assert!(access.iter().any(|(n, _)| n == "data/access_log.csv"));
    let documents = unzip(&file("documents-1.zip").await.unwrap());
    assert_eq!(
        documents,
        [(
            format!("documents/{kept}-receipt-one.txt"),
            "the receipt".to_string()
        )]
    );
    let manifest: Value = serde_json::from_slice(&file("manifest.json").await.unwrap()).unwrap();
    assert_eq!(manifest["contents"]["documents"], 1);
    assert!(manifest["format"].as_str().unwrap().contains("formula"));
    assert_eq!(
        manifest["contents"]["documents_left_out"][0]["id"],
        json!(lost)
    );
    assert!(file("../../secret").await.is_err());

    let log = world
        .sql(
            "SELECT operation, count(*) AS n FROM command_audit_events \
              WHERE operation LIKE 'workspace.export.%' GROUP BY 1 ORDER BY 1",
        )
        .await;
    assert_eq!(
        log,
        [
            json!({"operation": "workspace.export.download", "n": 4}),
            json!({"operation": "workspace.export.request", "n": 1}),
        ]
    );

    // A week later the files are gone.
    world
        .exec("UPDATE workspace_exports SET expires_at = now() - interval '1 second'")
        .await;
    exports::step(&world.registry, &ctx, &media).await.unwrap();
    assert_eq!(
        exports::list(&world.registry, &ctx).await.unwrap()[0]["status"],
        "expired"
    );
    assert!(media
        .get(
            &format!("exports/{}/{export}/manifest.json", world.tenant),
            1 << 20
        )
        .await
        .unwrap()
        .is_none());

    // The audit log alone, of a day with nothing in it.
    let day = chrono::NaiveDate::from_ymd_opt(2001, 1, 1);
    let made = exports::request(
        &world.registry,
        &ctx,
        world.owner,
        exports::Kind::Audit,
        day,
        day,
    )
    .await
    .unwrap();
    while exports::step(&world.registry, &ctx, &media).await.unwrap() {}
    let audit = exports::download(
        &world.registry,
        &ctx,
        &media,
        id(&made["id"]),
        "audit-1.zip".into(),
    )
    .await
    .unwrap();
    let audit = unzip(&audit);
    assert_eq!(audit[0].0, "data/command_audit_events.csv");
    assert_eq!(audit[0].1.lines().count(), 1, "the header only");

    let _ = std::fs::remove_dir_all(&folder);
    world.finish().await;
}

type Sent = (String, Vec<(&'static str, String)>, String);

/// Records what would be sent, and answers what it is told to.
struct Recorder {
    sent: Mutex<Vec<Sent>>,
    answer: Mutex<Result<u16, &'static str>>,
}

impl webhooks::Sender for Recorder {
    fn send<'a>(
        &'a self,
        url: &'a str,
        headers: Vec<(&'static str, String)>,
        body: String,
    ) -> Pin<Box<dyn Future<Output = Result<u16, &'static str>> + Send + 'a>> {
        self.sent
            .lock()
            .unwrap()
            .push((url.to_string(), headers, body));
        let answer = *self.answer.lock().unwrap();
        Box::pin(async move { answer })
    }
}

/// An address that takes its time.
struct Slow;

impl webhooks::Sender for Slow {
    fn send<'a>(
        &'a self,
        _url: &'a str,
        _headers: Vec<(&'static str, String)>,
        _body: String,
    ) -> Pin<Box<dyn Future<Output = Result<u16, &'static str>> + Send + 'a>> {
        Box::pin(async {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            Ok(200)
        })
    }
}

#[tokio::test]
async fn a_slow_address_holds_up_neither_the_pass_nor_its_neighbours() {
    let Some(world) = world("IN", "service").await else {
        return;
    };
    std::env::set_var("ADMIN_SECRETS_KEY", KEY);
    let ctx = context(&world, world.owner).await;
    let hooks = "/api/v2/workspace/webhooks";
    for host in ["1.1.1.1", "8.8.8.8"] {
        let url = format!("https://{host}/hook");
        done(
            &world,
            "POST",
            hooks,
            json!({"url": url, "events": ["party.created"]}),
        )
        .await;
    }
    assert!(!webhooks::has_work(&world.registry, &ctx).await.unwrap());
    // Eight events each: an address gets at most five of one batch.
    for n in 0..8 {
        world.party(&format!("Party {n}"), "CUSTOMER").await;
    }
    assert!(webhooks::has_work(&world.registry, &ctx).await.unwrap());
    let courier = webhooks::Courier::new(world.registry.clone(), Arc::new(Slow));
    let started = std::time::Instant::now();
    assert!(courier.dispatch(&ctx));
    assert!(
        !courier.dispatch(&ctx),
        "one batch of a workspace at a time"
    );
    assert!(
        started.elapsed() < std::time::Duration::from_secs(1),
        "the pass goes on"
    );
    courier.drain(std::time::Duration::from_secs(10)).await;
    let sent = world
        .sql(
            "SELECT endpoint_id, count(*) AS n FROM webhook_deliveries \
              WHERE state = 'DELIVERED' GROUP BY 1",
        )
        .await;
    assert_eq!(sent.len(), 2);
    assert!(sent.iter().all(|row| row["n"] == 5), "{sent:?}");
    assert!(courier.dispatch(&ctx), "and the rest next time");
    courier.drain(std::time::Duration::from_secs(10)).await;
    assert!(!webhooks::has_work(&world.registry, &ctx).await.unwrap());
    world.finish().await;
}

#[tokio::test]
async fn webhooks_are_queued_signed_retried_and_given_up() {
    let Some(world) = world("IN", "service").await else {
        return;
    };
    std::env::set_var("ADMIN_SECRETS_KEY", KEY);
    let ctx = context(&world, world.owner).await;
    let hooks = "/api/v2/workspace/webhooks";
    for url in [
        "http://example.com/x",
        "https://127.0.0.1/x",
        "https://localhost/x",
        "https://10.0.0.8/x",
        "https://169.254.169.254/latest",
        "https://example.com:8443/x",
    ] {
        let (status, body) = call(
            &world,
            &world.token,
            "POST",
            hooks,
            json!({"url": url, "events": ["journal.posted"]}),
        )
        .await;
        assert_eq!(status, 400, "{url}: {body}");
    }
    // A public address by number, so the test asks no name server.
    let made = done(
        &world,
        "POST",
        hooks,
        json!({"url": "https://1.1.1.1/hook", "events": ["journal.posted"]}),
    )
    .await;
    let (hook, secret) = (
        id(&made["webhook"]["id"]),
        made["secret"].as_str().unwrap().to_string(),
    );
    let kept = world
        .sql("SELECT encode(secret_sealed, 'escape') AS s FROM webhook_endpoints")
        .await;
    assert!(!kept[0]["s"].as_str().unwrap().contains(&secret));

    // Only what was asked for, and only when it succeeded.
    world.party("Nobody asked", "CUSTOMER").await;
    world.journal("1000", "3000", "750.0000").await;
    let (_, _) = world
        .submit("journal.post", json!({"book_id": world.book}))
        .await;
    let recorder = Recorder {
        sent: Mutex::default(),
        answer: Mutex::new(Ok(503)),
    };
    assert_eq!(
        webhooks::deliver_due(&world.registry, &ctx, &recorder)
            .await
            .unwrap(),
        (1, 0)
    );
    let (url, headers, body) = recorder.sent.lock().unwrap()[0].clone();
    assert_eq!(url, "https://1.1.1.1/hook");
    assert!(!body.contains("750"), "no amounts: {body}");
    let event: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        (&event["event"], &event["workspace_id"]),
        (&json!("journal.posted"), &json!(world.tenant))
    );
    let header = |name: &str| headers.iter().find(|(n, _)| *n == name).unwrap().1.clone();
    let signed = header("ledgermind-signature");
    let at: i64 = signed[2..].split(',').next().unwrap().parse().unwrap();
    assert_eq!(signed, webhooks::signature(&secret, at, &body));
    assert_eq!(json!(header("ledgermind-delivery")), event["id"]);

    // It waits, then is tried again, eight times in all.
    assert_eq!(
        webhooks::deliver_due(&world.registry, &ctx, &recorder)
            .await
            .unwrap(),
        (0, 0)
    );
    for _ in 0..7 {
        world
            .exec("UPDATE webhook_deliveries SET next_attempt_at = now()")
            .await;
        webhooks::deliver_due(&world.registry, &ctx, &recorder)
            .await
            .unwrap();
    }
    let dead = done(
        &world,
        "GET",
        "/api/v2/workspace/webhook-deliveries?state=dead",
        Value::Null,
    )
    .await;
    assert_eq!(
        (
            &dead["items"][0]["attempts"],
            &dead["items"][0]["last_status"]
        ),
        (&json!(8), &json!(503))
    );
    let delivery = dead["items"][0]["id"].as_str().unwrap().to_string();
    let one = format!("/api/v2/workspace/webhook-deliveries/{delivery}");
    assert_eq!(
        done(&world, "GET", &one, Value::Null).await["log"]
            .as_array()
            .unwrap()
            .len(),
        8
    );

    // Sent again by the owner, it carries the same id.
    *recorder.answer.lock().unwrap() = Ok(204);
    done(&world, "POST", &format!("{one}/resend"), Value::Null).await;
    assert_eq!(
        webhooks::deliver_due(&world.registry, &ctx, &recorder)
            .await
            .unwrap(),
        (1, 1)
    );
    let last: Value =
        serde_json::from_str(&recorder.sent.lock().unwrap().last().unwrap().2).unwrap();
    assert_eq!(last["id"], event["id"]);
    assert_eq!(
        done(&world, "GET", &one, Value::Null).await["state"],
        "delivered"
    );

    // Paused, nothing is queued; removed, the secret is gone.
    let at = format!("{hooks}/{hook}");
    done(
        &world,
        "POST",
        &at,
        json!({"expected_version": 1, "paused": true}),
    )
    .await;
    world.journal("1000", "3000", "10.0000").await;
    assert_eq!(
        world
            .sql("SELECT 1 AS one FROM webhook_deliveries")
            .await
            .len(),
        1
    );
    done(
        &world,
        "POST",
        &at,
        json!({"expected_version": 2, "paused": false}),
    )
    .await;
    done(&world, "POST", &format!("{at}/test"), Value::Null).await;
    done(&world, "POST", &format!("{at}/remove"), Value::Null).await;
    assert_eq!(
        webhooks::deliver_due(&world.registry, &ctx, &recorder)
            .await
            .unwrap(),
        (0, 0)
    );
    let left = world
        .sql("SELECT status, secret_sealed IS NULL AS erased FROM webhook_endpoints")
        .await;
    assert_eq!(left, [json!({"status": "REMOVED", "erased": true})]);
    world.finish().await;
}
