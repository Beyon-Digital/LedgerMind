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
import { Badge, Divider, EmptyState, PageHeader, Text } from "@finops/ui";

import {
  TERMINAL_RUN_STATUSES,
  useCopilotRun,
  useResolveProposal,
  useRunEvents,
} from "../../lib/copilot-hooks";
import { Link, navigate, replace, useSearch } from "../../lib/router";
import { Card, ErrorState } from "../common/States";
import { DecisionKv, DecisionScaffold } from "../common/DecisionScaffold";
import { ReadablePreview, readablePreview } from "./ReadablePreview";

function useRunParam(): string | null {
  return new URLSearchParams(useSearch()).get("run");
}

/** Extract `{proposal_id, tool, tool_call_id, preview}` from an
 * approval-carrying event. */
function proposalFromEvent(
  event: CopilotRunEvent,
): { proposalId: string; tool: string; toolCallId: string | null; preview: unknown } | null {
  if (!/(approval|proposal)/i.test(event.event_type)) return null;
  const data = (event.data ?? {}) as Record<string, unknown>;
  const id = data.proposal_id ?? data.id;
  if (typeof id !== "string") return null;
  const tool = typeof data.tool === "string" ? data.tool : "proposed action";
  const callId = typeof data.tool_call_id === "string" ? data.tool_call_id : null;
  const preview = data.payload ?? data.proposal ?? data.preview ?? null;
  return { proposalId: id, tool, toolCallId: callId, preview };
}

const RESOLVED_PROPOSAL_EVENT = /^proposal\.(approved|rejected|expired|executed)/i;

/** First proposal id on the stream with no resolution event yet. */
function pendingProposal(events: CopilotRunEvent[]): {
  proposalId: string;
  tool: string;
  toolCallId: string | null;
  preview: unknown;
} | null {
  const resolved = new Set<string>();
  for (const event of events) {
    if (RESOLVED_PROPOSAL_EVENT.test(event.event_type)) {
      const p = proposalFromEvent(event);
      if (p) resolved.add(p.proposalId);
    }
  }
  for (const event of events) {
    const p = proposalFromEvent(event);
    if (p && !resolved.has(p.proposalId)) return p;
  }
  return null;
}

function lastResolution(events: CopilotRunEvent[]): string | null {
  for (let i = events.length - 1; i >= 0; i--) {
    const e = events[i];
    if (e && RESOLVED_PROPOSAL_EVENT.test(e.event_type)) return e.event_type;
  }
  return null;
}

