//! Everything a person needs beside a proposal: the change in words, what they
//! asked for, the chat it came from and the records they pointed at.

import { useEffect } from "react";
import { useQuery } from "@tanstack/react-query";
import { readableView, type CopilotRunEvent, type ReadableView } from "@finops/api-client";

import { accountingApi } from "../../lib/accounting-api";
import type { ConversationDetail } from "../../lib/copilot-api";
import { listBookAccounts, usePrimaryBook } from "../../lib/finance";
import { getEntityProfile } from "../../lib/preferences";
import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { describeProposal, postingProblem, toolArguments, type BookNames } from "./proposalWords";
import { contextRefsOf, messageText, RESOLVED_PROPOSAL_EVENT } from "./thread-model";

export interface PendingProposal {
  proposalId: string;
  tool: string;
  toolCallId: string | null;
  preview: unknown;
}

/** `{proposal_id, tool, tool_call_id, preview}` from an approval-carrying event. */
function proposalFromEvent(event: CopilotRunEvent): PendingProposal | null {
  if (!/(approval|proposal)/i.test(event.event_type)) return null;
  const data = (event.data ?? {}) as Record<string, unknown>;
  const id = data.proposal_id ?? data.id;
  if (typeof id !== "string") return null;
  return {
    proposalId: id,
    tool: typeof data.tool === "string" ? data.tool : "proposed_change",
    toolCallId: typeof data.tool_call_id === "string" ? data.tool_call_id : null,
    preview: data.payload ?? data.proposal ?? data.preview ?? null,
  };
}

/** The first proposal on the stream with no resolution event yet, with whatever
 * later events about it added. */
export function pendingProposal(events: CopilotRunEvent[]): PendingProposal | null {
  const resolved = new Set<string>();
  for (const event of events) {
    const proposal = RESOLVED_PROPOSAL_EVENT.test(event.event_type)
      ? proposalFromEvent(event)
      : null;
    if (proposal) resolved.add(proposal.proposalId);
  }
  for (const event of events) {
    const proposal = proposalFromEvent(event);
    if (proposal && !resolved.has(proposal.proposalId)) return proposal;
  }
  return null;
}

/** The arguments the stored tool call will run with. */
function argumentsOf(conversation: ConversationDetail | undefined, toolCallId: string | null) {
  if (!toolCallId) return null;
  for (const message of conversation?.messages ?? []) {
    const content = message.content as Record<string, unknown> | null;
    if (content?.type === "tool_call" && content.tool_call_id === toolCallId) {
      return content.arguments ?? null;
    }
  }
  return null;
}

export interface ProposalDetails {
  view: ReadableView | null;
  /** Why approving would fail, when the books already show it. */
  problem: string | null;
  /** Names are still being read; show nothing rather than half a change. */
  loading: boolean;
  /** What the person asked for in the run that proposed this. */
  asked: string | null;
  chatTitle: string | null;
  /** Records the person referenced, by their titles. */
  records: string[];
}

export function useProposalDetails(
  proposal: PendingProposal | null,
  conversation: ConversationDetail | undefined,
  runId: string | null,
  /** Read the conversation again: it was fetched before this proposal was stored. */
  refresh: () => void,
): ProposalDetails {
  const tenant = useActiveTenant();
  const served = proposal ? readableView(proposal.preview) : null;
  // Read even when the server worded the change: they say whether it can post.
  const args = argumentsOf(conversation, proposal?.toolCallId ?? null);
  const parsed = toolArguments(args);
  const unread = !!proposal?.toolCallId && args === null && !!conversation;
  const unreadCall = unread ? proposal.toolCallId : null;
  useEffect(() => {
    if (unreadCall) refresh();
    // Once per call: `refresh` is a new function on every render.
  }, [unreadCall]);
  const needsAccounts = !!parsed && /journal|taxed|tax_code/.test(proposal?.tool ?? "");
  const fileId =
    proposal?.tool === "delete_media" && typeof parsed?.id === "string" ? parsed.id : null;

  const book = usePrimaryBook();
  const accounts = useQuery({
    queryKey: [...workspaceKeys.accounts(tenant, book.data ?? "none"), "names"],
    staleTime: stale.accounts,
    enabled: needsAccounts && !!book.data,
    queryFn: ({ signal }) => listBookAccounts(book.data!, { signal }),
  });
  const profile = useQuery({
    queryKey: workspaceKeys.entityProfile(tenant),
    staleTime: stale.tenants,
    enabled: needsAccounts,
    queryFn: ({ signal }) => getEntityProfile({ signal }),
  });
  const file = useQuery({
    queryKey: [...workspaceKeys.media(tenant), "one", fileId],
    staleTime: stale.media,
    enabled: !!fileId,
    queryFn: ({ signal }) => accountingApi.media(fileId!, { signal }),
  });

  const loading =
    (needsAccounts && (book.isLoading || accounts.isLoading || profile.isLoading)) ||
    (!!fileId && file.isLoading);
  const names: BookNames = {
    accounts: accounts.data
      ? new Map(accounts.data.map((a) => [a.account_number, a.account_name]))
      : null,
    currency: profile.data?.functional_currency || null,
    fileName: file.data?.original_filename ?? null,
  };
  const view =
    served ?? (proposal && !loading ? describeProposal(proposal.tool, args, names) : null);

  const own = (conversation?.messages ?? []).filter(
    (message) => message.run_id === runId && message.role === "user",
  );
  const asked = own.map((message) => messageText(message.content)).find(Boolean) ?? null;
  return {
    view,
    problem: proposal ? postingProblem(proposal.tool, args, names) : null,
    loading,
    asked,
    chatTitle: conversation?.conversation.title ?? null,
    records: own
      .flatMap((message) => contextRefsOf(message.context_refs))
      .flatMap((ref) => (ref.label ? [ref.label] : [])),
  };
}
