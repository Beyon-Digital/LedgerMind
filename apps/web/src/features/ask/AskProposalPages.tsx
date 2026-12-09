//! Ask proposal surfaces (UX v2.0.1 Phase 4):
//!   screen.ask-proposal  (`/app/ask/proposal?run=<id>`)  — decision: a staged
//!       write waiting for approval. Proposals NEVER auto-execute; the
//!       decision routes through `copilotApi.proposals/{id}/approve|reject`,
//!       the documented command gate — not a second write path.
//!   screen.ask-result    (`/app/ask/result?run=<id>`)    — conversation:
//!       verified result. The run finished with a terminal event/row; the
//!       answer is what the stream said, not what we hope happened.
//!   screen.ask-cancelled (`/app/ask/cancelled?run=<id>`) — conversation:
//!       cancelled before effect. Nothing was written; the run row + stream
//!       prove it.
//!
//! There is no `GET /proposals/{id}` read — proposals surface only on the run
//! event stream (`*.approval_required` / `run.awaiting_approval` carry
//! proposal_id/tool/tool_call_id + the payload preview). The pages key off
//! the run id and read the stream.

import { useEffect, useMemo, useState } from "react";
import type { CopilotRunEvent } from "@finops/api-client";
import {
  Confirmation,
  ConfirmationActions,
  ConfirmationOutcomeMark,
  Markdown,
} from "@finops/ui/ai-elements";
import { PageHeader } from "@finops/ui";
import { Badge, Button, EmptyState, IconChip, InlineError, Skeleton } from "@finops/ui/primitives";

import {
  TERMINAL_RUN_STATUSES,
  useCopilotConversation,
  useCopilotRun,
  useResolveProposal,
  useRunEvents,
} from "../../lib/copilot-hooks";
import { Link, replace, useSearch } from "../../lib/router";
import { queryError } from "../../lib/ui-hooks";
import { NoReadableChange, ReadablePreview } from "./ReadablePreview";
import { RESOLVED_PROPOSAL_EVENT, streamedText, toolTitle } from "./thread-model";
import { pendingProposal, useProposalDetails, type ProposalDetails } from "./useProposalDetails";

/** The frame the three run pages share. */
function RunPage({
  title,
  children,
}: {
  title: string;
  children: React.ReactNode;
}): React.JSX.Element {
  return (
    <div className="font-spec mx-auto flex w-full max-w-reading flex-col gap-6 text-text">
      <PageHeader title={title} />
      {children}
    </div>
  );
}

function BackToChat({ href }: { href: string }): React.JSX.Element {
  return (
    <Button asChild className="self-start">
      <Link href={href}>Back to chat</Link>
    </Button>
  );
}

function RunError({ error, onRetry }: { error: unknown; onRetry: () => void }) {
  return (
    <InlineError
      message={`The run could not load. ${queryError(error)}`}
      action={
        <Button size="compact" onClick={onRetry}>
          Try again
        </Button>
      }
    />
  );
}

function useRunParam(): string | null {
  return new URLSearchParams(useSearch()).get("run");
}

/** Where the proposal came from, by the titles a person knows. */
function ProposalContext({
  details,
  chatHref,
}: {
  details: ProposalDetails;
  chatHref: string;
}): React.JSX.Element | null {
  const { asked, chatTitle, records } = details;
  if (!asked && !chatTitle && records.length === 0) return null;
  return (
    <dl className="m-0 grid grid-cols-1 gap-x-4 gap-y-1 border-t border-border pt-3 text-sm sm:grid-cols-4">
      {asked ? (
        <>
          <dt className="text-text-2">You asked</dt>
          <dd className="m-0 line-clamp-3 break-words text-text sm:col-span-3">{asked}</dd>
        </>
      ) : null}
      {records.length > 0 ? (
        <>
          <dt className="text-text-2">About</dt>
          <dd className="m-0 break-words text-text sm:col-span-3">{records.join(", ")}</dd>
        </>
      ) : null}
      {chatTitle ? (
        <>
          <dt className="text-text-2">Chat</dt>
          <dd className="m-0 truncate sm:col-span-3">
            <Link href={chatHref}>{chatTitle}</Link>
          </dd>
        </>
      ) : null}
    </dl>
  );
}

