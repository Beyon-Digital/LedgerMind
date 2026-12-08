import { useEffect, useState, useSyncExternalStore } from "react";
import {
  useInfiniteQuery,
  useMutation,
  useQuery,
  useQueryClient,
  type UseMutationResult,
} from "@tanstack/react-query";

import { activeTenantId, onWorkspaceChange } from "./active-workspace";
import {
  copilotApi,
  isTerminalRunEvent,
  type ConversationCursor,
  type ConversationDetail,
  type CopilotRunEvent,
  type FeedbackRating,
  type MessageFeedbackResult,
  type RunMode,
  type StartRunBody,
} from "./copilot-api";
import { subscribeRunEvents } from "./copilot-events";
import { forgetMemoryNote, listMemoryNotes, type MemoryNote } from "./copilot-memory";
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
    queryFn: ({ signal }) => copilotApi.conversation(conversationId!, { signal }),
  });
}

export const TERMINAL_RUN_STATUSES = new Set(["completed", "failed", "cancelled"]);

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

/** The workspace's AI credit balance with its newest ledger rows. Refresh it
 * (invalidate `workspaceKeys.copilotCredits`) when a run ends or is refused. */
export function useAiCredits(limit = 20) {
  const t = tenant();
  return useQuery({
    // Page size is part of the key — a different limit must not reuse rows.
    queryKey: [...workspaceKeys.copilotCredits(t), { limit }],
    staleTime: stale.feed,
    queryFn: ({ signal }) => copilotApi.credits(limit, { signal }),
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

export function useCreateConversation(): UseMutationResult<
  Awaited<ReturnType<typeof copilotApi.createConversation>>,
  Error,
  string | undefined
> {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (title?: string) => copilotApi.createConversation(title),
    onSuccess: () =>
      queryClient.invalidateQueries({ queryKey: workspaceKeys.copilotConversations(tenant()) }),
  });
}

export function useStartRun(
  conversationId: string,
): UseMutationResult<Awaited<ReturnType<typeof copilotApi.startRun>>, Error, StartRunBody> {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (body: StartRunBody) => copilotApi.startRun(conversationId, body),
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

/** Rate or clear the caller's rating of one assistant message. A success writes
 * the server's answer into the cached conversation, so the buttons read it
 * straight from there; a failure leaves the cache as it was and throws. */
export function useMessageFeedback(conversationId: string | null) {
  const queryClient = useQueryClient();
  const remember = (result: MessageFeedbackResult) => {
    if (!conversationId) return;
    queryClient.setQueryData<ConversationDetail>(
      workspaceKeys.copilotConversation(conversationId, tenant()),
      (previous) => {
        if (!previous) return previous;
        const feedback = { ...previous.feedback };
        if (result.rating)
          feedback[result.message_id] = { rating: result.rating, comment: result.comment };
        else delete feedback[result.message_id];
        return { ...previous, feedback };
      },
    );
  };
  const rate = useMutation({
    mutationFn: (input: { messageId: string; rating: FeedbackRating; comment?: string }) =>
      copilotApi.setMessageFeedback(input.messageId, input.rating, input.comment),
    onSuccess: remember,
  });
  const clear = useMutation({
    mutationFn: (messageId: string) => copilotApi.clearMessageFeedback(messageId),
    onSuccess: remember,
  });
  return {
    /** `null` clears the rating. Rejects when the server refuses. */
    setRating: async (
      messageId: string,
      rating: FeedbackRating | null,
      comment?: string,
    ): Promise<void> => {
      if (rating === null) await clear.mutateAsync(messageId);
      else await rate.mutateAsync({ messageId, rating, comment });
    },
  };
}

export function useCancelRun(runId: string | null) {
  const queryClient = useQueryClient();
  return useMutation({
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
    // The chat keeps the proposal, now showing how it was decided.
    void queryClient.invalidateQueries({ queryKey: workspaceKeys.copilotConversations(t) });
    // A decided draft is no longer waiting in Needs you, and the bell counts one less.
    void queryClient.invalidateQueries({ queryKey: workspaceKeys.needsYou(t) });
    void queryClient.invalidateQueries({ queryKey: workspaceKeys.inboxState(t) });
  };
  const approve = useMutation({
    mutationFn: (proposalId: string) => copilotApi.approveProposal(proposalId),
    onSuccess: invalidate,
  });
  const reject = useMutation({
    meta: { success: "Change rejected" },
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
export function useRunEvents(runId: string | null, afterSequence = 0): RunStreamState {
  const t = useWorkspaceTenant();
  const [state, setState] = useState<RunStreamState>({
    events: [],
    lastSequence: afterSequence,
    terminal: false,
    error: null,
  });

  useEffect(() => {
    if (!runId) {
      // No live run — drop the previous run's tail or a fresh conversation
      // renders the last run's tool rows as stale "Completed" rows.
      setState({ events: [], lastSequence: afterSequence, terminal: false, error: null });
      return;
    }
    const controller = new AbortController();
    const seen = new Set<number>();
    // The hook's event list lives OUTSIDE the tenant-scoped query cache —
    // the workspace cache wipe can't clear it. Depend on `t` so a switch
    // aborts the stream, resets this state, and resubscribes under the new
    // tenant (the fetch picks up the fresh x-tenant-id at call time).
    setState({ events: [], lastSequence: afterSequence, terminal: false, error: null });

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
    sendMode: (message: string, mode: RunMode, opts: Omit<StartRunBody, "message" | "mode"> = {}) =>
      startRun.mutateAsync({ message, mode, ...opts }),
  };
}

/** The caller's own saved Copilot notes (never anyone else's). */
export function useCopilotMemoryNotes() {
  const t = tenant();
  return useQuery({
    queryKey: workspaceKeys.copilotMemoryNotes(t),
    staleTime: stale.feed,
    queryFn: ({ signal }) => listMemoryNotes({ signal }),
  });
}

/** Forget one note. Always refetches afterwards: on success the row goes, on a
 * conflict the list shows what changed. */
export function useForgetMemoryNote(): UseMutationResult<void, Error, MemoryNote> {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (note: MemoryNote) => forgetMemoryNote(note),
    onSettled: () =>
      queryClient.invalidateQueries({ queryKey: workspaceKeys.copilotMemoryNotes(tenant()) }),
  });
}
