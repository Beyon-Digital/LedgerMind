//! Database-backed proofs for what a customer receives (spec
//! `.kiro/specs/suite-docs-email-reports/`): frozen facts, PDFs, statements,
//! links, email, preferences and reminders.
//!
//! Runs against any reachable Postgres, like `bank_rules_db.rs`:
//!
//! ```text
//! LEDGERMIND_TEST_PG_HOST=localhost LEDGERMIND_TEST_PG_USER=postgres \
//! CARGO_INCREMENTAL=0 cargo test --test documents_out_db
//! ```
//!
//! With the host unset every test prints a notice and passes.

#[path = "support/documents_out_world.rs"]
mod support;

use sea_orm::ConnectionTrait;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use core_lib::finance::authorization::{
    resolve_worker, RequestSelection, ResolvedExecutionContext,
};
use core_lib::finance::context::AccountingDate;
use core_lib::finance::documents_out::dunning;
use core_lib::finance::documents_out::links::Signer;
use core_lib::finance::identity;
use core_lib::finance::integrations::document_delivery::{
    deliver_once, DeliveryAdapter, OutboundMessage, SendReceipt,
};
use core_lib::finance::jobs::types::{ClaimSpec, Failure, FailureClass, RunReport};
use core_lib::finance::projects::{service as projects, RecurringScanSpec};
use core_lib::workspaces::OWNER_SCOPES;
use proptest::prelude::*;
use serde_json::{json, Value};
use support::*;
use uuid::Uuid;
// ---------------------------------------------------------------------------
// sender profile, facts, PDF and statements (S3, S4)
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_sender_profile_keeps_its_history() {
    let Some(w) = world().await else { return };
    configure_mail();
    let empty = w.read(&w.a, "commercial/get_sender_profile").await;
    assert_eq!(
        (&empty["revision"], &empty["profile"]),
        (&json!(0), &Value::Null)
    );

    let mut first = profile();
    // A 1x1 PNG.
    first["logo_base64"] = json!(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="
    );
    first["expected_revision"] = json!(0);
    let saved = w.run(&w.a, "commercial.sender_profile.save", first).await;
    assert_eq!(saved["revision"], 1);
    let receipts = w
        .sql(&w.a, "SELECT result::text AS r FROM command_receipts WHERE operation = 'commercial.sender_profile.save'")
        .await;
    assert!(!receipts[0]["r"].as_str().unwrap().contains("iVBOR"));

    // Someone else's older copy never wins, and a new save keeps the logo.
    let stale = json!({"business_name": "Old", "expected_revision": 0});
    let refused = w
        .refused(&w.a, "commercial.sender_profile.save", stale)
        .await;
    assert!(refused.contains("VERSION_CONFLICT"), "{refused}");
    let second = json!({"business_name": "Aster & Co", "expected_revision": 1});
    w.run(&w.a, "commercial.sender_profile.save", second).await;
    let now = w.read(&w.a, "commercial/get_sender_profile").await;
    assert_eq!(now["profile"]["business_name"], "Aster & Co");
    assert_eq!(now["logo"]["mime"], "image/png");
    assert_eq!(
        w.sql(&w.a, "SELECT revision FROM sender_profile_revisions")
            .await
            .len(),
        2
    );
    for script in [
        "UPDATE sender_profile_revisions SET profile = '{}'",
        "DELETE FROM sender_profile_revisions",
        "TRUNCATE sender_profile_revisions",
        "UPDATE sender_logos SET mime_type = 'image/jpeg'",
    ] {
        let refused = w.try_exec(&w.a, script).await.unwrap_err();
        assert!(refused.contains("append_only_violation"), "{refused}");
    }

    // The other workspace sees nothing, and a reader cannot save.
    let other = w.read(&w.b, "commercial/get_sender_profile").await;
    assert_eq!(other["revision"], 0);
    let reader = w.member(&w.a, "EXTERNAL_AUDITOR").await;
    let (status, body) = w
        .command(
            &w.a,
            &reader,
            "commercial.sender_profile.save",
            "reader",
            json!({"business_name": "X", "expected_revision": 2}),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    w.finish().await;
}

/// Property 6: frozen presentation. Validates: Requirements 2.2, 2.3.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn property_6_facts_are_frozen_at_issue() {
    let Some(w) = world().await else { return };
    configure_mail();
    let inputs = (
        any::<[bool; 5]>(),
        prop_oneof![Just("INVOICE"), Just("QUOTE")],
    );
    check(
        inputs,
        async |([seller_address, gst, buyer_address, hsn, later], kind)| {
            let b = &w.a;
            let mut sender = profile();
            if !seller_address {
                for field in ["address_lines", "city", "state", "postal_code", "country"] {
                    sender[field] = Value::Null;
                }
            }
            if !gst {
                sender["tax_id"] = Value::Null;
            }
            w.save_profile(b, sender).await;
            let party = w
                .customer(b, &format!("Customer {}", w.next()), buyer_address)
                .await;
            let item = w.item(b, hsn.then_some("998391")).await;
            let draft = w
                .draft(
                    b,
                    kind,
                    party,
                    json!([{"catalog_item_id": item, "unit_price": "100.0050"}]),
                )
                .await;
            let mut wanted = Vec::new();
            wanted.extend((!buyer_address).then_some("buyer_address"));
            wanted.extend((gst && !hsn).then_some("hsn_sac"));
            // No customer GSTIN and no tax determination: nothing states a place.
            wanted.extend(gst.then_some("place_of_supply"));
            wanted.extend((!seller_address).then_some("seller_address"));
            wanted.extend((!gst).then_some("seller_tax_id"));
            let gaps = w
                .read(
                    b,
                    &format!("commercial/preview_presentation_gaps?header_id={}", draft.0),
                )
                .await;
            assert_eq!(gaps["missing"], json!(wanted));

            let header = w.issue(b, draft).await;
            let facts = w.facts(b, header).await;
            assert_eq!(facts["capture_kind"], "AT_ISSUE");
            assert_eq!(facts["facts"]["missing"], json!(wanted));
            if later {
                // As if it was issued before facts were recorded.
                w.exec(
                    b,
                    &format!(
                        "ALTER TABLE commercial_document_presentation DISABLE TRIGGER USER; \
                     DELETE FROM commercial_document_presentation WHERE header_id = '{header}'; \
                     ALTER TABLE commercial_document_presentation ENABLE TRIGGER USER;"
                    ),
                )
                .await;
                let path = format!("commercial/document_pdf?header_id={header}");
                let early = w.get(b, &b.token, &path).await;
                assert!(early
                    .json()
                    .to_string()
                    .contains("presentation_not_captured"));
                let op = "commercial.document.capture_presentation";
                w.run(b, op, json!({"header_id": header})).await;
            }
            let facts = w.facts(b, header).await;
            let path = format!("commercial/document_pdf?header_id={header}");
            let before = w.pdf(b, &path).await;

            // Everything a document was built from changes; the document does not.
            w.save_profile(b, json!({"business_name": "Renamed", "tax_id": "X1"}))
                .await;
            w.exec(
                b,
                &format!(
                "UPDATE parties SET display_name = 'Renamed {0}', row_version = row_version + 1 \
                 WHERE party_id = '{party}'; \
                 UPDATE party_addresses SET line1 = 'Elsewhere' WHERE party_id = '{party}'; \
                 INSERT INTO party_tax_identities (tax_identity_id, entity_id, party_id, \
                 jurisdiction, identity_type, identity_value) VALUES (uuid_generate_v4(), \
                 '{1}', '{party}', 'IN', 'GSTIN', '27AAAAA0000A1Z2'); \
                 UPDATE catalog_items SET hsn_sac = '9999' WHERE catalog_item_id = '{item}';",
                w.next(),
                b.entity
            ),
            )
            .await;
            let op = "commercial.document.capture_presentation";
            w.run(b, op, json!({"header_id": header})).await;
            let after = w.facts(b, header).await;
            assert_eq!(facts, after);
            assert_eq!(
                after["capture_kind"],
                if later {
                    "CAPTURED_AFTER_ISSUE"
                } else {
                    "AT_ISSUE"
                }
            );
            assert_eq!(before, w.pdf(b, &path).await);
        },
    );
    // Capturing never touched a snapshot.
    let odd = w
        .sql(
            &w.a,
            "SELECT h.header_id FROM commercial_headers_v2 h JOIN commercial_document_snapshots s \
             USING (header_id) WHERE h.snapshot_digest <> s.snapshot_digest",
        )
        .await;
    assert!(odd.is_empty());
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_document_is_only_shown_to_its_own_workspace() {
    let Some(w) = world().await else { return };
    configure_mail();
    w.save_profile(&w.a, profile()).await;
    let party = w.customer(&w.a, "Cedar Homes", true).await;
    let header = w.invoice(&w.a, party, "1180").await;
    let path = format!("commercial/document_pdf?header_id={header}");
    w.pdf(&w.a, &path).await;
    let other = w.get(&w.b, &w.b.token, &path).await;
    assert_eq!(other.status, StatusCode::NOT_FOUND);
    // A draft has no document yet.
    let (draft, _) = w.draft(&w.a, "INVOICE", party, json!([{}])).await;
    let path = format!("commercial/document_pdf?header_id={draft}");
    let refused = w.get(&w.a, &w.a.token, &path).await;
    assert!(refused.json().to_string().contains("document_not_issued"));
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_statement_is_frozen_when_it_is_prepared() {
    let Some(w) = world().await else { return };
    configure_mail();
    w.save_profile(&w.a, profile()).await;
    let party = w.customer(&w.a, "Cedar Homes", true).await;
    w.invoice(&w.a, party, "1180.0050").await;
    w.invoice(&w.a, party, "20").await;
    let payload = json!({"party_id": party, "from": today(), "to": today()});
    let first = w
        .run(&w.a, "receivables.statement.prepare", payload.clone())
        .await;
    let path = format!(
        "receivables/statement_pdf?statement_id={}",
        first["statement_id"].as_str().unwrap()
    );
    let before = w.pdf(&w.a, &path).await;
    let stored = w
        .sql(&w.a, "SELECT payload FROM customer_statements")
        .await
        .remove(0)["payload"]
        .clone();
    let section = &stored["statements"][0];
    assert_eq!(section["closing_balance"], "1200.0050");
    assert_eq!(section["lines"].as_array().unwrap().len(), 2);
    // No identifier of ours is kept in what a customer reads.
    assert!(!stored.to_string().contains(&party.to_string()));

    w.invoice(&w.a, party, "500").await;
    assert_eq!(before, w.pdf(&w.a, &path).await);
    let second = w.run(&w.a, "receivables.statement.prepare", payload).await;
    assert_ne!(first["statement_id"], second["statement_id"]);
    let listed = w
        .read(
            &w.a,
            &format!("receivables/list_statements?party_id={party}"),
        )
        .await;
    assert_eq!(listed["items"].as_array().unwrap().len(), 2);
    let other = w.get(&w.b, &w.b.token, &path).await;
    assert_eq!(other.status, StatusCode::NOT_FOUND);
    let stranger = json!({"party_id": party, "from": today(), "to": today()});
    let refused = w
        .refused(&w.b, "receivables.statement.prepare", stranger)
        .await;
    assert!(refused.contains("RESOURCE_NOT_FOUND"), "{refused}");
    w.finish().await;
}

// ---------------------------------------------------------------------------
// links and the customer page (S4b)
// ---------------------------------------------------------------------------

/// The bytes of a public answer that a customer could tell apart.
type Seen = (StatusCode, Vec<(String, String)>, Vec<u8>);

impl World {
    async fn public(&self, method: &str, token: &str, rest: &str) -> Answer {
        let request = Request::builder()
            .method(method)
            .uri(format!("/api/v2/public/documents/{token}{rest}"))
            .body(Body::empty())
            .unwrap();
        self.send(request).await
    }

    async fn seen(&self, method: &str, token: &str, rest: &str) -> Seen {
        let answer = self.public(method, token, rest).await;
        let mut headers: Vec<(String, String)> = answer
            .headers
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_str().unwrap().to_string()))
            .collect();
        headers.sort();
        (answer.status, headers, answer.bytes)
    }

    /// A new link for a document, and its token.
    async fn link(&self, books: &Books, header: Uuid) -> (Uuid, String) {
        let op = "commercial.document_link.create";
        let made = self.run(books, op, json!({"header_id": header})).await;
        let link = id(&made["link_id"]);
        let path = format!("commercial/list_document_links?header_id={header}");
        let listed = self.read(books, &path).await;
        let found = listed["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["link_id"] == made["link_id"])
            .expect("the link is listed")
            .clone();
        let url = found["url"].as_str().expect("a live link has an address");
        let token = url.strip_prefix("https://books.example/d/").expect(url);
        (link, token.to_string())
    }

    /// Change a row its trigger protects, as time or an older release would.
    async fn unguarded(&self, books: &Books, table: &str, script: &str) {
        self.exec(
            books,
            &format!(
                "ALTER TABLE {table} DISABLE TRIGGER USER; {script}; \
                 ALTER TABLE {table} ENABLE TRIGGER USER;"
            ),
        )
        .await;
    }

    async fn version(&self, books: &Books, header: Uuid) -> i64 {
        self.sql(
            books,
            &format!("SELECT row_version FROM commercial_headers_v2 WHERE header_id = '{header}'"),
        )
        .await[0]["row_version"]
            .as_i64()
            .unwrap()
    }

    async fn void(&self, books: &Books, header: Uuid) {
        let version = self.version(books, header).await;
        self.run(
            books,
            "commercial.document.void",
            json!({"header_id": header, "expected_version": version, "book_id": books.book,
                   "accounting_date": today(), "reason": "Sent by mistake"}),
        )
        .await;
    }

    async fn open_item(&self, books: &Books, header: Uuid) -> Uuid {
        let found = self
            .sql(
                books,
                &format!(
                    "SELECT open_item_id FROM ar_open_items WHERE origin_header_id = '{header}'"
                ),
            )
            .await;
        id(&found[0]["open_item_id"])
    }

    /// The customer pays an invoice, in full or in part.
    async fn pay(&self, books: &Books, party: Uuid, item: Uuid, amount: &str) {
        let bank = self
            .sql(
                books,
                "SELECT id FROM chart_of_accounts WHERE account_number = '1200'",
            )
            .await[0]["id"]
            .clone();
        self.run(
            books,
            "payments.receipt.record",
            json!({"source_ref": Uuid::new_v4().to_string(), "amount": amount, "currency": "INR",
                   "party_id": party, "book_id": books.book, "funding_account_id": bank,
                   "accounting_date": today(), "channel": "MANUAL", "evidence_id": null,
                   "provider_source": null, "beneficiary_id": null,
                   "targets": [{"open_item_id": item, "amount": amount}]}),
        )
        .await;
    }

    async fn dispute(&self, books: &Books, item: Uuid) {
        self.run(
            books,
            "receivables.open_item.dispute",
            json!({"open_item_id": item, "reason": "Wrong quantity", "due_at": null}),
        )
        .await;
    }

    async fn prefer(&self, books: &Books, party: Uuid, scope: &str, action: &str) -> Value {
        let payload =
            json!({"party_id": party, "scope": scope, "action": action, "reason": "They asked"});
        self.run(books, "commercial.party.email_preference.set", payload)
            .await
    }

    /// The worker as production runs it: enrolled as DATA_ENTRY.
    async fn worker(&self, books: &Books) -> ResolvedExecutionContext {
        let scopes: Vec<String> = OWNER_SCOPES.iter().map(|s| s.to_string()).collect();
        let principal = identity::register_service_principal(
            &self.registry,
            books.owner,
            books.entity,
            "Mail worker",
            &scopes,
            "store:documents-out-worker",
            None,
        )
        .await
        .expect("service principal");
        let selection = RequestSelection {
            entity_id: Some(books.entity),
            book_id: None,
            correlation_id: Some("documents-out-db".into()),
            causation_id: None,
        };
        let ctx = resolve_worker(&self.registry, principal.id, books.tenant, &selection)
            .await
            .expect("worker context");
        assert!(!ctx.has_capability("invoice:issue") && !ctx.has_capability("policy:manage"));
        ctx
    }

    async fn deliver(&self, ctx: &ResolvedExecutionContext, to: &Mailbox) -> RunReport {
        let spec = ClaimSpec {
            worker: "mail-1".into(),
            limit: 50,
            lease_ms: 60_000,
            max_inflight: 50,
        };
        deliver_once(&self.registry, ctx, to, &spec)
            .await
            .expect("a delivery pass")
    }

    async fn deliveries(&self, books: &Books, header: Uuid) -> Vec<Value> {
        let path = format!("integrations/list_document_deliveries?header_id={header}");
        self.read(books, &path).await["items"]
            .as_array()
            .unwrap()
            .clone()
    }

    async fn dispatch(&self, books: &Books, header: Uuid, purpose: Option<&str>) -> Value {
        self.run(
            books,
            "document_delivery.dispatch",
            send_payload(header, purpose),
        )
        .await
    }
}

fn send_payload(header: Uuid, purpose: Option<&str>) -> Value {
    json!({"header_id": header, "channel": "EMAIL", "recipient_channel_id": null,
           "locale": null, "purpose": purpose})
}

/// A gateway that keeps what it accepted, and answers a repeated key without
/// sending again.
#[derive(Default)]
struct Mailbox {
    sent: Mutex<Vec<OutboundMessage>>,
    /// Every message handed over, accepted or not.
    tried: Mutex<Vec<OutboundMessage>>,
    failures: Mutex<Vec<FailureClass>>,
}

impl Mailbox {
    fn failing(class: FailureClass) -> Self {
        let mailbox = Self::default();
        mailbox.failures.lock().unwrap().push(class);
        mailbox
    }

    fn take(&self) -> Vec<OutboundMessage> {
        std::mem::take(&mut *self.sent.lock().unwrap())
    }
}

impl DeliveryAdapter for Mailbox {
    fn send<'a>(
        &'a self,
        msg: &'a OutboundMessage,
    ) -> Pin<Box<dyn Future<Output = Result<SendReceipt, Failure>> + Send + 'a>> {
        Box::pin(async move {
            self.tried.lock().unwrap().push(msg.clone());
            if let Some(class) = self.failures.lock().unwrap().pop() {
                return Err(Failure {
                    class,
                    code: "DEPENDENCY_UNAVAILABLE".into(),
                    reason: "mail_gateway_refused".into(),
                });
            }
            let mut sent = self.sent.lock().unwrap();
            let duplicate = sent
                .iter()
                .any(|m| m.provider_message_key == msg.provider_message_key);
            if !duplicate {
                sent.push(msg.clone());
            }
            Ok(SendReceipt {
                provider_ref: Some("m-1".into()),
                deduplicated: duplicate,
                detail: None,
            })
        })
    }

    fn customer_facing(&self) -> bool {
        true
    }
}

