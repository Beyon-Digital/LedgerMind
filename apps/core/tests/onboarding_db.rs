//! Database-backed proofs for client onboarding (spec
//! `.kiro/specs/suite-payments-onboarding-workbench/`, stream 5): the country
//! starter chart, chart import, opening balances, the setup checklist and a
//! firm's templates, each through the mounted routes.
//!
//! Runs against ANY reachable Postgres, like `usable_core_db.rs`:
//!
//! ```text
//! LEDGERMIND_TEST_PG_HOST=127.0.0.1 LEDGERMIND_TEST_PG_PORT=55461 \
//! LEDGERMIND_TEST_PG_USER=postgres LEDGERMIND_TEST_PG_PASSWORD=postgres \
//! CARGO_INCREMENTAL=0 cargo test --test onboarding_db
//! ```
//!
//! With the host unset every database test prints a notice and passes. The
//! properties that need no database are in `onboarding_props.rs`.

#[path = "support/onboarding_world.rs"]
mod world;

use serde_json::{json, Value};
use world::world;

// ---------------------------------------------------------------------------
// S6: country starter chart
// ---------------------------------------------------------------------------

#[tokio::test]
async fn an_india_workspace_starts_with_the_india_chart() {
    let Some(world) = world("IN", "service").await else {
        return;
    };
    let numbers = world.numbers().await;
    for number in [
        "1000", "1100", "1200", "1400", "2000", "2100", "3000", "4000", "6000",
    ] {
        assert!(
            numbers.contains(&number.to_string()),
            "{number}: {numbers:?}"
        );
    }
    for number in ["1010", "1990", "2400", "3900", "4400", "6400", "6950"] {
        assert!(
            numbers.contains(&number.to_string()),
            "{number}: {numbers:?}"
        );
    }
    assert!(
        !numbers.contains(&"1300".to_string()),
        "inventory is retail only"
    );
    assert_eq!(
        world.account("3900").await["account_name"],
        "Opening balance equity"
    );
    // The workspace still trades with no setup: every posting role is mapped.
    let roles = world
        .sql("SELECT account_role FROM account_role_mappings ORDER BY account_role")
        .await;
    assert_eq!(roles.len(), 8, "{roles:?}");
    world.finish().await;
}

#[tokio::test]
async fn another_country_starts_with_the_generic_chart() {
    let Some(world) = world("US", "retail").await else {
        return;
    };
    // The generic chart, plus the two advance accounts workspace defaults add.
    assert_eq!(
        world.numbers().await,
        vec![
            "1000", "1100", "1200", "1300", "1400", "1450", "2000", "2100", "2200", "3000", "4000",
            "5000", "6000", "6100"
        ]
    );
    world.finish().await;
}

#[tokio::test]
async fn the_starter_chart_on_request_adds_what_is_missing_and_keeps_what_is_used() {
    let Some(world) = world("US", "service").await else {
        return;
    };
    // The owner renamed two accounts; one of them has entries.
    world
        .exec(
            "UPDATE chart_of_accounts SET account_name = 'Till' WHERE account_number = '1000'; \
             UPDATE chart_of_accounts SET account_name = 'Capital' WHERE account_number = '3000'",
        )
        .await;
    world.journal("1000", "4000", "250.0000").await;
    let before = world.chart().await;

    // The preview writes nothing and says what would happen.
    let preview = world.read("setup/starter_chart?country=IN").await;
    assert_eq!(preview["chart"], "in");
    assert_eq!(preview["counts"]["create"], 25, "{preview}");
    assert_eq!(preview["counts"]["keep"], 2, "{preview}");
    assert_eq!(world.chart().await, before);
    let kept: Vec<&Value> = preview["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["action"] == "keep")
        .collect();
    assert_eq!(
        kept[0]["messages"][0],
        "Account 1000 is already in your chart as \"Till\" (Asset). It is left as it is."
    );

    // Adding only: both renamed accounts stay.
    let result = world
        .command("setup.chart.apply_starter", json!({"country": "IN"}))
        .await;
    assert_eq!(result["created"].as_array().unwrap().len(), 25, "{result}");
    assert_eq!(result["updated"].as_array().unwrap().len(), 0);
    assert_eq!(result["kept"], 2);
    assert_eq!(world.account("1000").await["account_name"], "Till");
    assert_eq!(world.account("3000").await["account_name"], "Capital");
    assert_eq!(world.account("6400").await["account_name"], "Bank charges");

    // Replacing unused accounts: the one with entries still stays.
    let result = world
        .command(
            "setup.chart.apply_starter",
            json!({"country": "IN", "replace_unused": true}),
        )
        .await;
    assert_eq!(result["updated"], json!(["3000"]), "{result}");
    assert_eq!(result["created"].as_array().unwrap().len(), 0);
    assert_eq!(world.account("3000").await["account_name"], "Owner equity");
    assert_eq!(world.account("1000").await["account_name"], "Till");
    assert_eq!(
        result["kept_rows"][0]["messages"][0],
        "Account 1000 is already in your chart as \"Till\" (Asset). It has entries, so it is \
         left as it is."
    );

    // Again: nothing to do.
    let after = world.chart().await;
    let result = world
        .command(
            "setup.chart.apply_starter",
            json!({"country": "IN", "replace_unused": true}),
        )
        .await;
    assert_eq!(result["created"].as_array().unwrap().len(), 0);
    assert_eq!(result["updated"].as_array().unwrap().len(), 0);
    assert_eq!(world.chart().await, after);

    // The workspace's own country is the default, and a bad code is refused.
    let own = world.read("setup/starter_chart").await;
    assert_eq!(own["chart"], "generic");
    assert_eq!(own["country"], "US");
    let reason = world
        .refused("setup.chart.apply_starter", json!({"country": "India"}))
        .await;
    assert_eq!(reason, "country:two_letter_code_required");
    world.finish().await;
}
