//! The Tasks tab badge's read and its one command (AI-first surface,
//! requirements 8.1 to 8.5, 9.3): how many Needs-you items arrived since the
//! person last looked, and `workflow.inbox.mark_seen`. Polled, never pushed:
//! the count refreshes when the tab bar mounts, when the Tasks tab is focused
//! and at most once a minute while the app is open. Seen state hides nothing;
//! the Needs-you list stays the source of truth.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { financeV2Api, type InboxState } from "@finops/api-client";

import { attemptKey } from "./attempt-key";
import { workspaceKeys } from "./query";
import { useActiveTenant } from "./ui-hooks";

/** The most often the count refreshes by itself. */
export const INBOX_POLL_MS = 60_000;

export function useInboxState() {
  const tenant = useActiveTenant();
  return useQuery<InboxState>({
    queryKey: workspaceKeys.inboxState(tenant),
    // A refetch on focus is the contract, so the answer is never "fresh".
    staleTime: 0,
    queryFn: ({ signal }) => financeV2Api.reads.inboxState({ signal }),
    refetchInterval: INBOX_POLL_MS,
    refetchIntervalInBackground: false,
  });
}

/** Move the person's cursor to the newest listed item's time. Each attempt has
 * its own key: receipts are unique per workspace on the operation and key, and a
 * receipt is refused to anyone but the person who made it, so a key derived from
 * the time alone would be shared by every member who sees the same newest item
 * and the second person's cursor would never move. The server clamps the time to
 * its own clock and never moves the cursor back, so a repeat is harmless. */
export function useMarkSeen() {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  return useMutation({
    mutationFn: (seenThrough: string) =>
      financeV2Api.workflowInboxMarkSeen(
        { seen_through: seenThrough },
        attemptKey("workflow.inbox.mark_seen"),
      ),
    onSuccess: () =>
      client.invalidateQueries({ queryKey: workspaceKeys.inboxState(tenant) }),
  });
}
