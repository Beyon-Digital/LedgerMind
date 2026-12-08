//! Ask proposal surfaces (native — mirrors features/ask/AskProposalPages):
//! `/ask/proposal?run=` (awaiting approval decision), `/ask/result?run=`
//! (verified result), `/ask/cancelled?run=` (cancelled before effect).
//! Proposals NEVER auto-execute — approve/reject routes through
//! `copilotApi.proposals/{id}/approve|reject` via useResolveProposal.

import React, { useMemo, useState } from "react";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import Animated, { FadeOut } from "react-native-reanimated";
import {
  Badge,
  Button,
  CardShell,
  CopilotApprovalCard,
  EmptyState,
  Kv,
  NText,
  Notice,
  ReadableChange,
  RowSkeleton,
  haptic,
  useReducedMotion,
  useTheme,
  type ApprovalDecision,
  IconChip,
} from "@finops/ui-native";
import { readableView, type CopilotRunEvent } from "@finops/api-client";

import {
  TERMINAL_RUN_STATUSES,
  useCopilotRun,
  useResolveProposal,
  useRunEvents,
} from "../../lib/copilot-hooks";
import { ScreenShell } from "../../components/shell";

function proposalFromEvent(event: CopilotRunEvent): {
  proposalId: string;
  tool: string;
  toolCallId: string | null;
  preview: unknown;
} | null {
  if (!/(approval|proposal)/i.test(event.event_type)) return null;
  const data = (event.data ?? {}) as Record<string, unknown>;
  const id = data.proposal_id ?? data.id;
  if (typeof id !== "string") return null;
  const tool = typeof data.tool === "string" ? data.tool : "proposed action";
  const callId =
    typeof data.tool_call_id === "string" ? data.tool_call_id : null;
  return {
    proposalId: id,
    tool,
    toolCallId: callId,
    preview: data.payload ?? data.proposal ?? data.preview ?? null,
  };
}

const RESOLVED_PROPOSAL_EVENT =
  /^proposal\.(approved|rejected|expired|executed)/i;

