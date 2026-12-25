import { useEffect, useState, useSyncExternalStore } from "react";
import {
  useInfiniteQuery,
  useMutation,
  useQuery,
  useQueryClient,
  type UseMutationResult,
} from "@tanstack/react-query";

import { activeTenantId, onWorkspaceChange } from "./workspace";
import {
  copilotApi,
  isTerminalRunEvent,
  type ConversationCursor,
  type CopilotRunEvent,
  type RunMode,
  type StartRunBody,
} from "./copilot-api";
import { subscribeRunEvents } from "./copilot-events";
import { stale, workspaceKeys } from "./query";

const tenant = () => activeTenantId() ?? "default";

/** The active tenant as React state — re-renders consumers on a workspace
 * switch (needed for hook-owned state that lives outside the query cache). */
function useWorkspaceTenant(): string {
  return useSyncExternalStore(onWorkspaceChange, tenant);
}

/** Paged conversation list — cursor is (updated_at, id), newest first. */
export function useCopilotConversations(limit = 30) {
  const t = tenant();
  return useInfiniteQuery({
    // Page size is part of the key — a different limit must not reuse pages.
    queryKey: [...workspaceKeys.copilotConversations(t), { limit }],
    staleTime: stale.feed,
    queryFn: ({ pageParam, signal }) =>
      copilotApi.conversationsPage({ cursor: pageParam, limit, signal }),
    initialPageParam: undefined as ConversationCursor | undefined,
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
}

/** One conversation + its bounded message tail (oldest → newest). */
export function useCopilotConversation(conversationId: string | null) {
  const t = tenant();
  return useQuery({
    queryKey: workspaceKeys.copilotConversation(conversationId ?? "none", t),
    staleTime: stale.feed,
    enabled: conversationId !== null,
    queryFn: ({ signal }) =>
      copilotApi.conversation(conversationId!, { signal }),
  });
}

export const TERMINAL_RUN_STATUSES = new Set([
  "completed",
  "failed",
  "cancelled",
]);

/** Durable run row — the event stream is the live feed, but the row is
 * polled while the run is live so a missed terminal event can never leave
 * the UI thinking the run is still working. */
export function useCopilotRun(runId: string | null) {
  const t = tenant();
  return useQuery({
    queryKey: workspaceKeys.copilotRun(runId ?? "none", t),
    staleTime: stale.copilotRun,
    enabled: runId !== null,
    queryFn: ({ signal }) => copilotApi.run(runId!, { signal }),
    refetchInterval: (query) => {
      const status = query.state.data?.run?.status;
      return status && TERMINAL_RUN_STATUSES.has(status) ? false : 3000;
    },
  });
}

export function useCopilotModels() {
  const t = tenant();
  return useQuery({
    queryKey: [...workspaceKeys.copilotCatalogs(t), "models"],
    staleTime: stale.copilotCatalog,
    queryFn: ({ signal }) => copilotApi.models({ signal }),
  });
}

export function useCopilotCapabilities() {
  const t = tenant();
  return useQuery({
    queryKey: [...workspaceKeys.copilotCatalogs(t), "capabilities"],
    staleTime: stale.copilotCatalog,
    queryFn: ({ signal }) => copilotApi.capabilities({ signal }),
  });
}

/** The AI credit balance with its newest entries. */
export function useAiCredits() {
  return useQuery({
    queryKey: workspaceKeys.copilotCredits(tenant()),
    staleTime: stale.feed,
    queryFn: ({ signal }) => copilotApi.credits(10, { signal }),
  });
}

export function useCreateConversation(): UseMutationResult<
  Awaited<ReturnType<typeof copilotApi.createConversation>>,
  Error,
  string | undefined
> {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (title?: string) => copilotApi.createConversation(title),
    onSuccess: () =>
      queryClient.invalidateQueries({
        queryKey: workspaceKeys.copilotConversations(tenant()),
      }),
  });
}

export function useStartRun(
  conversationId: string,
): UseMutationResult<
  Awaited<ReturnType<typeof copilotApi.startRun>>,
  Error,
  StartRunBody
