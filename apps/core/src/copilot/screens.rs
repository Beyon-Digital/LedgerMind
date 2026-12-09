//! The screens of the app and what a person does on each, for the `app_screens`
//! tool. The copilot reads the books and the web itself; for everything that
//! needs a person's own hands (entering a bill, matching a bank line, filing a
//! return) it points to the screen that does it, instead of describing a path
//! from memory or inventing one.
//!
//! Paths and names are the web app's menu (`apps/web/src/app/nav.ts`, ADR-0014).
//! `tests::every_path_is_a_unique_app_route` keeps the list well formed; the
//! web app owns the routes themselves.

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
    // Home, Inbox and Copilot
    screen(
        "/app/home",
        "Home",
        "See what needs you, bank balances, invoices and bills, profit and loss and what is coming up",
        None,
    ),
    screen(
        "/app/tasks",
        "Inbox",
        "Decide what needs you and review, correct or undo what was done for you",
        None,
    ),
    screen(
        "/app/ask",
        "Copilot",
        "Chat with the copilot",
        None,
    ),
    screen(
        "/app/ask/history",
        "Copilot history",
        "Reopen an earlier conversation",
        None,
    ),
    // Sales
    screen(
        "/app/money/incoming",
        "Invoices",
        "Sales invoices, what customers owe and what is overdue",
        Some("sme.ar_aging"),
    ),
    screen(
        "/app/money/invoices/new",
        "New invoice",
        "Draft a sales invoice for a customer",
        Some("ar.draft_invoice"),
    ),
    screen(
        "/app/sales/quotes",
        "Quotes",
        "Quotes sent to customers and their status",
        None,
    ),
    screen(
        "/app/tools/sales",
        "Sales orders",
        "Sales orders and their status",
        None,
    ),
    screen(
        "/app/sales/payments",
        "Payments received",
        "Money received from customers",
        None,
    ),
    screen(
        "/app/money/receipts/new",
        "Receive payment",
        "Record a payment received from a customer",
        Some("sme.preview_record_receipt"),
    ),
    screen(
        "/app/sales/credit-notes",
        "Credit notes",
        "Credit notes given to customers",
        None,
    ),
    screen(
        "/app/tools/projects",
        "Projects",
        "Projects with their costs and revenue",
        None,
    ),
    // Purchases
    screen(
        "/app/money/bills",
        "Bills",
        "Supplier bills, their approval and what is overdue",
        Some("sme.bill_status"),
    ),
    screen(
        "/app/money/bills/new",
        "New bill",
        "Enter a supplier bill by hand",
        Some("ap.draft_bill"),
    ),
    screen(
        "/app/tools/expenses",
        "Expenses",
        "Review expenses and expense claims",
        None,
    ),
    screen(
        "/app/purchases/expenses/new",
        "New expense",
        "Record an expense that has already been paid",
        None,
    ),
    screen(
        "/app/tools/expense",
        "New expense claim",
        "Submit an expense claim with a receipt",
        None,
    ),
    screen(
        "/app/tools/purchases",
        "Purchase orders",
        "Purchase orders, receiving goods and matching bills",
        None,
    ),
    screen(
        "/app/purchases/payments",
        "Payments made",
        "Money paid to suppliers",
        None,
    ),
    screen(
        "/app/money/payments",
        "Pay bills",
        "Supplier payments in every stage, from prepared to settled",
        Some("sme.payment_status"),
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
        "/app/purchases/vendor-credits",
        "Vendor credits",
        "Credits from suppliers",
        None,
    ),
    screen(
        "/app/money/evidence",
        "Documents",
        "Browse documents added to the workspace",
        Some("list_media"),
    ),
    screen(
        "/app/money/documents/new",
        "Upload document",
        "Upload a bill, receipt or statement",
        None,
    ),
    // Banking
    screen(
        "/app/money/bank",
        "Bank accounts",
        "Open a bank account, import a statement and see balances",
        None,
    ),
    screen(
        "/app/money/bank/review",
        "To review",
        "Categorise or match bank lines that await review",
        Some("sme.unmatched_bank_items"),
    ),
    screen(
        "/app/money/bank?view=reconcile",
        "Reconcile",
        "Reconcile a bank account to its statement",
        None,
    ),
    screen(
        "/app/money/bank/match",
        "Match bank lines",
        "Match bank lines to invoices and bills",
        Some("sme.preview_confirm_match"),
    ),
    // Items
    screen(
        "/app/tools/items",
        "Items",
        "Products and services with default prices and tax",
        None,
    ),
    screen(
        "/app/tools/inventory",
        "Stock",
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
    // Reports
    screen(
        "/app/tools/reports",
        "Reports",
        "Trial balance, income statement, balance sheet and ledgers",
        Some("income_statement"),
    ),
    screen(
        "/app/tools/treasury",
        "Cash flow forecast",
        "Cash positions, forecasts and bank connections",
        Some("sme.cash_movement"),
    ),
    screen(
        "/app/tools/group",
        "Group reporting",
        "Companies in the group and consolidation",
        None,
    ),
    // Accounting
    screen(
        "/app/tools/accounting",
        "Chart of accounts",
        "Accounts, balances and account activity",
        Some("list_accounts"),
    ),
    screen(
        "/app/tools/journal",
        "Journal entries",
        "Postings and manual journal entries",
        Some("submit_journal_entry"),
    ),
    screen(
        "/app/tools/close",
        "Close books",
        "Close periods and fiscal years",
        None,
    ),
    screen(
        "/app/tools/assets",
        "Fixed assets",
        "Fixed assets, leases and prepaid schedules",
        None,
    ),
    // GST (called Tax outside India) and Contacts
    screen(
        "/app/tools/tax",
        "GST",
        "Prepare GST and tax returns (the section is called Tax outside India)",
        Some("tax_report"),
    ),
    screen(
        "/app/tools/contacts",
        "All contacts",
        "Every customer and vendor with what each owes and is owed",
        None,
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
    // Settings
    screen(
        "/app/settings",
        "Settings",
        "Business details, and the other settings tabs",
        None,
    ),
    screen(
        "/app/settings?tab=team",
        "Team",
        "People, roles and invites",
        None,
    ),
    screen(
        "/app/settings?tab=tax",
        "Tax setup",
        "GST registrations and rule packs",
        None,
    ),
    screen(
        "/app/settings?tab=ai",
        "AI settings",
        "Copilot models and what it may do on its own",
        None,
    ),
    screen(
        "/app/settings?tab=ai&view=activity",
        "AI activity",
        "See what the copilot read, proposed and changed",
        None,
    ),
    screen(
        "/app/settings?tab=ai&view=automations",
        "Automations",
        "Rules that act on documents and bank imports",
        None,
    ),
    screen(
        "/app/settings?tab=email",
        "Email-in",
        "The mailbox that takes in documents by email",
        None,
    ),
    screen(
        "/app/settings?tab=appearance",
        "Appearance",
        "Light, dark or system theme",
        None,
    ),
    screen(
        "/app/settings?tab=audit",
        "Audit log",
        "The audit trail of changes",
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
                    .all(|c| c.is_ascii_lowercase() || "/-?=&".contains(c)),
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
