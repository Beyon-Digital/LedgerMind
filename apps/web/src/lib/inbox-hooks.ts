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

/** Move the person's cursor to the newest listed item's time. The server clamps
 * it to its own clock and never moves it back, so a repeat is harmless. */
export function useMarkSeen() {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  return useMutation({
    mutationFn: (seenThrough: string) =>
      financeV2Api.workflowInboxMarkSeen(
        { seen_through: seenThrough },
        commandIdempotencyKey("workflow.inbox.mark_seen", { seen_through: seenThrough }),
      ),
    onSuccess: () => client.invalidateQueries({ queryKey: workspaceKeys.inboxState(tenant) }),
  });
}
