//! What a chat proposal waiting in a list would change: the list item carries no
//! readable change, so it is worded from the chat and its latest run, the same
//! way the chat's own card words it.

import { useEffect, useMemo } from "react";
import { InlineError, Skeleton } from "@finops/ui/primitives";

import { useCopilotConversation, useRunEvents } from "../../lib/copilot-hooks";
import { ProposalSummary } from "./ProposalSummary";
import { pendingProposal, useProposalDetails } from "./useProposalDetails";

export function ChatProposalChange({
  proposalId,
  conversationId,
  onHeadline,
}: {
  proposalId: string;
  conversationId: string;
  /** The change's own title, once it can be read. */
  onHeadline: (headline: string | null) => void;
}): React.JSX.Element | null {
  const conversation = useCopilotConversation(conversationId);
  const runId =
    [...(conversation.data?.messages ?? [])].reverse().find((message) => message.run_id)?.run_id ??
    null;
  const stream = useRunEvents(runId);
  const proposal = useMemo(() => {
    const pending = pendingProposal(stream.events);
    return pending?.proposalId === proposalId ? pending : null;
  }, [stream.events, proposalId]);
  const details = useProposalDetails(
    proposal,
    conversation.data,
    runId,
    () => void conversation.refetch(),
  );
  const headline = details.view?.headline ?? null;
  useEffect(() => onHeadline(headline), [headline, onHeadline]);

  if (details.view) {
    return (
      <div className="flex flex-col gap-2">
        <ProposalSummary view={details.view} />
        {details.problem ? <InlineError message={details.problem} /> : null}
      </div>
    );
  }
  return conversation.isLoading || details.loading ? (
    <div role="status" aria-label="Loading the change">
      <Skeleton className="h-10" />
    </div>
  ) : null;
}