/// The token in the first link of an email.
fn token_in(body: &str) -> String {
    let start = body.find("https://books.example/d/").expect("a link") + 24;
    body[start..start + 86].to_string()
}

#[derive(Debug, Clone, Copy)]
enum LinkState {
    Live,
    Expired,
    Revoked,
    Unknown,
    Forged,
    Voided,
    Suspended,
}

/// Suspend a workspace or open it again, as an operator does.
async fn set_status(w: &World, tenant: Uuid, status: &str) {
    w.registry
        .catalog
        .execute_unprepared(&format!(
            "UPDATE global_catalog.legal_entity_directory SET status = '{status}' \
             WHERE tenant_id = '{tenant}'"
        ))
        .await
        .expect("workspace status");
}

/// Property 28: one answer for every closed link.
/// Validates: Requirements 14.2, 14.3, 14.4.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn property_28_every_closed_link_looks_the_same() {
    let Some(w) = world().await else { return };
    configure_mail();
    let b = &w.a;
    w.save_profile(b, profile()).await;
    let party = w.customer(b, "Cedar Homes", true).await;
    let malformed = w.seen("GET", "nothing", "").await;
    assert_eq!(malformed.0, StatusCode::NOT_FOUND);
    for (name, value) in [
        ("cache-control", "no-store"),
        ("x-robots-tag", "noindex, nofollow"),
        ("referrer-policy", "no-referrer"),
        ("x-content-type-options", "nosniff"),
    ] {
        assert!(malformed.1.contains(&(name.into(), value.into())), "{name}");
    }
    let state = prop_oneof![
        Just(LinkState::Live),
        Just(LinkState::Expired),
        Just(LinkState::Revoked),
        Just(LinkState::Unknown),
        Just(LinkState::Forged),
        Just(LinkState::Voided),
        Just(LinkState::Suspended),
    ];
    check((state, 0usize..86), async |(state, at)| {
        let header = w.invoice(b, party, "1180").await;
        let (link, mut token) = w.link(b, header).await;
        match state {
            LinkState::Live => {}
            LinkState::Expired => {
                let script = format!(
                    "UPDATE document_links SET created_at = NOW() - INTERVAL '3 days', \
                     expires_at = NOW() - INTERVAL '1 second' WHERE link_id = '{link}'"
                );
                w.unguarded(b, "document_links", &script).await;
            }
            LinkState::Revoked => {
                let op = "commercial.document_link.revoke";
                w.run(b, op, json!({"link_id": link})).await;
                w.run(b, op, json!({"link_id": link})).await;
            }
            LinkState::Unknown => {
                let signer = Signer::from_env().unwrap();
                token = signer.token(&b.tenant, &Uuid::new_v4());
            }
            LinkState::Forged => {
                let other = if token.as_bytes()[at] == b'A' {
                    "B"
                } else {
                    "A"
                };
                token.replace_range(at..=at, other);
            }
            LinkState::Voided => w.void(b, header).await,
            LinkState::Suspended => set_status(&w, b.tenant, "SUSPENDED").await,
        }
        if !matches!(state, LinkState::Live) {
            for (method, rest) in [("GET", ""), ("GET", "/pdf"), ("POST", "/stop-reminders")] {
                let seen = w.seen(method, &token, rest).await;
                assert_eq!(seen, malformed, "{state:?} {method} {rest}");
            }
            if matches!(state, LinkState::Suspended) {
                // Open again, the same link opens again.
                set_status(&w, b.tenant, "ACTIVE").await;
                let page = w.public("GET", &token, "").await;
                assert_eq!(page.status, StatusCode::OK, "{}", page.json());
            }
            return;
        }
        let page = w.public("GET", &token, "").await;
        assert_eq!(page.status, StatusCode::OK, "{}", page.json());
        assert_eq!(page.headers["cache-control"], "no-store");
        assert_eq!(page.headers["x-robots-tag"], "noindex, nofollow");
        let text = page.json().to_string();
        for hidden in [header, link, party, b.entity, b.book, b.tenant, b.owner] {
            assert!(!text.contains(&hidden.to_string()), "{hidden} in {text}");
        }
        let staff = format!("commercial/document_pdf?header_id={header}");
        let file = w.public("GET", &token, "/pdf").await;
        assert_eq!(file.headers["cache-control"], "no-store");
        assert_eq!(file.bytes, w.pdf(b, &staff).await);
    });
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_link_shows_what_is_owed_until_it_is_paid() {
    let Some(w) = world().await else { return };
    configure_mail();
    let b = &w.a;
    w.save_profile(b, profile()).await;
    let party = w.customer(b, "Cedar Homes", true).await;
    let header = w.invoice(b, party, "1180.0050").await;
    let (link, token) = w.link(b, header).await;

    // The address is nowhere in the workspace's own records.
    let kept = w
        .sql(b, "SELECT r::text AS t FROM command_receipts r UNION ALL SELECT l::text FROM document_links l")
        .await;
    assert!(kept
        .iter()
        .all(|r| !r["t"].as_str().unwrap().contains(&token)));

    let page = w.public("GET", &token, "").await.json()["data"].clone();
    assert_eq!(page["document"]["total"], "1,180.01");
    assert_eq!(page["document"]["exact_total"], "1180.0050");
    assert_eq!(page["document"]["bank"], Value::Null);
    let payment = &page["payment"];
    assert_eq!(payment["amount_due"], "1,180.01");
    assert_eq!(payment["bank"]["account_number"], "001234567890");
    let upi = payment["upi_payload"].as_str().unwrap();
    assert!(upi.starts_with("upi://pay?pa=aster@okhdfcbank&pn=Aster%20Studio&am=1180.01&cu=INR"));

    let item = w.open_item(b, header).await;
    w.pay(b, party, item, "1180.0050").await;
    let page = w.public("GET", &token, "").await.json()["data"].clone();
    assert_eq!(page["payment"]["state"], "SETTLED");
    assert!(!page.to_string().contains("001234567890"));

    // Opened twice within a minute is one view.
    let views = format!("SELECT kind FROM document_link_views WHERE link_id = '{link}'");
    assert_eq!(w.sql(b, &views).await, vec![json!({"kind": "PAGE"})]);
    for script in [
        "DELETE FROM document_links",
        "UPDATE document_link_views SET kind = 'PDF'",
    ] {
        let refused = w.try_exec(b, script).await.unwrap_err();
        assert!(refused.contains("append_only_violation"), "{refused}");
    }

    // A quote asks for no money, and a stranger cannot make or see links.
    let draft = w.draft(b, "QUOTE", party, json!([{}])).await;
    let quote = w.issue(b, draft).await;
    let (_, token) = w.link(b, quote).await;
    let page = w.public("GET", &token, "").await.json()["data"].clone();
    assert_eq!(
        (&page["payment"], &page["reminders"]),
        (&Value::Null, &Value::Null)
    );
    let op = "commercial.document_link.create";
    let refused = w.refused(&w.b, op, json!({"header_id": header})).await;
    assert!(refused.contains("RESOURCE_NOT_FOUND"), "{refused}");
    let days = json!({"header_id": header, "expires_in_days": 366});
    assert!(w
        .refused(b, op, days)
        .await
        .contains("link_days_out_of_range"));

    // A statement can be shared the same way.
    let payload = json!({"party_id": party, "from": today(), "to": today()});
    let statement = w.run(b, "receivables.statement.prepare", payload).await;
    let made = json!({"statement_id": statement["statement_id"]});
    w.run(b, op, made).await;
    let path = format!(
        "commercial/list_document_links?statement_id={}",
        statement["statement_id"].as_str().unwrap()
    );
    let url = w.read(b, &path).await["items"][0]["url"].clone();
    let token = token_in(url.as_str().unwrap());
    let page = w.public("GET", &token, "").await.json()["data"].clone();
    assert_eq!(page["document"]["kind"], "STATEMENT");
    let file = w.public("GET", &token, "/pdf").await;
    assert!(file.bytes.starts_with(b"%PDF-"));
    w.finish().await;
}

