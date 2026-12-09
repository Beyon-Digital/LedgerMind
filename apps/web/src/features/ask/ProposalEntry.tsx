//! A proposal kept in the thread: what Copilot proposed, in words, and how it
//! ended. The change is read from the stored preview, or from the arguments the
//! tool call was made with when no preview was kept.

import { Check, CircleAlert, Clock, ShieldCheck, X, type LucideIcon } from "@finops/ui/icons";
import { readableView } from "@finops/api-client";
import { Confirmation } from "@finops/ui/ai-elements";
import { Badge } from "@finops/ui/primitives";

import type { ConversationDetail, CopilotProposal } from "../../lib/copilot-api";
import { Link } from "../../lib/router";
import { ProposalSummary } from "./ProposalSummary";
import { toolTitle } from "./thread-model";
import { useProposalDetails } from "./useProposalDetails";

interface Outcome {
  label: string;
  icon: LucideIcon;
  tone: "neutral" | "success" | "danger";
}

/** How a proposal stands, in the words a person uses. */
export function proposalOutcome(proposal: CopilotProposal, now = Date.now()): Outcome {
  switch (proposal.status) {
    case "executed":
      return { label: "Applied", icon: Check, tone: "success" };
    case "approved":
    case "executing":
      return { label: "Approved", icon: Check, tone: "neutral" };
    case "rejected":
      return { label: "Rejected", icon: X, tone: "neutral" };
    case "expired":
      return { label: "Expired", icon: Clock, tone: "neutral" };
    case "stale":
      return { label: "Out of date", icon: Clock, tone: "neutral" };
    case "failed":
      return { label: "Couldn’t be applied", icon: CircleAlert, tone: "danger" };
    case "execution_unknown":
      return { label: "Outcome unknown", icon: CircleAlert, tone: "danger" };
    default:
      return proposal.expires_at && Date.parse(proposal.expires_at) < now
        ? { label: "Expired", icon: Clock, tone: "neutral" }
        : { label: "Waiting for review", icon: ShieldCheck, tone: "neutral" };
  }
}

export function ProposalEntryCard({
  proposal,
  conversation,
  refresh,
}: {
  proposal: CopilotProposal;
  conversation: ConversationDetail | undefined;
  refresh: () => void;
}): React.JSX.Element {
  const details = useProposalDetails(
    {
      proposalId: proposal.id,
      tool: proposal.tool,
      toolCallId: proposal.tool_call_id,
      preview: proposal.preview,
    },
    conversation,
    proposal.run_id,
    refresh,
  );
  const outcome = proposalOutcome(proposal);
  const headline =
    details.view?.headline ?? readableView(proposal.preview)?.headline ?? toolTitle(proposal.tool);
  return (
    <Confirmation aria-label={`Proposed change, ${outcome.label}`}>
      <div className="flex flex-wrap items-start justify-between gap-2">
        <p className="m-0 flex min-w-0 items-start gap-2 text-sm font-medium text-text">
          <outcome.icon aria-hidden="true" className="mt-0.5 size-4 shrink-0 stroke-icon" />
          <span className="min-w-0 break-words">{headline}</span>
        </p>
        <Badge tone={outcome.tone}>{outcome.label}</Badge>
      </div>
      {details.view ? <ProposalSummary view={details.view} /> : null}
      <Link
        href={`/app/ask/proposal?run=${encodeURIComponent(proposal.run_id)}`}
        className="self-start text-sm"
      >
        {outcome.label === "Waiting for review" ? "Review" : "View"}
      </Link>
    </Confirmation>
  );
}
