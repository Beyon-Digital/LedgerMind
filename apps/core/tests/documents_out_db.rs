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

use axum::http::StatusCode;
use proptest::prelude::*;
use serde_json::{json, Value};
use support::*;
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