// ---------------------------------------------------------------------------
// email (S5)
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_document_is_emailed_once_with_a_link_that_opens() {
    let Some(w) = world().await else { return };
    configure_mail();
    let b = &w.a;
    w.save_profile(b, profile()).await;
    let worker = w.worker(b).await;
    let party = w.customer(b, "Cedar <Homes>", true).await;
    let header = w.invoice(b, party, "1180").await;
    let first = w.dispatch(b, header, None).await;
    let again = w.dispatch(b, header, None).await;
    assert_eq!(first["intent_id"], again["intent_id"]);
    assert_eq!(again["deduplicated"], true);

    // A gateway that fails and then accepts gets the same bytes both times.
    let mailbox = Mailbox::failing(FailureClass::Retryable);
    assert_eq!(w.deliver(&worker, &mailbox).await.retried, 1);
    w.exec(b, "UPDATE jobs SET due_at = NOW() WHERE state = 'QUEUED'")
        .await;
    assert_eq!(w.deliver(&worker, &mailbox).await.completed, 1);
    let tried = mailbox.tried.lock().unwrap().clone();
    assert_eq!(tried.len(), 2);
    assert_eq!(tried[0].body, tried[1].body);
    let sent = mailbox.take();
    assert_eq!(sent.len(), 1);
    let mail = &sent[0];
    assert!(mail.recipient_address.ends_with("@example.test"));
    assert!(mail.subject.contains("from Aster Studio"));
    assert!(mail.body.contains("Hello Cedar &lt;Homes&gt;,"));
    assert!(mail.body.contains("INR 1,180.00"));
    assert!(!mail.body.contains("{{") && !mail.body.contains(&party.to_string()));
    let token = token_in(&mail.body);
    assert_eq!(w.public("GET", &token, "").await.status, StatusCode::OK);

    // The workspace never holds the address it sent.
    let kept = w
        .sql(b, "SELECT m::text AS t FROM delivery_messages m UNION ALL SELECT i::text FROM delivery_intents i UNION ALL SELECT j::text FROM jobs j")
        .await;
    assert!(kept
        .iter()
        .all(|r| !r["t"].as_str().unwrap().contains(&token)));

    let history = w.deliveries(b, header).await;
    assert_eq!(history.len(), 1);
    assert_eq!(history[0]["status"], "DELIVERED");
    assert_eq!(history[0]["purpose"], "DOCUMENT");
    assert_eq!(
        (&history[0]["attempt_count"], &history[0]["link_views"]),
        (&json!(2), &json!(1))
    );

    // Sending again is a choice, and a cancelled document is never sent.
    w.dispatch(b, header, Some("RESEND-1")).await;
    assert_eq!(w.deliver(&worker, &mailbox).await.completed, 1);
    w.dispatch(b, header, Some("RESEND-2")).await;
    w.void(b, header).await;
    assert_eq!(w.deliver(&worker, &mailbox).await.dead_lettered, 1);
    assert_eq!(mailbox.take().len(), 1);
    let refused = w
        .refused(b, "document_delivery.dispatch", send_payload(header, None))
        .await;
    assert!(refused.contains("document_not_issued"), "{refused}");
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_older_queued_email_waits_for_a_person() {
    let Some(w) = world().await else { return };
    configure_mail();
    let b = &w.a;
    let worker = w.worker(b).await;
    let party = w.customer(b, "Cedar Homes", true).await;
    let header = w.invoice(b, party, "100").await;
    let intent = id(&w.dispatch(b, header, None).await["intent_id"]);
    // As if it was queued before emails were pinned.
    let script = format!("DELETE FROM delivery_messages WHERE intent_id = '{intent}'");
    w.unguarded(b, "delivery_messages", &script).await;
    let mailbox = Mailbox::default();
    assert_eq!(w.deliver(&worker, &mailbox).await.dead_lettered, 1);
    let history = w.deliveries(b, header).await;
    assert_eq!(history[0]["reason"], "content_not_pinned");
    assert_eq!(history[0]["needs_decision"], true);
    assert!(mailbox.tried.lock().unwrap().is_empty());

    let payload = json!({"intent_id": intent});
    w.run(b, "document_delivery.requeue", payload).await;
    assert_eq!(w.deliver(&worker, &mailbox).await.completed, 1);
    assert_eq!(mailbox.take().len(), 1);
    w.finish().await;
}

// ---------------------------------------------------------------------------
// preferences and manual reminders (S6)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
enum Move {
    /// Merge one customer into another.
    Merge(usize, usize),
    /// `(customer, all email rather than reminders, opt out rather than in)`.
    Say(usize, bool, bool),
}

/// Property 9: opt-out scope. Validates: Requirements 3.1, 3.2, 3.3.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn property_9_an_opt_out_covers_the_family_until_it_is_undone() {
    let Some(w) = world().await else { return };
    let b = &w.a;
    let moves = prop_oneof![
        1 => (0usize..4, 0usize..4).prop_map(|(a, b)| Move::Merge(a, b)),
        3 => (0usize..4, any::<bool>(), any::<bool>())
            .prop_map(|(p, all, out)| Move::Say(p, all, out)),
    ];
    check(proptest::collection::vec(moves, 1..8), async |moves| {
        let mut parties = Vec::new();
        for _ in 0..4 {
            parties.push(
                w.customer(b, &format!("Customer {}", w.next()), false)
                    .await,
            );
        }
        // Who each was merged into, and what was said: (survivor then, all, out).
        let mut into: [Option<usize>; 4] = [None; 4];
        let mut said: Vec<(usize, bool, bool)> = Vec::new();
        let root = |into: &[Option<usize>; 4], mut p: usize| {
            while let Some(next) = into[p] {
                p = next;
            }
            p
        };
        for m in moves {
            match m {
                Move::Merge(from, to) => {
                    let (from, to) = (root(&into, from), root(&into, to));
                    if from == to {
                        continue;
                    }
                    into[from] = Some(to);
                    w.exec(
                        b,
                        &format!(
                            "INSERT INTO party_aliases (alias_party_id, target_party_id, \
                             entity_id, merged_command_id, merged_by_kind, merged_by_id) \
                             VALUES ('{}', '{}', '{}', uuid_generate_v4(), 'USER', '{}')",
                            parties[from], parties[to], b.entity, b.owner
                        ),
                    )
                    .await;
                }
                Move::Say(p, all, out) => {
                    let scope = if all { "ALL" } else { "REMINDERS" };
                    let action = if out { "OPT_OUT" } else { "OPT_IN" };
                    w.prefer(b, parties[p], scope, action).await;
                    said.push((root(&into, p), all, out));
                }
            }
        }
        for (p, party) in parties.iter().enumerate() {
            let survivor = root(&into, p);
            let blocked = |all: bool| {
                (0..4).filter(|m| root(&into, *m) == survivor).any(|m| {
                    let last = said.iter().rposition(|(q, a, _)| *q == m && *a == all);
                    last.is_some_and(|at| {
                        let undone = said[at + 1..]
                            .iter()
                            .any(|(q, a, out)| *q == survivor && *a == all && !out);
                        said[at].2 && !undone
                    })
                })
            };
            let path = format!("commercial/get_email_preferences?party_id={party}");
            let read = w.read(b, &path).await;
            assert_eq!(read["all_blocked"], blocked(true), "{said:?} {into:?}");
            assert_eq!(read["reminders_blocked"], blocked(true) || blocked(false));
        }
    });
    let refused = w
        .try_exec(b, "UPDATE party_email_preferences SET action = 'OPT_IN'")
        .await
        .unwrap_err();
    assert!(refused.contains("append_only_violation"), "{refused}");
    w.finish().await;
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Since {
    Nothing,
    NoReminders,
    NoEmail,
    AskedAgain,
    Paid,
    PartlyPaid,
    Disputed,
}

/// Property 24: send-time withdrawal. Validates: Requirements 1.5, 3.2.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn property_24_what_changed_since_it_was_queued_decides() {
    let Some(w) = world().await else { return };
    configure_mail();
    let b = &w.a;
    let worker = w.worker(b).await;
    let since = prop_oneof![
        Just(Since::Nothing),
        Just(Since::NoReminders),
        Just(Since::NoEmail),
        Just(Since::AskedAgain),
        Just(Since::Paid),
        Just(Since::PartlyPaid),
        Just(Since::Disputed),
    ];
    let inputs = (any::<bool>(), proptest::bool::weighted(0.9), since);
    check(inputs, async |(reminder, pinned, since)| {
        let party = w
            .customer(b, &format!("Customer {}", w.next()), false)
            .await;
        let header = w.invoice(b, party, "100").await;
        let item = w.open_item(b, header).await;
        let queued = if reminder {
            let payload = json!({"open_item_id": item});
            w.run(b, "receivables.reminder.send", payload).await
        } else {
            w.dispatch(b, header, None).await
        };
        let intent = id(&queued["intent_id"]);
        if !pinned {
            let script = format!("DELETE FROM delivery_messages WHERE intent_id = '{intent}'");
            w.unguarded(b, "delivery_messages", &script).await;
        }
        match since {
            Since::Nothing => {}
            Since::NoReminders => {
                w.prefer(b, party, "REMINDERS", "OPT_OUT").await;
            }
            Since::NoEmail => {
                w.prefer(b, party, "ALL", "OPT_OUT").await;
            }
            Since::AskedAgain => {
                w.prefer(b, party, "ALL", "OPT_OUT").await;
                w.prefer(b, party, "ALL", "OPT_IN").await;
            }
            Since::Paid => w.pay(b, party, item, "100").await,
            Since::PartlyPaid => w.pay(b, party, item, "40").await,
            Since::Disputed => w.dispute(b, item).await,
        }
        let (status, reason) = match since {
            _ if !pinned => ("DEAD", Some("content_not_pinned")),
            Since::NoEmail => ("CANCELLED", Some("recipient_opted_out")),
            Since::NoReminders if reminder => ("CANCELLED", Some("recipient_opted_out")),
            Since::Paid if reminder => ("CANCELLED", Some("invoice_paid")),
            Since::Disputed if reminder => ("CANCELLED", Some("invoice_disputed")),
            _ => ("DELIVERED", None),
        };
        let mailbox = Mailbox::default();
        let report = w.deliver(&worker, &mailbox).await;
        assert_eq!(report.claimed, 1);
        let history = w.deliveries(b, header).await;
        assert_eq!(history[0]["status"], status, "{reminder} {since:?}");
        assert_eq!(history[0]["reason"].as_str(), reason);
        assert_eq!(mailbox.take().len(), usize::from(status == "DELIVERED"));
        // Only what a person must decide becomes a dead letter.
        assert_eq!(report.dead_lettered, usize::from(status == "DEAD"));
    });
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_person_reminds_once_a_day_and_the_customer_can_stop_it() {
    let Some(w) = world().await else { return };
    configure_mail();
    let b = &w.a;
    w.save_profile(b, profile()).await;
    let worker = w.worker(b).await;
    let party = w.customer(b, "Cedar Homes", true).await;
    let header = w.invoice(b, party, "1180").await;
    let item = w.open_item(b, header).await;
    let op = "receivables.reminder.send";
    let payload = json!({"open_item_id": item});
    let first = w.run(b, op, payload.clone()).await;
    let second = w.run(b, op, payload.clone()).await;
    assert_eq!(first["intent_id"], second["intent_id"]);
    assert_eq!(second["deduplicated"], true);
    let mailbox = Mailbox::default();
    w.deliver(&worker, &mailbox).await;
    let sent = mailbox.take();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].body.contains("INR 1,180.00 is open on invoice"));
    assert!(sent[0].body.contains("/stop\""));

    let path = format!("receivables/list_dunning_notices?header_id={header}");
    let notices = w.read(b, &path).await["items"].clone();
    assert_eq!(notices.as_array().unwrap().len(), 1);
    assert_eq!(notices[0]["open_amount"], "1180.0000");
    assert_eq!(notices[0]["offset_days"], Value::Null);
    assert_eq!(notices[0]["delivery_status"], "DELIVERED");

    // Opening the page stops nothing; the button does, once.
    let token = token_in(&sent[0].body);
    let page = w.public("GET", &token, "").await.json();
    assert_eq!(page["data"]["reminders"], "ON");
    for _ in 0..2 {
        let stopped = w.public("POST", &token, "/stop-reminders").await;
        assert_eq!(stopped.json()["data"]["reminders"], "STOPPED");
    }
    let preferences = w
        .read(
            b,
            &format!("commercial/get_email_preferences?party_id={party}"),
        )
        .await;
    assert_eq!(preferences["reminders_blocked"], true);
    assert_eq!(preferences["all_blocked"], false);
    let events = preferences["events"].as_array().unwrap();
    assert_eq!((events.len(), &events[0]["by_customer"]), (1, &json!(true)));

    // Reminders are refused now, the documents themselves are not.
    let other = w.invoice(b, party, "50").await;
    let payload = json!({"open_item_id": w.open_item(b, other).await});
    let refused = w.refused(b, op, payload.clone()).await;
    assert!(refused.contains("recipient_opted_out"), "{refused}");
    w.dispatch(b, other, None).await;
    w.prefer(b, party, "REMINDERS", "OPT_IN").await;

    // Nothing owed, or in dispute: refused before anything is queued.
    let item = w.open_item(b, other).await;
    w.dispute(b, item).await;
    let refused = w.refused(b, op, payload).await;
    assert!(refused.contains("invoice_disputed"), "{refused}");
    let paid = w.invoice(b, party, "70").await;
    let item = w.open_item(b, paid).await;
    w.pay(b, party, item, "70").await;
    let refused = w.refused(b, op, json!({"open_item_id": item})).await;
    assert!(refused.contains("nothing_is_owed"), "{refused}");
    w.finish().await;
}

