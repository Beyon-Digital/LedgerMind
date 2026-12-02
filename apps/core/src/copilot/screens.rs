//! The screens of the app and what a person does on each, for the `app_screens`
//! tool. The copilot reads the books and the web itself; for everything that
//! needs a person's own hands (entering a bill, matching a bank line, filing a
//! return) it points to the screen that does it, instead of describing a path
//! from memory or inventing one.
//!
//! Paths are the web app's routes. `tests::every_path_is_a_unique_app_route`
//! keeps the list well formed; the web app owns the routes themselves.

use serde_json::{json, Value};

/// One screen: where it is, what it is for, and the copilot tool that covers
/// the same work, if one does.
pub struct Screen {
    pub path: &'static str,
    pub name: &'static str,
    /// What a person does there, in a short sentence.
    pub does: &'static str,
    /// The copilot tool that does or prepares the same thing, when there is one.
    pub tool: Option<&'static str>,
}

const fn screen(
    path: &'static str,
    name: &'static str,
    does: &'static str,
    tool: Option<&'static str>,
) -> Screen {
    Screen {
        path,
        name,
        does,
        tool,
    }
}

pub const SCREENS: &[Screen] = &[
    screen(
        "/app/home",
        "Home",
        "See what needs attention, the books at a glance and recent postings",
        None,
    ),
    screen(
        "/app/tasks",
        "Tasks",
        "Review and decide what is waiting for a person",
        None,
    ),
    screen(
        "/app/money",
        "Money",
        "Money coming in, money going out and cash at a glance",
        None,
    ),
    screen("/app/ask", "Copilot", "Chat with the copilot", None),
    screen(
        "/app/ask/history",
        "Copilot history",
        "Reopen an earlier conversation",
        None,
    ),
    screen(
        "/app/ask/activity",
        "AI activity",
        "See what the copilot read, proposed and changed",
        None,
    ),
    screen(
        "/app/money/incoming",
        "Money in",
        "Open invoices, what customers owe and what is overdue",
        Some("sme.ar_aging"),
    ),
    screen(
        "/app/money/invoices/new",
        "New invoice",
        "Draft a sales invoice for a customer",
        Some("ar.draft_invoice"),
    ),
    screen(
        "/app/money/receipts/new",
        "Record receipt",
        "Record a payment received from a customer",
        Some("sme.preview_record_receipt"),
    ),
    screen(
        "/app/money/outgoing",
        "Money out",
        "Bills, payments and what is owed to suppliers",
        Some("sme.ap_aging"),
    ),
    screen(
        "/app/money/bills",
        "Bills",
        "Review supplier bills waiting to be approved",
        Some("sme.bill_status"),
    ),
    screen(
        "/app/money/bills/new",
        "Enter a bill",
        "Enter a supplier bill by hand",
        Some("ap.draft_bill"),
    ),
    screen(
        "/app/money/documents/new",
        "Add a document",
        "Upload a bill, receipt or statement for the workspace",
        None,
    ),
    screen(
        "/app/money/evidence",
        "Documents",
        "Browse documents added to the workspace",
        Some("list_media"),
    ),
    screen(
        "/app/money/bank",
        "Bank activity",
        "Open a bank account, import a statement and see bank lines",
        Some("sme.unmatched_bank_items"),
    ),
    screen(
        "/app/money/bank/match",
        "Match bank lines",
        "Match bank lines to invoices and bills",
        Some("sme.preview_confirm_match"),
    ),
    screen(
        "/app/money/payments/prepare",
        "Prepare a payment",
        "Prepare a supplier payment for approval",
        Some("sme.preview_record_payment"),
    ),
    screen(
        "/app/money/payments/approve",
        "Approve payments",
        "Approve prepared payments",
        None,
    ),
    screen(
        "/app/money/payments/release",
        "Release payments",
        "Release approved payments to the bank",
        None,
    ),
    screen(
        "/app/tools/expense",
        "New expense",
        "Submit an expense claim with a receipt",
        None,
    ),
    screen(
        "/app/tools/expenses",
        "Expenses",
        "Review expense claims",
        None,
    ),
    screen(
        "/app/tools/payments",
        "Payments",
        "Payments in every stage, from prepared to settled",
        Some("sme.payment_status"),
    ),
    screen(
        "/app/tools/accounting",
        "Accounting",
        "The chart of accounts, balances and account activity",
        Some("list_accounts"),
    ),
    screen(
        "/app/tools/journal",
        "Journal",
        "Postings and manual journal entries",
        Some("submit_journal_entry"),
    ),
    screen(
        "/app/tools/reports",
        "Reports",
        "Trial balance, income statement, balance sheet and ledgers",
        Some("income_statement"),
    ),
    screen(
        "/app/tools/close",
        "Close the month",
        "Close periods and fiscal years",
        None,
    ),
    screen(
        "/app/tools/tax",
        "Tax & rules",
        "Prepare GST returns, set up tax registrations and rule packs",
        Some("tax_report"),
    ),
    screen(
        "/app/tools/customers",
        "Customers",
        "Customers and what each owes",
        Some("sme.customer_statement"),
    ),
    screen(
        "/app/tools/vendors",
        "Vendors",
        "Suppliers and what each is owed",
        Some("sme.vendor_statement"),
    ),
    screen(
        "/app/tools/items",
        "Items",
        "Products and services with default prices and tax",
        None,
    ),
    screen(
        "/app/tools/sales",
        "Sales orders",
        "Sales orders and their status",
        None,
    ),
    screen(
        "/app/tools/purchases",
        "Purchase orders",
        "Purchase orders, receiving goods and matching bills",
        None,
    ),
    screen(
        "/app/tools/inventory",
        "Inventory",
        "Stock on hand, valuation and movements",
        None,
    ),
    screen(
        "/app/tools/inventory/warehouses",
        "Warehouses",
        "Warehouses and stock locations",
        None,
    ),
    screen(
        "/app/tools/inventory/turnaround",
        "Stock turnaround",
        "How fast stock sells, by item and warehouse",
        None,
    ),
    screen(
        "/app/tools/projects",
        "Projects",
        "Projects with their costs and revenue",
        None,
    ),
    screen(
        "/app/tools/assets",
        "Assets",
        "Fixed assets, leases and prepaid schedules",
        None,
    ),
    screen(
        "/app/tools/treasury",
        "Treasury",
        "Cash positions, forecasts and bank connections",
        Some("sme.cash_movement"),
    ),
    screen(
        "/app/tools/group",
        "Group",
        "Companies in the group and consolidation",
        None,
    ),
    screen(
        "/app/tools/automations",
        "Automations",
        "Rules that act on documents and bank imports",
        None,
    ),
    screen(
        "/app/tools/audit",
        "Audit",
        "The audit trail of changes",
        None,
    ),
    screen(
        "/app/settings",
        "Settings",
        "Company details, team, invites and email-in",
        None,
    ),
    screen(
        "/app/workspace",
        "Workspace",
        "Switch or create a workspace",
        None,
    ),
];

