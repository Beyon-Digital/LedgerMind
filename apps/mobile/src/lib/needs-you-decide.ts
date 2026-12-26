//! Needs you: the writes behind a row. The server decides what waits for a
//! person and how it can be decided (`reads/workflow/needs_you`); this module
//! runs the deciding path the row names. A path this client does not know is
//! never guessed at, and a held AI approval has no approve: the server offers
//! only its reject. Mirrors the web `decisions.ts`.

import {
  copilotApi,
  financeV2Api,
  type CallOptions,
  type NeedAction,
  type NeedItem,
} from "@finops/api-client";

import { attemptKey, decide } from "./attempt-key";
import { decideBill } from "./money-out";
import { ensureSucceeded } from "./surface-commands";

export type Verdict = "APPROVE" | "REJECT";

const OWN_PAGE = "This decision is made on its own page. Open it to continue.";

/** The deciding path of one action a row names. */
async function runAction(
  action: NeedAction,
  verdict: Verdict,
  options: CallOptions,
): Promise<void> {
  switch (action.via) {
    case "workflow.approval.decide": {
      const payload = {
        approval_id: action.id,
        decision: verdict,
        reason: null,
      };
      ensureSucceeded(
        await decide("workflow.approval.decide", payload, (key) =>
          financeV2Api.commandWithRecovery(
            "workflow.approval.decide",
            payload,
            key,
            options,
          ),
        ),
      );
      return;
    }
    case "payables.bill.decide": {
      ensureSucceeded(
        await decideBill(
          action.id,
          verdict,
          null,
          attemptKey("tasks-bill-decide"),
          options,
        ),
      );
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
      ensureSucceeded(
        await financeV2Api.agentSuggestionReject(
          { suggestion_id: action.id },
          attemptKey("tasks-suggestion-reject"),
          options,
        ),
      );
      return;
    }
    default:
      throw new Error(OWN_PAGE);
  }
}

/** Approve or reject a row from the list, through the path the server named. */
export async function decideNeed(
  item: NeedItem,
  verdict: Verdict,
  options: CallOptions = {},
): Promise<void> {
  const decide = item.decide;
  if (decide.kind === "inline") {
    return runAction(
      verdict === "APPROVE" ? decide.approve : decide.reject,
      verdict,
      options,
    );
  }
  if (decide.kind === "reject_only" && verdict === "REJECT") {
    return runAction(decide.reject, verdict, options);
  }
  throw new Error(OWN_PAGE);
}