// ---------------------------------------------------------------------------
// the schedule (S7)
// ---------------------------------------------------------------------------

fn schedule(expected: i64) -> Value {
    json!({"expected_revision": expected, "minimum_open_amount": "5", "send_hour": 0,
           "stages": [{"offset_days": -3, "tone": "FRIENDLY"}, {"offset_days": 0, "tone": "FIRM"},
                      {"offset_days": 7, "tone": "FINAL"}]})
}

impl World {
    async fn turn_on(&self, books: &Books) {
        self.run(books, "receivables.dunning.policy.save", schedule(0))
            .await;
        self.run(books, "receivables.dunning.policy.activate", json!({}))
            .await;
    }

    async fn dun(&self, ctx: &ResolvedExecutionContext) -> dunning::Ran {
        dunning::run_due(&self.registry, ctx, &AtomicBool::new(false))
            .await
            .expect("a dunning pass")
    }

    async fn notices(&self, books: &Books, header: Uuid) -> Vec<Value> {
        self.sql(
            books,
            &format!(
                "SELECT offset_days, status, skip_reason, intent_id FROM dunning_notices \
                 WHERE header_id = '{header}' ORDER BY offset_days"
            ),
        )
        .await
    }
}

/// Property 11: run idempotency and isolation.
/// Validates: Requirements 3.5, 4.4, 4.6.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn property_11_each_step_is_recorded_once() {
    let Some(w) = world().await else { return };
    configure_mail();
    let b = &w.a;
    w.turn_on(b).await;
    let worker = w.worker(b).await;
    let kinds = proptest::collection::vec(0usize..6, 1..4);
    check((kinds, 1usize..3), async |(kinds, passes)| {
        let mut wanted = Vec::new();
        for kind in kinds {
            let party = w
                .customer(b, &format!("Customer {}", w.next()), false)
                .await;
            let amount = if kind == 1 { "5" } else { "100" };
            let header = w.invoice(b, party, amount).await;
            let channel = format!(
                "party_contact_channels SET channel_value = 'nowhere' WHERE party_id = '{party}'"
            );
            let reason = match kind {
                0 => None,
                1 => Some("below_minimum"),
                2 => {
                    let item = w.open_item(b, header).await;
                    w.dispute(b, item).await;
                    Some("invoice_disputed")
                }
                3 => {
                    w.prefer(b, party, "REMINDERS", "OPT_OUT").await;
                    Some("recipient_opted_out")
                }
                4 => {
                    let sql =
                        format!("DELETE FROM party_contact_channels WHERE party_id = '{party}'");
                    w.exec(b, &sql).await;
                    Some("recipient_missing")
                }
                _ => {
                    w.exec(b, &format!("UPDATE {channel}")).await;
                    Some("send_failed:recipient_invalid")
                }
            };
            wanted.push((header, reason));
        }
        let first = w.dun(&worker).await;
        assert_eq!(first.handled, wanted.len());
        let sends = wanted.iter().filter(|(_, reason)| reason.is_none()).count();
        assert_eq!(first.queued, sends);
        for _ in 0..passes {
            assert_eq!(w.dun(&worker).await, dunning::Ran::default());
        }
        for (header, reason) in wanted {
            // Due today, so three days before is overtaken and seven after waits.
            let notices = w.notices(b, header).await;
            assert_eq!(notices.len(), 2, "{notices:?}");
            assert_eq!(notices[0]["offset_days"], -3);
            assert_eq!(notices[0]["skip_reason"], "superseded");
            assert_eq!(notices[1]["offset_days"], 0);
            match reason {
                None => {
                    assert_eq!(notices[1]["status"], "QUEUED");
                    assert_eq!(w.deliveries(b, header).await.len(), 1);
                }
                Some(reason) => {
                    let said = notices[1]["skip_reason"].as_str().unwrap();
                    assert!(said.starts_with(reason), "{said}");
                    assert!(w.deliveries(b, header).await.is_empty());
                }
            }
        }
    });
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_run_longer_than_a_page_reaches_everyone_once() {
    let Some(w) = world().await else { return };
    configure_mail();
    let b = &w.a;
    w.turn_on(b).await;
    let worker = w.worker(b).await;
    let party = w.customer(b, "Cedar Homes", false).await;
    for _ in 0..103 {
        w.invoice(b, party, "100").await;
    }
    let ran = w.dun(&worker).await;
    assert_eq!((ran.handled, ran.queued), (103, 103));
    let twice = w
        .sql(b, "SELECT open_item_id FROM dunning_notices WHERE status = 'QUEUED' GROUP BY 1 HAVING COUNT(*) > 1")
        .await;
    assert!(twice.is_empty());
    let runs = w
        .sql(b, "SELECT idempotency_key AS k FROM command_receipts WHERE operation = 'receivables.dunning.run'")
        .await;
    assert_eq!(runs.len(), 2);
    w.finish().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reminders_are_off_until_a_person_turns_them_on() {
    let Some(w) = world().await else { return };
    configure_mail();
    let b = &w.a;
    let worker = w.worker(b).await;
    let party = w.customer(b, "Cedar Homes", false).await;
    let header = w.invoice(b, party, "100").await;
    let none = dunning::Ran::default();
    assert_eq!(w.dun(&worker).await, none);
    let read = w.read(b, "receivables/get_dunning_policy").await;
    assert_eq!(
        (&read["active"], &read["policy"]),
        (&json!(false), &Value::Null)
    );
    assert_eq!(read["unavailable_reason"], Value::Null);
    let activate = "receivables.dunning.policy.activate";
    let refused = w.refused(b, activate, json!({})).await;
    assert!(refused.contains("dunning_policy_missing"), "{refused}");

    // Saved is not on, and the preview says who it would reach.
    w.run(b, "receivables.dunning.policy.save", schedule(0))
        .await;
    assert_eq!(w.dun(&worker).await, none);
    let preview = w.read(b, "receivables/preview_dunning").await;
    assert_eq!(
        preview["items"][0]["send"],
        json!({"offset_days": 0, "tone": "FIRM"})
    );
    assert!(w.notices(b, header).await.is_empty());
    let stale = w
        .refused(b, "receivables.dunning.policy.save", schedule(0))
        .await;
    assert!(stale.contains("VERSION_CONFLICT"), "{stale}");

    // The run has no route, and the worker cannot turn itself on.
    let (status, _) = w
        .command(b, &b.token, "receivables.dunning.run", "k", json!({}))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let own = dunning::switch(&w.registry, &worker, "worker-on", true).await;
    assert!(own.is_err());

    w.run(b, activate, json!({})).await;
    assert_eq!(w.dun(&worker).await.queued, 1);
    let late = w.invoice(b, party, "100").await;
    w.run(b, "receivables.dunning.policy.deactivate", json!({}))
        .await;
    assert_eq!(w.dun(&worker).await, none);
    assert!(w.notices(b, late).await.is_empty());
    // The other workspace was never touched.
    assert!(w
        .sql(&w.b, "SELECT 1 AS x FROM dunning_notices")
        .await
        .is_empty());
    w.finish().await;
}

// ---------------------------------------------------------------------------
// recurring invoices (S10)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Wanted {
    item: bool,
    account: bool,
    unit: bool,
    discount: Option<u32>,
    price: u32,
}