function pendingProposal(events: CopilotRunEvent[]) {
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

export function AskProposalScreen(): React.JSX.Element {
  const router = useRouter();
  const { run: runId } = useLocalSearchParams<{ run?: string }>();
  const run = useCopilotRun(runId ?? null);
  const stream = useRunEvents(runId ?? null);
  const { approve, reject } = useResolveProposal(runId ?? null);
  const reduced = useReducedMotion();
  const [decisionError, setDecisionError] = useState<string | null>(null);
  const waiting = useMemo(
    () => pendingProposal(stream.events),
    [stream.events],
  );
  /** Once decided, the proposal stays on screen as the outcome: the event
   * stream drops it from the waiting list the moment the decision lands. */
  const [decision, setDecision] = useState<{
    verdict: ApprovalDecision;
    proposal: NonNullable<ReturnType<typeof pendingProposal>>;
  } | null>(null);
  const pending = decision?.proposal ?? waiting;
  const readable = useMemo(
    () => readableView(pending?.preview ?? null),
    [pending],
  );

  return (
    <ScreenShell route="/ask" title="Approve proposal" scroll>
      {!runId ? (
        <CardShell>
          <EmptyState
            icon="sparkles"
            title="No run selected"
            body="Proposals open here from a Copilot run waiting on approval."
          />
        </CardShell>
      ) : run.isLoading ? (
        <RowSkeleton />
      ) : pending ? (
        <View style={{ gap: 14 }}>
          {decisionError ? (
            <Notice tone="danger" title="Decision not recorded">
              {decisionError}
            </Notice>
          ) : null}
          <CardShell
            icon="sparkles"
            title={readable?.headline ?? pending.tool}
            subtitle="Staged — it does not run until you approve it."
          >
            <Kv label="Proposal" value={pending.proposalId} />
            {pending.toolCallId ? (
              <Kv label="Tool call" value={pending.toolCallId} />
            ) : null}
            <View style={{ marginTop: 12 }}>
              <ReadableChange
                change={readable}
                technical={pending.preview}
                showHeadline={false}
              />
            </View>
          </CardShell>
          {decision ? (
            <CopilotApprovalCard
              title={readable?.headline ?? pending.tool}
              decided={decision.verdict}
            />
          ) : (
            <Animated.View
              exiting={reduced ? undefined : FadeOut.duration(120)}
              style={{ flexDirection: "row", gap: 10 }}
            >
              <View style={{ flex: 1 }}>
                <Button
                  variant="danger"
                  block
                  loading={reject.isPending}
                  disabled={approve.isPending || reject.isPending}
                  onPress={() => {
                    setDecisionError(null);
                    reject.mutate(pending.proposalId, {
                      onSuccess: () => {
                        haptic.light();
                        setDecision({ verdict: "rejected", proposal: pending });
                      },
                      onError: (e) =>
                        setDecisionError(
                          e instanceof Error ? e.message : "Reject failed.",
                        ),
                    });
                  }}
                >
                  Reject
                </Button>
              </View>
              <View style={{ flex: 1 }}>
                <Button
                  block
                  loading={approve.isPending}
                  disabled={approve.isPending || reject.isPending}
                  onPress={() => {
                    setDecisionError(null);
                    approve.mutate(pending.proposalId, {
                      onSuccess: () => {
                        haptic.success();
                        setDecision({ verdict: "approved", proposal: pending });
                      },
                      onError: (e) =>
                        setDecisionError(
                          e instanceof Error ? e.message : "Approve failed.",
                        ),
                    });
                  }}
                >
                  Approve & run
                </Button>
              </View>
            </Animated.View>
          )}
        </View>
      ) : (
        <CardShell>
          <EmptyState
            icon="sparkles"
            title={
              run.data?.run.status === "cancelled"
                ? "Run cancelled"
                : "Waiting for a proposal"
            }
            body="Nothing is staged yet — the run's events land here as they arrive."
            action={
              <Button
                size="sm"
                variant="secondary"
                onPress={() => router.back()}
              >
                Back
              </Button>
            }
          />
        </CardShell>
      )}
    </ScreenShell>
  );
}

export function AskResultScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const { run: runId } = useLocalSearchParams<{ run?: string }>();
  const run = useCopilotRun(runId ?? null);
  const status = run.data?.run.status ?? null;
  const done = status !== null && TERMINAL_RUN_STATUSES.has(status);

  return (
    <ScreenShell route="/ask" title="Result" scroll>
      <CardShell>
        <View style={{ flexDirection: "row", alignItems: "center", gap: 10 }}>
          <IconChip
            icon={
              status === "completed"
                ? "success"
                : status === "failed"
                  ? "error"
                  : status === "cancelled"
                    ? "close"
                    : "clock"
            }
            tone={status === "failed" ? "danger" : "accent"}
          />
          <NText variant="headingSm" color={colors.textPrimary}>
            {status === "completed"
              ? "Done"
              : status === "cancelled"
                ? "Cancelled"
                : status === "failed"
                  ? "Failed"
                  : "Running"}
          </NText>
          {status ? (
            <Badge
              tone={
                status === "completed"
                  ? "success"
                  : status === "failed"
                    ? "danger"
                    : "neutral"
              }
            >
              {status}
            </Badge>
          ) : null}
        </View>
        <NText
          variant="small"
          color={colors.textSecondary}
          style={{ marginTop: 10 }}
        >
          {done
            ? "The run finished — this is the verified outcome."
            : "The run is still working — the result appears when it settles."}
        </NText>
        <Button
          variant="secondary"
          size="sm"
          style={{ marginTop: 12, alignSelf: "flex-start" }}
          onPress={() => router.back()}
        >
          Back to Copilot
        </Button>
      </CardShell>
    </ScreenShell>
  );
}

export function AskCancelledScreen(): React.JSX.Element {
  const router = useRouter();
  const { run: runId } = useLocalSearchParams<{ run?: string }>();
  const run = useCopilotRun(runId ?? null);

  return (
    <ScreenShell route="/ask" title="Cancelled" scroll>
      <CardShell>
        <EmptyState
          icon="close"
          title="Nothing was written"
          body={
            run.data?.run.status === "cancelled"
              ? "The run was stopped before any change was applied — no ledger entries, nothing staged for later."
              : "Cancellation is still settling — the conversation shows the verified state."
          }
          action={
            <Button size="sm" variant="secondary" onPress={() => router.back()}>
              Back to Copilot
            </Button>
          }
        />
      </CardShell>
    </ScreenShell>
  );
}
