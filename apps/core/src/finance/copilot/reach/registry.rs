//! The reach tool registry: the AI-facing wrappers over commands.
//!
//! Deliberately SEPARATE from `copilot::tools::tool_specs()`: a reach tool is
//! not in the global tool list, so REST `tools/invoke`, MCP and
//! `GET /copilot/tools` cannot see or call one (`required_scope(name)` is
//! `None`, so `tools::invoke` answers Unknown before any audit or dispatch). A
//! reach tool is reachable only from a chat run that carries a server-side
//! binding (`ReachBinding`).

use super::tool::{ReachTool, Review};

static TOOLS: &[&dyn ReachTool] = &[
    &super::tools::AR_DRAFT_INVOICE,
    &super::tools::AP_DRAFT_BILL,
    &super::tools::AR_DISPUTE_ITEM,
    &super::tools::MEMORY_REMEMBER,
    &super::tools::PARTY_CREATE,
    &super::tools::BANK_OPEN_ACCOUNT,
    &super::tools::SALES_CREATE_ORDER,
    &super::tools::PROCUREMENT_CREATE_REQUISITION,
    &super::tools::PROCUREMENT_CREATE_ORDER,
    &super::tools::EXPENSES_REGISTER_CLAIM,
    &super::tools::PAYABLES_REGISTER_BILL,
    &super::tools::PAYABLES_SUBMIT_BILL,
    &super::tools::EXPENSES_SUBMIT_CLAIM,
    &super::tools::AR_RECORD_PROMISE,
    &super::tools::PROCUREMENT_SUBMIT_ORDER,
    &super::tools::PROCUREMENT_SUBMIT_REQUISITION,
    &super::tools::SALES_INVOICE_ORDER,
    &super::tools::RECON_FIND_MATCHES,
    &super::tools::CLOSE_CHECK_READINESS,
    &super::tools::PAYABLES_HOLD_PAYMENT,
];

/// Every registered reach tool: draft invoice, draft bill, dispute an open
/// receivable, save a private note, add a customer or vendor, open a bank
/// account, raise a sales order, requisition or purchase order, register an
/// expense claim, and register a drafted bill. None posts or moves money.
pub fn all_tools() -> &'static [&'static dyn ReachTool] {
    TOOLS
}

/// The registered tool named `name`, if any.
pub fn find(name: &str) -> Option<&'static dyn ReachTool> {
    all_tools().iter().copied().find(|t| t.name() == name)
}

/// Is `name` a registered reach tool?
pub fn is_reach_tool(name: &str) -> bool {
    find(name).is_some()
}

/// The review class of the operation `op`: `Review::Always` when any registered
/// tool that runs it is never allowed without a person, else `Review::Policy`
/// (the class of every operation that is not a reach tool, the journal path
/// included).
pub fn review_for_op(op: &str) -> Review {
    if all_tools()
        .iter()
        .any(|t| t.op() == op && t.review() == Review::Always)
    {
        Review::Always
    } else {
        Review::Policy
    }
}