/// The screens that match `query` (every word must appear in the name, what it
/// does, or its path), or all of them when there is no query.
pub fn catalog(query: Option<&str>) -> Value {
    let words: Vec<String> = query
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .collect();
    let screens: Vec<Value> = SCREENS
        .iter()
        .filter(|screen| {
            let haystack =
                format!("{} {} {}", screen.name, screen.does, screen.path).to_ascii_lowercase();
            words.iter().all(|word| haystack.contains(word.as_str()))
        })
        .map(|screen| {
            json!({
                "name": screen.name,
                "path": screen.path,
                "does": screen.does,
                "copilot_tool": screen.tool,
            })
        })
        .collect();
    json!({
        "screens": screens,
        "how_to_link": "Write a link as [Name](path), for example [New invoice](/app/money/invoices/new).",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_path_is_a_unique_app_route() {
        let mut seen = std::collections::BTreeSet::new();
        for screen in SCREENS {
            assert!(screen.path.starts_with("/app/"), "{}", screen.path);
            assert!(!screen.path.ends_with('/'), "{}", screen.path);
            assert!(
                screen
                    .path
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c == '/' || c == '-'),
                "{}",
                screen.path
            );
            assert!(seen.insert(screen.path), "duplicate {}", screen.path);
            assert!(!screen.name.is_empty() && !screen.does.is_empty());
        }
    }

    #[test]
    fn a_tool_named_by_a_screen_exists() {
        let tools: Vec<&str> = crate::copilot::tools::tool_specs()
            .iter()
            .map(|spec| spec.name)
            .collect();
        for screen in SCREENS {
            if let Some(tool) = screen.tool {
                // Reach tools live in their own registry, outside `tool_specs`.
                let reach = crate::finance::copilot::reach::registry::find(tool).is_some();
                assert!(
                    tools.contains(&tool) || reach,
                    "{}: no tool {tool}",
                    screen.path
                );
            }
        }
    }

    #[test]
    fn the_catalog_filters_by_every_word() {
        let all = catalog(None);
        assert_eq!(all["screens"].as_array().unwrap().len(), SCREENS.len());
        let found = catalog(Some("INVOICE new"));
        let paths: Vec<&str> = found["screens"]
            .as_array()
            .unwrap()
            .iter()
            .map(|screen| screen["path"].as_str().unwrap())
            .collect();
        assert!(paths.contains(&"/app/money/invoices/new"));
        assert!(!paths.contains(&"/app/money/bills"));
        assert!(catalog(Some("zzzz-nothing"))["screens"]
            .as_array()
            .unwrap()
            .is_empty());
    }
}