function prettyPreview(preview: unknown): string | null {
  if (preview === null || preview === undefined) return null;
  try {
    return JSON.stringify(preview, null, 2);
  } catch {
    return null;
  }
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

  const pending = useMemo(() => pendingProposal(stream.events), [stream.events]);
  const resolution = lastResolution(stream.events);

  useEffect(() => {
    if (!runId) return;
    if (resolution === "proposal.executed" || run.data?.run.status === "completed") {
      replace(`/app/ask/result?run=${encodeURIComponent(runId)}`);
    }
  }, [resolution, run.data?.run.status, runId]);

  if (!runId) {
    return (
      <div className="lm-page">
        <PageHeader title="Approve the proposal" />
        <Card>
          <EmptyState
            icon="sparkles"
            title="No run selected"
            body="Proposals open here from an Ask run that is waiting on approval."
            action={<Link href={backToChat}>Back to Ask</Link>}
          />
        </Card>
      </div>
    );
  }
  if (run.error) {
    return (
      <div className="lm-page">
        <PageHeader title="Approve the proposal" />
        <ErrorState error={run.error} onRetry={() => run.refetch()} />
      </div>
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

  return (
    <div className="lm-page">
      <PageHeader
        title="Approve the proposal"
        subtitle="Ask staged this change — it does not run until you approve it."
      />
      {pending ? (
        <DecisionScaffold
          title={readablePreview(pending.preview)?.headline ?? pending.tool}
          body="Check the details below. Your approval applies this proposed change."
          status="Awaiting approval"
          statusTone="warning"
          notice={
            decisionError
              ? { tone: "danger", title: "Decision not recorded", body: decisionError }
              : null
          }
          actions={[
            {
              label: "Back to Ask",
              onPress: () => navigate(backToChat),
              variant: "ghost",
            },
            {
              label: "Reject",
              onPress: () => {
                setDecisionError(null);
                reject.mutate(pending.proposalId, {
                  onError: (e) =>
                    setDecisionError(e instanceof Error ? e.message : "Reject failed."),
                });
              },
              variant: "danger",
              disabled: approve.isPending || reject.isPending,
              loading: reject.isPending,
            },
            {
              label: "Approve & run",
              onPress: () => {
                setDecisionError(null);
                approve.mutate(pending.proposalId, {
                  onError: (e) =>
                    setDecisionError(e instanceof Error ? e.message : "Approve failed."),
                });
              },
              variant: "primary",
              disabled: approve.isPending || reject.isPending,
              loading: approve.isPending,
            },
          ]}
        >
          <div style={{ display: "flex", gap: 24, flexWrap: "wrap", marginTop: 14 }}>
            <DecisionKv label="Tool" value={pending.tool} />
            {pending.toolCallId ? (
              <DecisionKv
                label="Tool call"
                value={
                  <Text variant="small" color="primary" className="fu-mono">
                    {pending.toolCallId}
                  </Text>
                }
              />
            ) : null}
            <DecisionKv
              label="Proposal"
              value={
                <Text variant="small" color="tertiary" className="fu-mono">
                  {pending.proposalId}
                </Text>
              }
            />
          </div>
          {readablePreview(pending.preview) ? (
            <>
              <Divider style={{ margin: "14px 0" }} />
              <ReadablePreview
                preview={
                  readablePreview(pending.preview) as NonNullable<
                    ReturnType<typeof readablePreview>
                  >
                }
              />
            </>
          ) : prettyPreview(pending.preview) ? (
            <>
              <Divider style={{ margin: "14px 0" }} />
              <Text variant="small" color="tertiary" style={{ display: "block", marginBottom: 6 }}>
                Staged payload
              </Text>
              <pre
                className="fu-mono"
                style={{
                  fontSize: 12,
                  padding: 12,
                  borderRadius: 8,
                  background: "var(--lm-surface-secondary)",
                  overflow: "auto",
                  maxHeight: 260,
                  margin: 0,
                }}
              >
                {prettyPreview(pending.preview)}
              </pre>
            </>
          ) : null}
        </DecisionScaffold>
      ) : (
        <Card>
          {resolvedLabel ? (
            <>
              <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
                <Text variant="heading" color="primary">
                  Proposal {resolvedLabel.toLowerCase()}
                </Text>
                <Badge tone={resolvedLabel === "Approved" ? "success" : "neutral"}>
                  {resolvedLabel}
                </Badge>
              </div>
              <div style={{ marginTop: 12 }}>
                <Link href={`/app/ask/result?run=${runId}`}>
                  <Text variant="small" color="accent">
                    See the run result
                  </Text>
                </Link>
              </div>
            </>
          ) : (
            <EmptyState
              icon="sparkles"
              title="Waiting for a proposal"
              body={
                stream.error
                  ? "The run stream disconnected — reopen from Ask to resume."
                  : "The run hasn't staged anything yet. This page updates as its events arrive."
              }
              action={<Link href={backToChat}>Back to Ask</Link>}
            />
          )}
        </Card>
      )}
    </div>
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
      <div className="lm-page">
        <PageHeader title="Result" />
        <Card>
          <EmptyState
            icon="sparkles"
            title="No run selected"
            action={<Link href={backToChat}>Back to Ask</Link>}
          />
        </Card>
      </div>
    );
  }
  if (run.error) {
    return (
      <div className="lm-page">
        <PageHeader title="Result" />
        <ErrorState error={run.error} onRetry={() => run.refetch()} />
      </div>
    );
  }

  const status = run.data?.run.status ?? null;
  const done = status !== null && TERMINAL_RUN_STATUSES.has(status);
  const answerEvents = stream.events.filter((e) => /message|answer|output/i.test(e.event_type));
  const last = answerEvents[answerEvents.length - 1];
  const answerText =
    last && last.data && typeof last.data === "object"
      ? ((last.data as Record<string, unknown>).content ??
        (last.data as Record<string, unknown>).text ??
        null)
      : null;

  return (
    <div className="lm-page">
      <PageHeader
        title="Result"
        subtitle={
          done
            ? "The run finished — this is the verified outcome."
            : "The run is still working — results appear when it settles."
        }
      />
      <Card style={{ marginTop: 8 }}>
        <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
          <Text variant="heading" color="primary">
            {status === "completed"
              ? "Done"
              : status === "cancelled"
                ? "Cancelled"
                : status === "failed"
                  ? "Failed"
                  : "Running"}
          </Text>
          {status ? (
            <Badge
              tone={status === "completed" ? "success" : status === "failed" ? "danger" : "neutral"}
            >
              {status}
            </Badge>
          ) : null}
        </div>
        {typeof answerText === "string" && answerText ? (
          <Text
            variant="body"
            color="primary"
            style={{ display: "block", marginTop: 12, whiteSpace: "pre-wrap" }}
          >
            {answerText}
          </Text>
        ) : done ? (
          <Text variant="body" color="secondary" style={{ display: "block", marginTop: 12 }}>
            The run finished without a text answer — its full event stream is on the conversation.
          </Text>
        ) : (
          <Text variant="body" color="secondary" style={{ display: "block", marginTop: 12 }}>
            Still working…
          </Text>
        )}
        <div style={{ marginTop: 12 }}>
          <Link href={backToChat}>
            <Text variant="small" color="accent">
              Back to Ask
            </Text>
          </Link>
        </div>
      </Card>
    </div>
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
    <div className="lm-page">
      <PageHeader
        title="Response stopped"
        subtitle="Check the recorded outcome of any approved changes."
      />
      <Card style={{ marginTop: 8 }}>
        <EmptyState
          icon="close"
          title={status === "cancelled" ? "Copilot stopped" : "Checking response status"}
          body={
            status === "cancelled"
              ? "This response is cancelled. Any change already approved may have completed; its recorded result remains in the conversation."
              : "This run's cancellation is still settling — check the conversation for the verified state."
          }
          action={<Link href={backToChat}>Back to Ask</Link>}
        />
      </Card>
    </div>
  );
}

export default AskProposalPage;
