//! The notifications control's reads and its one command (requirements 8.1 to
//! 8.5): how many Needs-you items arrived since the person last looked, and
//! `workflow.inbox.mark_seen`. Polled, never pushed: the count refreshes when the
//! window regains focus and at most once a minute while the page is visible.
//! Seen state hides nothing; the Needs-you list stays the source of truth.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { commandIdempotencyKey, financeV2Api, type InboxState } from "@finops/api-client";

import { workspaceKeys } from "./query";
import { useActiveTenant } from "./ui-hooks";

/** The most often the count refreshes by itself while the page is visible. */
export const INBOX_POLL_MS = 60_000;

export function useInboxState() {
  const tenant = useActiveTenant();
  return useQuery<InboxState>({
    queryKey: workspaceKeys.inboxState(tenant),
    // A focus refetch is the contract (8.3), so the answer is never "fresh".
    staleTime: 0,
    queryFn: ({ signal }) => financeV2Api.reads.inboxState({ signal }),
    refetchOnWindowFocus: true,
    refetchInterval: () => (document.visibilityState === "visible" ? INBOX_POLL_MS : false),
    refetchIntervalInBackground: false,
  });
}

/** How many items wait, for the menu's Inbox badge. It reads the bell's own
 * answer and leaves the polling to the bell. */
export function useInboxCount(): number {
  const tenant = useActiveTenant();
  const state = useQuery<InboxState>({
    queryKey: workspaceKeys.inboxState(tenant),
    staleTime: INBOX_POLL_MS,
    queryFn: ({ signal }) => financeV2Api.reads.inboxState({ signal }),
  });
  return state.data?.count ?? 0;
}

/** A fresh key for each attempt. Receipts are unique per workspace on the
 * operation and key, and a receipt is refused to anyone but the person who made
 * it, so a key derived from the time alone would be shared by every member who
 * sees the same newest item and the second person's cursor would never move.
 * The cursor only moves forward, so repeating the command is harmless. */
export function markSeenIdempotencyKey(seenThrough: string): string {
  return commandIdempotencyKey("workflow.inbox.mark_seen", {
    seen_through: seenThrough,
    attempt: crypto.randomUUID(),
  });
}

/** Move the person's cursor to the newest listed item's time. The server clamps
 * it to its own clock and never moves it back, so a repeat is harmless. */
export function useMarkSeen() {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  return useMutation({
    mutationFn: (seenThrough: string) =>
      financeV2Api.workflowInboxMarkSeen(
        { seen_through: seenThrough },
        markSeenIdempotencyKey(seenThrough),
      ),
    onSuccess: () => client.invalidateQueries({ queryKey: workspaceKeys.inboxState(tenant) }),
  });
}
