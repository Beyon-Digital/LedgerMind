//! The firm routes over HTTP (`/api/v2/firm/*`, `apps/core/src/firms/http.rs`):
//! who is refused before anything is read, what a person outside a firm is
//! told, and one firm's life from creation to the client ending it. A child
//! module of `accounting_firms_db.rs`: it uses that file's scratch database.
//!
//! The firm routes act as the signed-in person, verified by the canonical
//! issuer, so the database test starts the synthetic loopback issuer the
//! Docker suite uses (`scripts/ledger-studio-issuer.cjs`, Node). Without Node
//! it prints a notice and passes, like the database tests without a host.

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration as Wait;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use tower::ServiceExt;

use super::*;

/// Environment variables set for one test and put back when it ends.
struct Environment(Vec<(&'static str, Option<OsString>)>);

impl Environment {
    fn set(values: &[(&'static str, &str)]) -> Self {
        let saved = values
            .iter()
            .map(|(key, _)| (*key, std::env::var_os(key)))
            .collect();
        for (key, value) in values {
            std::env::set_var(key, value);
        }
        Self(saved)
    }
}

impl Drop for Environment {
    fn drop(&mut self) {
        for (key, value) in self.0.drain(..) {
            match value {
                Some(value) => std::env::set_var(key, value),
                None => std::env::remove_var(key),
            }
        }
    }
}

/// The synthetic loopback issuer: RS256 tokens and their JWKS, in memory.
struct Issuer {
    child: Child,
    port: u16,
    url: String,
    audience: String,
}

impl Issuer {
    fn start() -> Option<Self> {
        let script =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/ledger-studio-issuer.cjs");
        let mut child = Command::new("node")
            .arg(script)
            .args(["--port", "0"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let stdout = child.stdout.take().expect("issuer stdout");
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let result = BufReader::new(stdout).read_line(&mut line).map(|_| line);
            let _ = sender.send(result);
        });
        let line = receiver
            .recv_timeout(Wait::from_secs(15))
            .expect("issuer readiness deadline")
            .expect("read issuer readiness metadata");
        let ready: Value = serde_json::from_str(&line).expect("issuer readiness JSON");
        Some(Self {
            child,
            port: u16::try_from(ready["port"].as_u64().expect("issuer port")).unwrap(),
            url: ready["issuer"].as_str().expect("issuer URL").to_string(),
            audience: ready["audience"].as_str().expect("audience").to_string(),
        })
    }

    /// A token for `person`, as the canonical issuer signs it.
    fn token(&self, person: Uuid) -> String {
        let body = json!({ "sub": person }).to_string();
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).expect("connect issuer");
        stream
            .set_read_timeout(Some(Wait::from_secs(10)))
            .expect("timeout");
        write!(
            stream,
            "POST /__test__/token HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            self.port,
            body.len(),
            body,
        )
        .expect("request token");
        let mut response = String::new();
        stream.read_to_string(&mut response).expect("receive token");
        let (headers, body) = response.split_once("\r\n\r\n").expect("issuer response");
        assert!(
            headers.starts_with("HTTP/1.1 200 "),
            "issuer token request failed"
        );
        let body: Value = serde_json::from_str(body).expect("token JSON");
        body["access_token"]
            .as_str()
            .expect("access token")
            .to_string()
    }
}

impl Drop for Issuer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// One call: the status and the body (JSON, or `null` when there is none).
async fn call(
    router: &axum::Router,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    if let Some(token) = token {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let body = body.map_or_else(Body::empty, |value| Body::from(value.to_string()));
    let response = router
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .expect("responds");
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// Every firm route refuses a request with no credentials, before it looks at
/// anything: 401, the same for a firm that exists and one that does not.
#[tokio::test]
async fn firm_routes_refuse_a_request_without_credentials() {
    const FIRM: &str = "/api/v2/firm/firms/00000000-0000-0000-0000-000000000001";
    const OTHER: &str = "00000000-0000-0000-0000-000000000002";
    let routes: Vec<(&str, String, Option<Value>)> = vec![
        ("GET", "/api/v2/firm/firms".into(), None),
        (
            "POST",
            "/api/v2/firm/firms".into(),
            Some(json!({ "name": "Birch" })),
        ),
        ("GET", format!("{FIRM}/clients"), None),
        (
            "POST",
            format!("{FIRM}/clients"),
            Some(json!({ "tenant_id": OTHER })),
        ),
        ("DELETE", format!("{FIRM}/clients/{OTHER}"), None),
        (
            "PATCH",
            format!("{FIRM}/clients/{OTHER}"),
            Some(json!({ "highest_role": "DATA_ENTRY" })),
        ),
        ("GET", format!("{FIRM}/clients/{OTHER}/assignments"), None),
        (
            "PUT",
            format!("{FIRM}/clients/{OTHER}/assignments/{OTHER}"),
            Some(json!({ "role": "DATA_ENTRY" })),
        ),
        (
            "DELETE",
            format!("{FIRM}/clients/{OTHER}/assignments/{OTHER}"),
            None,
        ),
        ("GET", format!("{FIRM}/inbox"), None),
        ("GET", format!("{FIRM}/members"), None),
        (
            "PATCH",
            format!("{FIRM}/members/{OTHER}"),
            Some(json!({ "role": "MANAGER" })),
        ),
        ("DELETE", format!("{FIRM}/members/{OTHER}"), None),
        ("GET", format!("{FIRM}/links"), None),
        (
            "POST",
            format!("{FIRM}/links"),
            Some(json!({ "kind": "CLIENT" })),
        ),
        ("DELETE", format!("{FIRM}/links/{OTHER}"), None),
        (
            "POST",
            "/api/v2/firm/member-links/lmf_token/accept".into(),
            None,
        ),
        ("GET", "/api/v2/firm/client-links/lmf_token".into(), None),
        (
            "POST",
            "/api/v2/firm/client-links/lmf_token/accept".into(),
            Some(json!({ "tenant_id": OTHER, "highest_role": "DATA_ENTRY" })),
        ),
        (
            "GET",
            format!("/api/v2/firm/workspaces/{OTHER}/firms"),
            None,
        ),
    ];
    // The router reads the sign-in settings when it is built; the other test
    // here changes them.
    let _env = core_lib::tests_env_lock().await;
    let router = core_lib::app_router();
    for (method, path, body) in routes {
        let (status, answer) = call(&router, method, &path, None, body).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
        assert_eq!(
            answer["error"]["code"], "UNAUTHENTICATED",
            "{method} {path}"
        );
    }
}

/// One firm over HTTP: created, joined by link, attached by a client's owner,
/// a person put on the client, the inbox read, the attachment ended. Along the
/// way, a person outside the firm is told nothing (404, whether or not the
/// firm exists) and each link refusal has its own code.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_firm_lives_its_life_over_http() {
    let _env = core_lib::tests_env_lock().await;
    let Some(world) = World::create().await else {
        return;
    };
    let Some(issuer) = Issuer::start() else {
        eprintln!("accounting_firms_db: Node is not available, skipping the firm HTTP test");
        world.finish().await;
        return;
    };
    let jwks = format!("{}/.well-known/jwks.json", issuer.url);
    let _environment = Environment::set(&[
        (core_lib::auth::AUTH_SERVICE_ISSUER_ENV, &issuer.url),
        (core_lib::auth::AUTH_SERVICE_AUDIENCE_ENV, &issuer.audience),
        (core_lib::auth::AUTH_SERVICE_JWKS_ENV, &jwks),
    ]);
    let router = core_lib::app_router_with(Some(world.registry.clone()));

    let owner = Uuid::new_v4();
    let tenant = world.workspace(owner, "Aster Studio").await;
    let (partner, staff, stranger) = (
        world.person().await,
        world.person().await,
        world.person().await,
    );
    let (as_owner, as_partner, as_staff, as_stranger) = (
        issuer.token(owner),
        issuer.token(partner),
        issuer.token(staff),
        issuer.token(stranger),
    );
    let get = |path: String, token: &str| {
        let (router, token) = (router.clone(), token.to_string());
        async move { call(&router, "GET", &path, Some(&token), None).await }
    };
    let send = |method: &'static str, path: String, token: &str, body: Option<Value>| {
        let (router, token) = (router.clone(), token.to_string());
        async move { call(&router, method, &path, Some(&token), body).await }
    };
    let refused = |answer: &(StatusCode, Value), status: StatusCode, code: &str| {
        assert_eq!(answer.0, status, "{}", answer.1);
        assert_eq!(answer.1["error"]["code"], code, "{}", answer.1);
        assert!(answer.1["error"]["message"].is_string(), "{}", answer.1);
    };

    // A garbage token is not a person.
    refused(
        &get("/api/v2/firm/firms".into(), "not-a-token").await,
        StatusCode::UNAUTHORIZED,
        "UNAUTHENTICATED",
    );

    // Create a firm; its creator is its partner and it has no clients yet.
    let (status, firm) = send(
        "POST",
        "/api/v2/firm/firms".into(),
        &as_partner,
        Some(json!({ "name": "  Birch & Co  " })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{firm}");
    assert_eq!(firm["name"], "Birch & Co");
    assert_eq!(firm["firm_role"], "PARTNER");
    let firm_id = firm["id"].as_str().expect("firm id").to_string();
    let base = format!("/api/v2/firm/firms/{firm_id}");
    let (status, mine) = get("/api/v2/firm/firms".into(), &as_partner).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        mine,
        json!({ "firms": [{ "id": firm_id, "name": "Birch & Co", "firm_role": "PARTNER", "clients": 0 }] })
    );
    refused(
        &send(
            "POST",
            "/api/v2/firm/firms".into(),
            &as_partner,
            Some(json!({ "name": "   " })),
        )
        .await,
        StatusCode::BAD_REQUEST,
        "BAD_USER_INPUT",
    );

    // Someone outside the firm is in none, and learns nothing about this one:
    // every read answers what an unknown firm answers.
    assert_eq!(
        get("/api/v2/firm/firms".into(), &as_stranger).await,
        (StatusCode::OK, json!({ "firms": [] }))
    );
    let unknown = format!("/api/v2/firm/firms/{}", Uuid::new_v4());
    for read in ["clients", "members", "links", "inbox"] {
        let real = get(format!("{base}/{read}"), &as_stranger).await;
        refused(&real, StatusCode::NOT_FOUND, "NOT_FOUND");
        assert_eq!(
            real,
            get(format!("{unknown}/{read}"), &as_stranger).await,
            "{read}"
        );
    }
    refused(
        &send(
            "POST",
            format!("{base}/links"),
            &as_stranger,
            Some(json!({ "kind": "CLIENT" })),
        )
        .await,
        StatusCode::NOT_FOUND,
        "NOT_FOUND",
    );

    // A member link: its token is answered once and never listed.
    let (status, made) = send(
        "POST",
        format!("{base}/links"),
        &as_partner,
        Some(json!({ "kind": "MEMBER", "firm_role": "STAFF", "note": "Asha" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let member_token = made["token"].as_str().expect("token").to_string();
    assert!(member_token.starts_with("lmf_"));
    let (status, open) = get(format!("{base}/links"), &as_partner).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(open, json!({ "links": [made["link"]] }));
    let link = open["links"][0].as_object().expect("a link");
    let mut fields: Vec<&str> = link.keys().map(String::as_str).collect();
    fields.sort_unstable();
    assert_eq!(
        fields,
        [
            "created_at",
            "expires_at",
            "firm_role",
            "id",
            "kind",
            "note"
        ],
        "a listed link is these fields and no token"
    );
    assert!(!open.to_string().contains(&member_token));
    refused(
        &send(
            "POST",
            format!("{base}/links"),
            &as_partner,
            Some(json!({ "kind": "MEMBER" })),
        )
        .await,
        StatusCode::BAD_REQUEST,
        "BAD_USER_INPUT",
    );

    // Joining spends the link: a second person is told it is dead.
    let (status, joined) = send(
        "POST",
        format!("/api/v2/firm/member-links/{member_token}/accept"),
        &as_staff,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{joined}");
    assert_eq!(
        joined,
        json!({ "id": firm_id, "name": "Birch & Co", "firm_role": "STAFF" })
    );
    refused(
        &send(
            "POST",
            format!("/api/v2/firm/member-links/{member_token}/accept"),
            &as_stranger,
            None,
        )
        .await,
        StatusCode::FORBIDDEN,
        "FIRM_LINK_NOT_USABLE",
    );
    assert_eq!(
        get(format!("{base}/links"), &as_partner).await.1,
        json!({ "links": [] }),
        "a used link is no longer open"
    );
    // Staff are in the firm but may not see or make links.
    refused(
        &get(format!("{base}/links"), &as_staff).await,
        StatusCode::FORBIDDEN,
        "FORBIDDEN",
    );
    let (status, members) = get(format!("{base}/members"), &as_staff).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(members["members"].as_array().map(Vec::len), Some(2));

    // A client link, used where a person joins a firm, is the wrong kind; so
    // is a member link where a workspace attaches a firm. Neither is spent.
    let (_, made) = send(
        "POST",
        format!("{base}/links"),
        &as_partner,
        Some(json!({ "kind": "CLIENT" })),
    )
    .await;
    let client_token = made["token"].as_str().expect("token").to_string();
    let (_, made) = send(
        "POST",
        format!("{base}/links"),
        &as_partner,
        Some(json!({ "kind": "MEMBER", "firm_role": "MANAGER" })),
    )
    .await;
    let spare_member_token = made["token"].as_str().expect("token").to_string();
    refused(
        &send(
            "POST",
            format!("/api/v2/firm/member-links/{client_token}/accept"),
            &as_stranger,
            None,
        )
        .await,
        StatusCode::FORBIDDEN,
        "FIRM_LINK_WRONG_KIND",
    );
    let attach = json!({ "tenant_id": tenant, "highest_role": "CA_PARTNER" });
    refused(
        &get(
            format!("/api/v2/firm/client-links/{spare_member_token}"),
            &as_owner,
        )
        .await,
        StatusCode::FORBIDDEN,
        "FIRM_LINK_WRONG_KIND",
    );
    refused(
        &send(
            "POST",
            format!("/api/v2/firm/client-links/{spare_member_token}/accept"),
            &as_owner,
            Some(attach.clone()),
        )
        .await,
        StatusCode::FORBIDDEN,
        "FIRM_LINK_WRONG_KIND",
    );
    refused(
        &get("/api/v2/firm/client-links/lmf_unknown".into(), &as_owner).await,
        StatusCode::FORBIDDEN,
        "FIRM_LINK_NOT_USABLE",
    );

    // The link names its firm. Only the workspace's owner can attach it, and
    // a refusal leaves the link unspent.
    assert_eq!(
        get(
            format!("/api/v2/firm/client-links/{client_token}"),
            &as_owner
        )
        .await,
        (
            StatusCode::OK,
            json!({ "id": firm_id, "name": "Birch & Co" })
        )
    );
    refused(
        &send(
            "POST",
            format!("/api/v2/firm/client-links/{client_token}/accept"),
            &as_partner,
            Some(attach.clone()),
        )
        .await,
        StatusCode::FORBIDDEN,
        "NOT_WORKSPACE_OWNER",
    );
    let (status, attached) = send(
        "POST",
        format!("/api/v2/firm/client-links/{client_token}/accept"),
        &as_owner,
        Some(attach.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{attached}");
    assert_eq!(
        attached,
        json!({ "firm_id": firm_id, "tenant_id": tenant, "highest_role": "CA_PARTNER" })
    );
    refused(
        &send(
            "POST",
            format!("/api/v2/firm/client-links/{client_token}/accept"),
            &as_owner,
            Some(attach),
        )
        .await,
        StatusCode::FORBIDDEN,
        "FIRM_LINK_NOT_USABLE",
    );

    // The partner sees the client; staff see none until they are put on it,
    // and the count of clients on the firm list follows what each can see.
    let (status, clients) = get(format!("{base}/clients"), &as_partner).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(clients["clients"].as_array().map(Vec::len), Some(1));
    assert_eq!(clients["clients"][0]["tenant_id"], tenant.to_string());
    assert_eq!(clients["clients"][0]["name"], "Aster Studio");
    assert_eq!(clients["clients"][0]["summary"], Value::Null);
    let seen_clients = |answer: (StatusCode, Value)| answer.1["firms"][0]["clients"].clone();
    assert_eq!(
        seen_clients(get("/api/v2/firm/firms".into(), &as_partner).await),
        1
    );
    assert_eq!(
        seen_clients(get("/api/v2/firm/firms".into(), &as_staff).await),
        0
    );
    assert_eq!(
        get(format!("{base}/clients"), &as_staff).await.1,
        json!({ "clients": [] })
    );
    let assignment = format!("{base}/clients/{tenant}/assignments/{staff}");
    refused(
        &send(
            "PUT",
            assignment.clone(),
            &as_partner,
            Some(json!({ "role": "FINANCE_MANAGER" })),
        )
        .await,
        StatusCode::FORBIDDEN,
        "FORBIDDEN",
    );
    assert_eq!(
        send(
            "PUT",
            assignment,
            &as_partner,
            Some(json!({ "role": "CA_PARTNER" }))
        )
        .await,
        (StatusCode::NO_CONTENT, Value::Null)
    );
    assert_eq!(
        seen_clients(get("/api/v2/firm/firms".into(), &as_staff).await),
        1
    );

    // The inbox: staff read the client they are on, the partner (on no
    // client) reads nothing, and a bad page is refused as bad input.
    let entity = world.context(owner, tenant).await.entity_id();
    let item = Uuid::new_v4();
    world
        .seed(
            tenant,
            &format!(
                "DELETE FROM approvals; DELETE FROM work_items; DELETE FROM ai_suggestions; \
                 INSERT INTO work_items (work_item_id, entity_id, item_type, title_key, \
                 dedupe_key, status) VALUES ('{item}', '{entity}', 'test', 'test.look_at_this', \
                 '{item}', 'OPEN')"
            ),
        )
        .await;
    let (status, inbox) = get(format!("{base}/inbox"), &as_staff).await;
    assert_eq!(status, StatusCode::OK, "{inbox}");
    assert_eq!(inbox["count"], 1);
    assert_eq!(inbox["next_cursor"], Value::Null);
    assert_eq!(inbox["items"][0]["key"], format!("work_item:{item}"));
    assert_eq!(
        inbox["items"][0]["workspace"],
        json!({ "tenant_id": tenant, "name": "Aster Studio" })
    );
    assert_eq!(
        get(format!("{base}/inbox"), &as_partner).await,
        (
            StatusCode::OK,
            json!({ "items": [], "next_cursor": null, "count": 0 })
        )
    );
    for bad in ["limit=0", "limit=101", "limit=many", "cursor=not-a-cursor"] {
        refused(
            &get(format!("{base}/inbox?{bad}"), &as_staff).await,
            StatusCode::BAD_REQUEST,
            "BAD_USER_INPUT",
        );
    }

    // The workspace's owner sees the firm on their workspace and ends it; the
    // firm's people are off the client at once.
    let (status, firms_here) =
        get(format!("/api/v2/firm/workspaces/{tenant}/firms"), &as_owner).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(firms_here["firms"][0]["firm_id"], firm_id);
    assert_eq!(firms_here["firms"][0]["people"], 1);
    refused(
        &get(
            format!("/api/v2/firm/workspaces/{tenant}/firms"),
            &as_partner,
        )
        .await,
        StatusCode::FORBIDDEN,
        "FORBIDDEN",
    );
    assert_eq!(
        send(
            "DELETE",
            format!("{base}/clients/{tenant}"),
            &as_owner,
            None
        )
        .await,
        (StatusCode::NO_CONTENT, Value::Null)
    );
    assert_eq!(
        get(format!("{base}/inbox"), &as_staff).await.1,
        json!({ "items": [], "next_cursor": null, "count": 0 })
    );
    assert_eq!(
        get(format!("{base}/clients"), &as_partner).await.1,
        json!({ "clients": [] })
    );
    drop(router);
    world.finish().await;
}

/// Someone an operator has deactivated is refused where no workspace is named,
/// with a token that is still good: firms, templates, new workspaces, invites.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_deactivated_person_is_refused_where_no_workspace_is_named() {
    let _env = core_lib::tests_env_lock().await;
    let Some(world) = World::create().await else {
        return;
    };
    let Some(issuer) = Issuer::start() else {
        eprintln!("accounting_firms_db: Node is not available, skipping the firm HTTP test");
        world.finish().await;
        return;
    };
    let jwks = format!("{}/.well-known/jwks.json", issuer.url);
    let _environment = Environment::set(&[
        (core_lib::auth::AUTH_SERVICE_ISSUER_ENV, &issuer.url),
        (core_lib::auth::AUTH_SERVICE_AUDIENCE_ENV, &issuer.audience),
        (core_lib::auth::AUTH_SERVICE_JWKS_ENV, &jwks),
    ]);
    let router = core_lib::app_router_with(Some(world.registry.clone()));
    let partner = world.person().await;
    let token = issuer.token(partner);
    let firms = "/api/v2/firm/firms";
    let (status, firm) = call(
        &router,
        "POST",
        firms,
        Some(&token),
        Some(json!({ "name": "Birch" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{firm}");
    let firm = firm["id"].as_str().unwrap().to_string();

    world
        .registry
        .catalog
        .execute_unprepared(&format!(
            "UPDATE global_catalog.users SET is_active = FALSE WHERE id = '{partner}'"
        ))
        .await
        .expect("deactivate");
    let workspace = json!({ "name": "Next", "preferences": { "base_currency": "INR",
        "country": "IN", "fiscal_year_start_month": 4, "business_type": "service" } });
    for (method, path, body) in [
        ("GET", firms.to_string(), None),
        ("POST", firms.to_string(), Some(json!({ "name": "Elm" }))),
        ("GET", format!("{firms}/{firm}/clients"), None),
        ("GET", format!("{firms}/{firm}/templates"), None),
        ("POST", "/auth/workspaces".to_string(), Some(workspace)),
        ("POST", "/auth/invitations/lmi_any/accept".to_string(), None),
        ("GET", "/api/v2/finance/identity/entities".to_string(), None),
    ] {
        let (status, answer) = call(&router, method, &path, Some(&token), body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}: {answer}");
        assert_eq!(answer["error"]["code"], "FORBIDDEN", "{method} {path}");
    }
    world.finish().await;
}
