//! Reads and commands behind Done for you (AI-first surface, requirements 1.1 to
//! 1.8): what the workspace policy let Copilot do on its own, and the two
//! person-only commands on it, `agent.activity.undo` and
//! `agent.activity.acknowledge`. Neither command is keyed by content: a key is
//! fresh for each attempt, because a receipt is refused to anyone but the person
//! who made it and a refused date is retried with another key. Once-only comes
//! from the state of the records, which the server re-reads after any refusal.

import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  ApiError,
  financeV2Api,
  type AgentActivityAcknowledgeResult,
  type AgentActivityUndoResult,
  type DoneForYouItem,
  type ExecutionResult,
} from "@finops/api-client";

import { listMembers, suiteKeys } from "../features/suite/api";
import { listFiscalPeriods } from "./close";
import { activePrimaryBookId, usePrimaryBook } from "./finance";
import { invalidateLedgerWrites, stale, workspaceKeys } from "./query";
import { useActiveTenant } from "./ui-hooks";

const PAGE = 20;

export interface DoneForYouState {
  items: DoneForYouItem[];
  /** Visible items in the window that nobody has marked "Looks right". */
  unreviewed: number;
  loading: boolean;
  failed: boolean;
  /** Some items are shown but a later page could not be read. */
  partial: boolean;
  error: unknown;
  retry: () => void;
  hasMore: boolean;
  loadMore: () => void;
  loadingMore: boolean;
}

export function useDoneForYou(): DoneForYouState {
  const tenant = useActiveTenant();
  const query = useInfiniteQuery({
    queryKey: workspaceKeys.doneForYou(tenant),
    staleTime: stale.feed,
    initialPageParam: undefined as string | undefined,
    queryFn: ({ signal, pageParam }) =>
      financeV2Api.reads.doneForYou({ limit: PAGE, cursor: pageParam }, { signal }),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const pages = query.data?.pages ?? [];
  const items = pages.flatMap((page) => page.items);
  const shown = items.length > 0;
  return {
    items,
    unreviewed: pages[0]?.unreviewed ?? 0,
    loading: query.isLoading,
    failed: query.isError && !shown,
    partial: query.isError && shown,
    error: query.error,
    retry: () => void (query.isFetchNextPageError ? query.fetchNextPage() : query.refetch()),
    hasMore: query.hasNextPage,
    loadMore: () => void query.fetchNextPage(),
    loadingMore: query.isFetchingNextPage,
  };
}

/** Member names turn "by you" and "by Asha" into words. A nicety: people who may
 * not list members still see every item, with the names the server sent. */
export function useMembers() {
  return useQuery({
    queryKey: suiteKeys.members(),
    staleTime: stale.tenants,
    retry: false,
    queryFn: ({ signal }) => listMembers({ signal }),
  });
}

/** The open fiscal periods of the primary book, for the Undo date. Best effort:
 * without them the server still refuses a date in a period that is not open and
 * names the period. */
export function useOpenPeriods(enabled: boolean) {
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  return useQuery({
    queryKey: workspaceKeys.closePeriods(bookId ?? "none"),
    queryFn: ({ signal }) => listFiscalPeriods(bookId as string, { signal }),
    enabled: enabled && bookId !== null,
    staleTime: stale.accounts,
    retry: false,
    select: (periods) =>
      periods
        .filter((period) => period.state === "OPEN")
        .map(({ name, start_date, end_date }) => ({ name, start_date, end_date })),
  });
}

/** A command that answered but did not succeed, with the reason the server gave. */
export class CommandRefused extends Error {
  constructor(readonly reason: string) {
    super(reason);
    this.name = "CommandRefused";
  }
}

/** The receipt's own verdict: a command can answer HTTP 200 with a refusal. */
export function resultOf<T>(result: ExecutionResult): T {
  const receipt = result.receipt;
  if (receipt?.state !== "SUCCEEDED") {
    throw new CommandRefused(receipt?.error_reason ?? receipt?.error_code ?? "");
  }
  return receipt.result as unknown as T;
}

/** An HTTP error reads `[CODE] reason (status)`; the reason is what is between
 * the code and the status. Anything else is already a bare reason. */
function bareReason(message: string): string {
  return /^\[[A-Z_]+\] (.*) \(\d{3}\)$/s.exec(message)?.[1] ?? message;
}

/** The reason a refused command carries, whether it came as a receipt or as an
 * HTTP error. */
export function refusalReason(error: unknown): string {
  if (error instanceof CommandRefused) return error.reason;
  if (error instanceof ApiError) return bareReason(error.message);
  return error instanceof Error ? error.message : "";
}

/** Undo one thing Copilot did on its own, as the person. The date is a journal's
 * only; left out, the server uses the original's date when its period is open,
 * else today. The server answers `already: true` when the record was
 * compensated before this call, by anyone, and writes nothing. The compensator
 * (a reversing journal, a discard, a resolved dispute) runs against a book, and
 * the server binds one only from `x-book-id`, so the request names the primary
 * book; without it a journal Undo is refused with `book_unresolved`. */
export function useUndo() {
  const client = useQueryClient();
  const tenant = useActiveTenant();
  return useMutation({
    mutationFn: async (input: { approvalId: string; accountingDate: string | null }) => {
      const payload: Record<string, string> = { approval_id: input.approvalId };
      if (input.accountingDate) payload["accounting_date"] = input.accountingDate;
      const bookId = await client.fetchQuery({
        queryKey: workspaceKeys.financeBook(),
        queryFn: () => activePrimaryBookId(),
        staleTime: stale.accounts,
      });
      const result = await financeV2Api.commandWithRecovery(
        "agent.activity.undo",
        payload,
        `agent.activity.undo-${crypto.randomUUID()}`,
        bookId ? { headers: { "x-book-id": bookId } } : {},
      );
      return resultOf<AgentActivityUndoResult>(result);
    },
    onSuccess: (result) => {
      void client.invalidateQueries({ queryKey: workspaceKeys.doneForYou(tenant) });
      void client.invalidateQueries({ queryKey: workspaceKeys.aiActivity(tenant) });
      // A reversal is a posted journal; a discard or a resolved dispute moves
      // the documents and open items.
      if (!result.already) {
        void invalidateLedgerWrites(client, tenant);
        void client.invalidateQueries({ queryKey: workspaceKeys.moneyIn(tenant) });
      }
    },
  });
}

/** "Looks right": recorded once, append-only. A second click by anyone changes
 * nothing and shows who reviewed it first. */
export function useAcknowledge() {
  const client = useQueryClient();
  const tenant = useActiveTenant();
  return useMutation({
    mutationFn: async (approvalId: string) => {
      const result = await financeV2Api.commandWithRecovery(
        "agent.activity.acknowledge",
        { approval_id: approvalId },
        `agent.activity.acknowledge-${crypto.randomUUID()}`,
      );
      return resultOf<AgentActivityAcknowledgeResult>(result);
    },
    onSuccess: () => {
      void client.invalidateQueries({ queryKey: workspaceKeys.doneForYou(tenant) });
      void client.invalidateQueries({ queryKey: workspaceKeys.aiActivity(tenant) });
    },
  });
}
