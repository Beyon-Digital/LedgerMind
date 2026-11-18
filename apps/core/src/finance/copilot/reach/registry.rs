//! The reach tool registry: the AI-facing wrappers over commands.
//!
//! Deliberately SEPARATE from `copilot::tools::tool_specs()`: a reach tool is
//! not in the global tool list, so REST `tools/invoke`, MCP and
//! `GET /copilot/tools` cannot see or call one (`required_scope(name)` is
//! `None`, so `tools::invoke` answers Unknown before any audit or dispatch). A
//! reach tool is reachable only from a chat run that carries a server-side
//! binding (`ReachBinding`).

use super::tool::ReachTool;

/// Every registered reach tool. PR-E registers the first three.
pub fn all_tools() -> &'static [&'static dyn ReachTool] {
    &[]
}

/// The registered tool named `name`, if any.
pub fn find(name: &str) -> Option<&'static dyn ReachTool> {
    all_tools().iter().copied().find(|t| t.name() == name)
}

/// Is `name` a registered reach tool?
pub fn is_reach_tool(name: &str) -> bool {
    find(name).is_some()
}
