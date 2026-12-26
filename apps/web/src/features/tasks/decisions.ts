//! Needs you: the writes behind a row.
//!
//! The server decides what waits for a person and how it can be decided
//! (`reads/workflow/needs_you`); this module runs the deciding path the row
//! names. The words of a row are shared with the native app in
//! `@finops/api-client`. Money is a string end to end.

import { financeV2Api, type CallOptions, type NeedAction, type NeedItem } from "@finops/api-client";

import { copilotApi } from "../../lib/copilot-api";
import { decideBill } from "../money-out/api";
import { decideApproval, failureMessage, newAttemptKey, succeeded } from "../suite/api";

export type Verdict = "APPROVE" | "REJECT";

// ---------------------------------------------------------------------------
// writes
// ---------------------------------------------------------------------------

/** The deciding path of one action a row names. The server names the path
 * (`via`); a path this client does not know is never guessed at. */
async function runAction(
  action: NeedAction,
  verdict: Verdict,
  options: CallOptions,
): Promise<void> {
  switch (action.via) {
    case "workflow.approval.decide":
      await decideApproval(action.id, verdict, null, newAttemptKey("tasks-approval"), options);
      return;
    case "payables.bill.decide": {
      const result = await decideBill(
        action.id,
        verdict,
        null,
        newAttemptKey("tasks-bill-decide"),
        options,
      );
      if (!succeeded(result)) throw new Error(failureMessage(result));
      return;
    }
    case "copilot.proposal.approve":
      await copilotApi.approveProposal(action.id, options);
      return;
    case "copilot.proposal.reject":
      await copilotApi.rejectProposal(action.id, options);
      return;
    case "copilot.suggestion.accept":
      await copilotApi.acceptSuggestion(action.id, options);
      return;
    case "agent.suggestion.reject": {
      const result = await financeV2Api.agentSuggestionReject(
        { suggestion_id: action.id },
        newAttemptKey("tasks-suggestion-reject"),
        options,
      );
      if (!succeeded(result)) throw new Error(failureMessage(result));
      return;
    }
    default:
      throw new Error("This decision is made on its own page. Open it to continue.");
  }
}

/** Approve or reject a row from the list, through the path the server named.
 * A held AI approval has no approve: the server offers only its reject. */
export async function decideNeed(
  item: NeedItem,
  verdict: Verdict,
  options: CallOptions = {},
): Promise<void> {
  const decide = item.decide;
  if (decide.kind === "inline") {
    return runAction(verdict === "APPROVE" ? decide.approve : decide.reject, verdict, options);
  }
  if (decide.kind === "reject_only" && verdict === "REJECT") {
    return runAction(decide.reject, verdict, options);
  }
  throw new Error("This decision is made on its own page. Open it to continue.");
}