/// Property 14: recurring lines carry through. No registration determines tax
/// here, so a template's tax code stays unread, as it always was
/// (`tax_determination_db.rs` covers the other case).
/// Validates: Requirement 7.3.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn property_14_a_recurring_draft_has_its_template_lines() {
    let Some(w) = world().await else { return };
    let b = &w.a;
    // The worker as production enrols it: this is what drafts them.
    let worker = w.worker(b).await;
    let party = w.customer(b, "Cedar Homes", false).await;
    let item = w.item(b, Some("998391")).await;
    let account = w
        .sql(
            b,
            "SELECT id FROM chart_of_accounts WHERE account_type = 'REVENUE' AND is_active \
             ORDER BY account_number LIMIT 1",
        )
        .await[0]["id"]
        .clone();
    let start = today().format("%Y-%m-01").to_string();
    let line = (
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        proptest::option::of(0u32..=100),
        1u32..100_000,
    )
        .prop_map(|(item, account, unit, discount, price)| Wanted {
            item,
            account,
            unit,
            discount,
            price,
        });
    check(proptest::collection::vec(line, 1..4), async |wanted| {
        let code = format!("CARE-{}", w.next());
        let lines: Vec<Value> = wanted
            .iter()
            .map(|l| {
                let mut line = json!({"description": "Care", "quantity": "2",
                                      "unit_price": l.price.to_string()});
                if l.item {
                    line["catalog_item_id"] = json!(item);
                }
                if l.account {
                    line["account_id"] = account.clone();
                }
                if l.unit {
                    line["uom_code"] = json!("HRS");
                }
                if let Some(discount) = l.discount {
                    line["discount_percent"] = json!(discount.to_string());
                }
                line
            })
            .collect();
        let spec = json!({"kind": "FIXED", "lines": lines});
        let total: u32 = wanted
            .iter()
            .map(|l| l.price * 2 * (100 - l.discount.unwrap_or(0)))
            .sum();
        let add = |template: Uuid| json!({"template_id": template, "effective_from": start, "spec": spec});
        let made = w
            .run(
                b,
                "projects.recurring.create",
                json!({"code": code, "book_id": b.book, "project_id": null, "party_id": party,
                       "document_kind": "INVOICE", "generation_mode": "DRAFT", "currency": "INR",
                       "frequency": "MONTHLY", "start_date": start, "end_date": null,
                       "cycles_total": null, "renewal": "NONE", "renewal_cycles": null,
                       "max_renewals": null, "spec": spec}),
            )
            .await;
        let template = id(&made["template"]["template_id"]);
        let op = "projects.recurring.add_version";
        if total == 0 {
            let refused = w.refused(b, op, add(template)).await;
            assert!(refused.contains("spec_amount_nonpositive"), "{refused}");
            return;
        }
        w.run(b, op, add(template)).await;
        let scan = RecurringScanSpec {
            template_id: Some(template),
            as_of: AccountingDate::from_naive(today()),
            enqueue: false,
        };
        projects::scan_recurring(&w.registry, &worker, &format!("scan-{code}"), scan)
            .await
            .expect("the worker may scan");
        let path = format!("projects/list_recurring_occurrences?template_id={template}");
        let due = w.read(b, &path).await["items"][0].clone();
        let key = due["occurrence_key"].clone();
        let payload = json!({"template_id": template, "occurrence_key": key});
        w.run(b, "projects.recurring.generate", payload).await;
        let done = w.read(b, &path).await["items"][0].clone();
        assert_eq!(
            (&done["state"], &done["document_status"]),
            (&json!("GENERATED"), &json!("DRAFT"))
        );
        let header = done["header_id"].as_str().unwrap();
        let drafted = w
            .sql(
                b,
                &format!(
                    "SELECT catalog_item_id, account_id, uom_code, tax_code, \
                     discount_percent::float8 AS discount, unit_price::float8 AS price \
                     FROM commercial_lines_v2 WHERE header_id = '{header}' ORDER BY ordinal"
                ),
            )
            .await;
        assert_eq!(drafted.len(), wanted.len());
        for (l, drafted) in wanted.iter().zip(&drafted) {
            let when = |on: bool, value: Value| if on { value } else { Value::Null };
            assert_eq!(drafted["catalog_item_id"], when(l.item, json!(item)));
            assert_eq!(drafted["account_id"], when(l.account, account.clone()));
            assert_eq!(drafted["uom_code"], when(l.unit, json!("HRS")));
            assert_eq!(drafted["tax_code"], Value::Null);
            let discount = f64::from(l.discount.unwrap_or(0));
            assert_eq!(drafted["discount"].as_f64(), Some(discount));
            assert_eq!(drafted["price"].as_f64(), Some(f64::from(l.price)));
        }
        let listed = w
            .read(
                b,
                &format!("projects/list_recurring_templates?party_id={party}&limit=1"),
            )
            .await["items"][0]
            .clone();
        assert_eq!(listed["code"], json!(code));
        // Whole numbers of hundredths, so this is exact.
        assert_eq!(
            listed["amount"],
            json!(format!("{}.{:02}00", total / 100, total % 100))
        );
        let headers = w
            .read(
                b,
                &format!("commercial/list_headers?party_id={party}&limit=1"),
            )
            .await;
        assert_eq!(
            headers["items"][0]["recurring_template_id"],
            json!(template)
        );
    });

    // A mistake is caught when it is typed, not when a period falls due.
    let template = w
        .sql(b, "SELECT template_id FROM proj_recur_templates LIMIT 1")
        .await[0]["template_id"]
        .clone();
    for (field, value) in [
        ("catalog_item_id", json!(Uuid::new_v4())),
        ("account_id", json!("not-an-id")),
        ("discount_percent", json!("101")),
    ] {
        let mut line = json!({"description": "Care", "quantity": "1", "unit_price": "10"});
        line[field] = value;
        let payload = json!({"template_id": template, "effective_from": "2030-01-01",
                             "spec": {"kind": "FIXED", "amount": "10", "lines": [line]}});
        let refused = w
            .refused(b, "projects.recurring.add_version", payload)
            .await;
        assert!(
            refused.contains(&format!("recurring_line_invalid:0:{field}")),
            "{refused}"
        );
    }
    // A person without the right still cannot scan.
    let clerk = w.member(b, "DATA_ENTRY").await;
    let payload = json!({"template_id": null, "as_of": today(), "enqueue": false});
    let (status, _) = w
        .command(b, &clerk, "projects.recurring.scan", "clerk", payload)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    w.finish().await;
}