function lastResolution(events: CopilotRunEvent[]): string | null {
  for (let i = events.length - 1; i >= 0; i--) {
    const e = events[i];
    if (e && RESOLVED_PROPOSAL_EVENT.test(e.event_type)) return e.event_type;
  }
  return null;
}

export function AskProposalPage(): React.JSX.Element {
  const runId = useRunParam();
  const run = useCopilotRun(runId);
  const backToChat = run.data?.run.conversation_id
    ? `/app/ask?conversation=${encodeURIComponent(run.data.run.conversation_id)}`
    : "/app/ask";
  const stream = useRunEvents(runId);
  const { approve, reject } = useResolveProposal(runId);
  const [decisionError, setDecisionError] = useState<string | null>(null);
  const conversation = useCopilotConversation(run.data?.run.conversation_id ?? null);

  const pending = useMemo(() => pendingProposal(stream.events), [stream.events]);
  const details = useProposalDetails(
    pending,
    conversation.data,
    runId,
    () => void conversation.refetch(),
  );
  const resolution = lastResolution(stream.events);

  useEffect(() => {
    if (!runId) return;
    if (resolution === "proposal.executed" || run.data?.run.status === "completed") {
      replace(`/app/ask/result?run=${encodeURIComponent(runId)}`);
    }
  }, [resolution, run.data?.run.status, runId]);

  if (!runId) {
    return (
      <RunPage title="Approve the proposal">
        <EmptyState
          icon="message"
          message="No run selected."
          action={<BackToChat href={backToChat} />}
        />
      </RunPage>
    );
  }
  if (run.error) {
    return (
      <RunPage title="Approve the proposal">
        <RunError error={run.error} onRetry={() => void run.refetch()} />
      </RunPage>
    );
  }

  const status = run.data?.run.status;
  const resolvedLabel =
    resolution === "proposal.rejected"
      ? "Rejected"
      : resolution === "proposal.expired"
        ? "Expired"
        : resolution === "proposal.executed" || resolution === "proposal.approved"
          ? "Approved"
          : status === "cancelled"
            ? "Cancelled"
            : null;
  const deciding = approve.isPending || reject.isPending;

  return (
    <RunPage title="Approve the proposal">
      {pending ? (
        <Confirmation aria-label="Proposed change">
          <div className="flex flex-wrap items-start justify-between gap-2">
            <h2 className="min-w-0 break-words text-xl font-semibold">
              {details.view?.headline ?? toolTitle(pending.tool)}
            </h2>
            <Badge>Awaiting approval</Badge>
          </div>
          {details.view ? (
            <ReadablePreview preview={details.view} showHeadline={false} />
          ) : details.loading ? (
            <div role="status" aria-label="Loading the change" className="flex flex-col gap-2">
              <Skeleton className="h-10" />
              <Skeleton className="h-16" />
            </div>
          ) : (
            <NoReadableChange technical={pending.preview} />
          )}
          {details.problem ? (
            <InlineError
              message={details.problem}
              action={
                <Button asChild size="compact">
                  <Link href="/app/tools/accounting">Open accounts</Link>
                </Button>
              }
            />
          ) : null}
          <ProposalContext details={details} chatHref={backToChat} />
          {decisionError ? (
            <InlineError message={`Decision not recorded. ${decisionError}`} />
          ) : null}
          <ConfirmationActions>
            <Button
              variant="primary"
              // Not before the change can be read.
              pending={approve.isPending}
              disabled={(deciding && !approve.isPending) || details.loading}
              onClick={() => {
                setDecisionError(null);
                approve.mutate(pending.proposalId, {
                  onError: (e) =>
                    setDecisionError(e instanceof Error ? e.message : "Approve failed."),
                });
              }}
            >
              Approve & run
            </Button>
            <Button
              variant="destructive"
              pending={reject.isPending}
              disabled={deciding && !reject.isPending}
              onClick={() => {
                setDecisionError(null);
                reject.mutate(pending.proposalId, {
                  onError: (e) =>
                    setDecisionError(e instanceof Error ? e.message : "Reject failed."),
                });
              }}
            >
              Reject
            </Button>
          </ConfirmationActions>
        </Confirmation>
      ) : resolvedLabel ? (
        <Confirmation
          decided={
            resolvedLabel === "Approved"
              ? "approved"
              : resolvedLabel === "Rejected"
                ? "rejected"
                : undefined
          }
        >
          <div className="flex flex-wrap items-center gap-3">
            {resolvedLabel === "Approved" || resolvedLabel === "Rejected" ? (
              <ConfirmationOutcomeMark
                decided={resolvedLabel === "Approved" ? "approved" : "rejected"}
              />
            ) : null}
            <h2 className="text-xl font-semibold">Proposal {resolvedLabel.toLowerCase()}</h2>
            <Badge tone={resolvedLabel === "Approved" ? "success" : "neutral"}>
              {resolvedLabel}
            </Badge>
          </div>
          <ConfirmationActions>
            <Button asChild>
              <Link href={`/app/ask/result?run=${runId}`}>See the run result</Link>
            </Button>
          </ConfirmationActions>
        </Confirmation>
      ) : (
        <EmptyState
          icon={stream.error ? "warning" : "clock"}
          message={stream.error ? "Run disconnected. Reopen the chat." : "Waiting for a proposal."}
          action={<BackToChat href={backToChat} />}
        />
      )}
    </RunPage>
  );
}

