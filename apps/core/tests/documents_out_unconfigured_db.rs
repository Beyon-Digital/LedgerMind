//! With no gateway, address or signer configured, nothing is queued for a
//! customer (spec suite-docs-email-reports, 1.2). Its own binary, because the
//! settings are read from the process environment.
//!
//! Needs `LEDGERMIND_TEST_PG_HOST`, like `documents_out_db.rs`.

#[path = "support/documents_out_world.rs"]
mod support;

use serde_json::{json, Value};
use support::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_is_queued_while_mail_cannot_be_sent() {
    let Some(w) = world().await else { return };
    let b = &w.a;
    let party = w.customer(b, "Cedar Homes", true).await;
    let header = w.invoice(b, party, "100").await;
    let item = w.sql(b, "SELECT open_item_id FROM ar_open_items").await[0]["open_item_id"].clone();
    let send = json!({"header_id": header, "channel": "EMAIL", "recipient_channel_id": null,
                      "locale": null, "purpose": null});
    for reason in [
        "email_not_configured",
        "document_links_not_configured",
        "public_url_not_configured",
    ] {
        for (op, payload) in [
            ("document_delivery.dispatch", send.clone()),
            ("receivables.reminder.send", json!({"open_item_id": item})),
            ("receivables.dunning.policy.activate", json!({})),
        ] {
            let refused = w.refused(b, op, payload).await;
            assert!(refused.contains("FEATURE_UNAVAILABLE"), "{op}: {refused}");
            assert!(refused.contains(reason), "{op}: {refused}");
        }
        // Configure what this round was missing, for the next one.
        match reason {
            "email_not_configured" => {
                std::env::set_var("MAIL_GATEWAY_URL", "http://127.0.0.1:9");
                std::env::set_var("MAIL_GATEWAY_TOKEN", "gateway");
            }
            _ => std::env::set_var("DOCUMENT_LINK_SECRET", "s".repeat(40)),
        }
    }
    for table in [
        "delivery_intents",
        "delivery_messages",
        "document_links",
        "dunning_notices",
        "dunning_policy_activations",
    ] {
        let rows = w.sql(b, &format!("SELECT 1 AS x FROM {table}")).await;
        assert_eq!(rows, Vec::<Value>::new(), "{table}");
    }
    let read = w.read(b, "receivables/get_dunning_policy").await;
    assert_eq!(read["unavailable_reason"], "public_url_not_configured");
    // A PDF needs none of it.
    w.pdf(b, &format!("commercial/document_pdf?header_id={header}"))
        .await;
    w.finish().await;
}
