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

// ---------------------------------------------------------------------------
// S7: chart import
// ---------------------------------------------------------------------------

fn messages(preview: &Value, row: u64) -> Vec<String> {
    preview["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["row"] == row)
        .unwrap_or_else(|| panic!("row {row} in {preview}"))["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m.as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn a_chart_csv_is_previewed_then_imported_whole_or_not_at_all() {
    let Some(world) = world("US", "service").await else {
        return;
    };
    world.journal("1000", "4000", "100.0000").await;
    let before = world.chart().await;

    // A file with every kind of mistake: each is said on its row, in words.
    let bad = "Code,Name,Type,Parent\n\
               1000,Cash,Expense,\n\
               1500,Deposits,Asset,1000\n\
               1500,Deposits again,Asset,\n\
               7000,Other,Thing,\n\
               7100,A,Expense,7200\n\
               7200,B,Expense,7100\n";
    let preview = world
        .read_post("accounts/preview_import", json!({ "csv": bad }))
        .await;
    assert_eq!(preview["can_apply"], false, "{preview}");
    assert_eq!(preview["counts"]["invalid"], 6);
    assert_eq!(
        messages(&preview, 2),
        vec!["Account 1000 already has entries, so its type stays Asset."]
    );
    assert_eq!(messages(&preview, 3), vec!["Code 1500 is also on row 4."]);
    assert_eq!(messages(&preview, 4), vec!["Code 1500 is also on row 3."]);
    assert_eq!(
        messages(&preview, 5),
        vec!["\"Thing\" is not a type we know. Use Asset, Liability, Equity, Income or Expense."]
    );
    assert_eq!(
        messages(&preview, 6),
        vec!["Its parents form a loop: 7100 → 7200 → 7100."]
    );
    assert_eq!(
        messages(&preview, 7),
        vec!["Its parents form a loop: 7200 → 7100 → 7200."]
    );
    assert_eq!(world.chart().await, before, "a preview writes nothing");
    let reason = world
        .refused(
            "core.accounts.import_csv",
            json!({"csv": bad, "preview_digest": preview["digest"]}),
        )
        .await;
    assert_eq!(reason, "import_has_invalid_rows:6");
    assert_eq!(
        world.chart().await,
        before,
        "a refused import writes nothing"
    );

    // A sound file: two new accounts, three changes.
    let good = "Account code,Account name,Type,Parent\n\
                1000,Cash and bank,Asset,\n\
                1010,Petty cash,Asset,1000\n\
                1200,Bank,Asset,1000\n\
                6000,Running costs,Expense,\n\
                6010,Rent,Expenses,6000\n";
    let preview = world
        .read_post("accounts/preview_import", json!({ "csv": good }))
        .await;
    assert_eq!(preview["can_apply"], true, "{preview}");
    assert_eq!(preview["counts"]["create"], 2);
    assert_eq!(preview["counts"]["update"], 3);
    assert_eq!(preview["rows"][2]["changes"], json!(["parent"]));

    // The chart moves between the preview and the import: nothing is applied.
    world
        .exec(
            "UPDATE chart_of_accounts SET account_name = 'Main bank' \
             WHERE account_number = '1200'",
        )
        .await;
    let moved = world.chart().await;
    let reason = world
        .refused(
            "core.accounts.import_csv",
            json!({"csv": good, "preview_digest": preview["digest"]}),
        )
        .await;
    assert_eq!(reason, "preview_out_of_date");
    assert_eq!(world.chart().await, moved);

    let preview = world
        .read_post("accounts/preview_import", json!({ "csv": good }))
        .await;
    assert_eq!(preview["rows"][2]["changes"], json!(["name", "parent"]));
    let result = world
        .command(
            "core.accounts.import_csv",
            json!({"csv": good, "preview_digest": preview["digest"]}),
        )
        .await;
    assert_eq!(result["created"], json!(["1010", "6010"]), "{result}");
    assert_eq!(result["updated"], json!(["1000", "1200", "6000"]));
    let petty = world.account("1010").await;
    assert_eq!(
        (petty["account_type"].as_str(), petty["parent"].as_str()),
        (Some("ASSET"), Some("1000"))
    );
    let bank = world.account("1200").await;
    assert_eq!(
        (bank["account_name"].as_str(), bank["parent"].as_str()),
        (Some("Bank"), Some("1000"))
    );
    assert_eq!(world.account("1000").await["account_name"], "Cash and bank");
    assert_eq!(world.account("6010").await["account_type"], "EXPENSE");
    assert_eq!(world.account("6010").await["parent"], "6000");

    // The same file again has nothing to write.
    let after = world.chart().await;
    let again = world
        .read_post("accounts/preview_import", json!({ "csv": good }))
        .await;
    assert_eq!(again["counts"]["unchanged"], 5, "{again}");
    assert_eq!(again["has_changes"], false);
    let result = world
        .command(
            "core.accounts.import_csv",
            json!({"csv": good, "preview_digest": again["digest"]}),
        )
        .await;
    assert_eq!(result["created"], json!([]));
    assert_eq!(result["updated"], json!([]));
    assert_eq!(result["unchanged"], 5);
    assert_eq!(world.chart().await, after);

    // A file without a parent column leaves every parent where it is.
    let renamed = "Code,Name,Type\n1010,Petty cash float,Asset\n";
    let preview = world
        .read_post("accounts/preview_import", json!({ "csv": renamed }))
        .await;
    assert_eq!(preview["rows"][0]["changes"], json!(["name"]));
    world
        .command(
            "core.accounts.import_csv",
            json!({"csv": renamed, "preview_digest": preview["digest"]}),
        )
        .await;
    let petty = world.account("1010").await;
    assert_eq!(
        (petty["account_name"].as_str(), petty["parent"].as_str()),
        (Some("Petty cash float"), Some("1000"))
    );

    // A file that cannot be read says why, and has nothing to import.
    let unreadable = world
        .read_post(
            "accounts/preview_import",
            json!({ "csv": "Code,Name\n1,Cash" }),
        )
        .await;
    assert_eq!(
        unreadable["file_problems"],
        json!(["The file needs a column named Type."])
    );
    assert_eq!(unreadable["can_apply"], false);
    assert_eq!(unreadable["digest"], Value::Null);

    // Every import that wrote has a receipt; the refused ones changed nothing.
    let receipts = world
        .sql(
            "SELECT state FROM command_receipts \
             WHERE operation = 'core.accounts.import_csv' AND state = 'SUCCEEDED'",
        )
        .await;
    assert_eq!(receipts.len(), 3);
    world.finish().await;
}
