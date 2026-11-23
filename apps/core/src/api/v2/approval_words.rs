//! The approval reads with their words (AI-first surface, requirements 3.1 and
//! 3.4): `get_approval` and `list_approvals` add `readable` (the stored readable
//! change of an AI write) and `rule` (the rule that allowed, held or refused it,
//! in words) to each approval row. Both are `null` for an approval that is not
//! an AI write. The rule is derived here, at read time, from the recorded policy
//! decision; it is for people only and never reaches a model.

use serde_json::Value;

use crate::api::v2::rows::RowJson;
use crate::db::DbRegistry;
use crate::finance::authorization::ResolvedExecutionContext;
use crate::finance::copilot::readable;
use crate::finance::workflow::error::WorkflowError;
use crate::finance::workflow::service;
use crate::finance::workflow::types::ApprovalRow;

/// Approval rows as wire JSON with `readable` and `rule` added.
pub async fn annotate(
    registry: &DbRegistry,
    ctx: &ResolvedExecutionContext,
    rows: Vec<ApprovalRow>,
) -> Result<Vec<Value>, WorkflowError> {
    let ids: Vec<_> = rows
        .iter()
        .filter(|r| readable::is_ai_approval(r))
        .filter_map(readable::decision_id_of)
        .collect();
    let words = if ids.is_empty() {
        None
    } else {
        Some(service::decision_words(registry, ctx, ids).await?)
    };
    Ok(rows
        .into_iter()
        .map(|row| {
            let decision = words
                .as_ref()
                .zip(readable::decision_id_of(&row))
                .and_then(|(w, id)| w.decisions.get(&id));
            let rules = decision
                .and_then(|d| d.policy_set_id)
                .and_then(|set| words.as_ref().and_then(|w| w.rules.get(&set)))
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let (readable, rule) = readable::approval_words(&row, decision, rules);
            let mut json = row.into_json();
            if let Value::Object(o) = &mut json {
                o.insert("readable".to_string(), readable);
                o.insert("rule".to_string(), rule);
            }
            json
        })
        .collect())
}

#[cfg(test)]
mod tests {
    /// The two approval reads are generated handlers with one hand-wired call
    /// each. A regeneration that drops it would serve `readable` and `rule` as
    /// absent to every client, so the source is checked here.
    #[test]
    fn both_approval_reads_pass_their_rows_through_annotate() {
        let source = include_str!("domains/workflow.rs");
        for handler in ["r_workflow_get_approval", "r_workflow_list_approvals"] {
            let start = source
                .find(&format!("async fn {handler}("))
                .unwrap_or_else(|| panic!("{handler} is missing"));
            let body = &source[start..];
            let end = body[1..].find("\nasync fn ").map_or(body.len(), |i| i + 1);
            assert!(
                body[..end].contains("approval_words::annotate("),
                "{handler} no longer adds readable and rule to its approvals"
            );
        }
    }

    /// The decide command is a generated handler with one hand-wired call: a
    /// regeneration that restored `decide_approval` would let a held AI approval
    /// be approved with nothing to run it (requirement 2.9).
    #[test]
    fn the_decide_command_goes_through_the_held_ai_guard() {
        let source = include_str!("domains/workflow.rs");
        let start = source
            .find("async fn c_workflow_approval_decide(")
            .expect("c_workflow_approval_decide is missing");
        let body = &source[start..];
        let end = body[1..].find("\nasync fn ").map_or(body.len(), |i| i + 1);
        let body = &body[..end];
        assert!(body.contains("service::decide_approval_command("));
        assert!(!body.contains("service::decide_approval("));
    }
}