> {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: StartRunBody) =>
      copilotApi.startRun(conversationId, body),
    onSuccess: ({ run }) => {
      const t = tenant();
      void queryClient.invalidateQueries({
        queryKey: workspaceKeys.copilotConversation(conversationId, t),
      });
      void queryClient.invalidateQueries({
        queryKey: workspaceKeys.copilotConversations(t),
      });
      // Seed the run cache so consumers see queued state before the first
      // event arrives.
      queryClient.setQueryData(workspaceKeys.copilotRun(run.id, t), { run });
    },
  });
}

export function useCancelRun(runId: string | null) {
  const queryClient = useQueryClient();
  return useMutation({
    meta: { success: "Run stopped" },
    mutationFn: () => copilotApi.cancelRun(runId!),
    onSuccess: () => {
      const t = tenant();
      void queryClient.invalidateQueries({
        queryKey: workspaceKeys.copilotRun(runId ?? "none", t),
      });
    },
  });
}

export function useResolveProposal(runId: string | null) {
  const queryClient = useQueryClient();
  const invalidate = () => {
    const t = tenant();
    void queryClient.invalidateQueries({
      queryKey: workspaceKeys.copilotRun(runId ?? "none", t),
    });
    // A decided draft is no longer waiting in Tasks or counted on its badge.
    void queryClient.invalidateQueries({ queryKey: workspaceKeys.needsYou(t) });
    void queryClient.invalidateQueries({
      queryKey: workspaceKeys.inboxState(t),
    });
  };
  const approve = useMutation({
    mutationFn: (proposalId: string) => copilotApi.approveProposal(proposalId),
    onSuccess: invalidate,
  });
  const reject = useMutation({
    mutationFn: (proposalId: string) => copilotApi.rejectProposal(proposalId),
    onSuccess: invalidate,
  });
  return { approve, reject };
}

export interface RunStreamState {
  /** Deduped events in arrival order (sequence ascending). */
  events: CopilotRunEvent[];
  lastSequence: number;
  terminal: boolean;
  error: unknown;
}

/** Live tail of a run's durable event stream. Reconnects from the last
 * sequence on drops; resolves on the verified terminal event; dies with the
 * caller's unmount OR a workspace switch — tenant-A frames never land in B
 * because the subscription lives under the tenant-scoped hook. */
export function useRunEvents(
  runId: string | null,
  afterSequence = 0,
): RunStreamState {
  const t = useWorkspaceTenant();
  const [state, setState] = useState<RunStreamState>({
    events: [],
    lastSequence: afterSequence,
    terminal: false,
    error: null,
  });

  useEffect(() => {
    // The hook's event list lives OUTSIDE the tenant-scoped query cache —
    // the workspace cache wipe can't clear it. Depend on `t` so a switch
    // aborts the stream, resets this state, and resubscribes under the new
    // tenant (the fetch picks up the fresh x-tenant-id at call time).
    // Reset BEFORE the null guard — a cleared runId must drop the previous
    // run's events, or a fresh conversation inherits stale tool chips.
    setState({
      events: [],
      lastSequence: afterSequence,
      terminal: false,
      error: null,
    });
    if (!runId) return;
    const controller = new AbortController();
    const seen = new Set<number>();

    void subscribeRunEvents(
      runId,
      {
        onEvent: (event) => {
          if (seen.has(event.sequence) || controller.signal.aborted) return;
          seen.add(event.sequence);
          setState((prev) => ({
            events: [...prev.events, event],
            lastSequence: Math.max(prev.lastSequence, event.sequence),
            terminal: prev.terminal || isTerminalRunEvent(event.event_type),
            error: prev.error,
          }));
        },
        onError: (error) => {
          if (controller.signal.aborted) return;
          setState((prev) => (prev.error === null ? { ...prev, error } : prev));
        },
      },
      controller.signal,
      afterSequence,
    );

    return () => controller.abort();
  }, [t, runId, afterSequence]);

  return state;
}

/** Start a run then subscribe — the common "send a message" flow returns
 * the queued run so the UI can immediately hand `run.id` to useRunEvents. */
export function useSendMessage(conversationId: string) {
  const startRun = useStartRun(conversationId);
  return {
    ...startRun,
    send: (message: string, opts: Omit<StartRunBody, "message"> = {}) =>
      startRun.mutateAsync({ message, ...opts }),
    sendMode: (
      message: string,
      mode: RunMode,
      opts: Omit<StartRunBody, "message" | "mode"> = {},
    ) => startRun.mutateAsync({ message, mode, ...opts }),
  };
}