/** Screen.ask-result — the run's verified terminal state. */
export function AskResultPage(): React.JSX.Element {
  const runId = useRunParam();
  const run = useCopilotRun(runId);
  const backToChat = run.data?.run.conversation_id
    ? `/app/ask?conversation=${encodeURIComponent(run.data.run.conversation_id)}`
    : "/app/ask";
  const stream = useRunEvents(runId);

  if (!runId) {
    return (
      <RunPage title="Result">
        <EmptyState
          icon="message"
          message="No run selected."
          action={<BackToChat href={backToChat} />}
        />
      </RunPage>
    );
  }
  if (run.error) {
    return (
      <RunPage title="Result">
        <RunError error={run.error} onRetry={() => void run.refetch()} />
      </RunPage>
    );
  }

  const status = run.data?.run.status ?? null;
  const done = status !== null && TERMINAL_RUN_STATUSES.has(status);
  // The answer is the text the run streamed; `message.completed` carries none.
  const answerText = done ? streamedText(stream.events) : "";

  return (
    <RunPage title="Result">
      <div className="flex flex-col gap-3">
        <div className="flex flex-wrap items-center gap-3">
          <IconChip
            icon={
              status === "completed"
                ? "check"
                : status === "cancelled"
                  ? "close"
                  : status === "failed"
                    ? "warning"
                    : "clock"
            }
            tone={status === "completed" ? "success" : status === "failed" ? "danger" : "muted"}
          />
          <h2 className="text-xl font-semibold">
            {status === "completed"
              ? "Done"
              : status === "cancelled"
                ? "Cancelled"
                : status === "failed"
                  ? "Failed"
                  : "Running"}
          </h2>
          {status ? (
            <Badge
              tone={status === "completed" ? "success" : status === "failed" ? "danger" : "neutral"}
            >
              {status}
            </Badge>
          ) : null}
        </div>
        {answerText ? (
          <Markdown>{answerText}</Markdown>
        ) : done ? (
          <p className="text-base text-text-2">No text answer.</p>
        ) : (
          <Skeleton className="h-16" />
        )}
      </div>
      <BackToChat href={backToChat} />
    </RunPage>
  );
}

/** Screen.ask-cancelled — show recorded cancellation without inferring financial effects. */
export function AskCancelledPage(): React.JSX.Element {
  const runId = useRunParam();
  const run = useCopilotRun(runId);
  const backToChat = run.data?.run.conversation_id
    ? `/app/ask?conversation=${encodeURIComponent(run.data.run.conversation_id)}`
    : "/app/ask";
  const status = run.data?.run.status ?? null;

  return (
    <RunPage title="Response stopped">
      <h2 className="text-xl font-semibold">
        {status === "cancelled" ? "Copilot stopped" : "Checking response status"}
      </h2>
      <EmptyState
        icon={status === "cancelled" ? "close" : "clock"}
        message={
          status === "cancelled"
            ? "Approved changes may have completed."
            : "Cancellation is still settling."
        }
        action={<BackToChat href={backToChat} />}
      />
    </RunPage>
  );
}

export default AskProposalPage;
