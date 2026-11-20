//! In-app notifications (AI-first surface, requirements 8.1 to 8.5): the types
//! of `reads/workflow/inbox_state` and of the person-only command
//! `workflow.inbox.mark_seen`. The calls themselves are on `financeV2Api`
//! (`reads.inboxState`, `workflowInboxMarkSeen`).

import type { NeedItem } from "./needs-you";

/** `reads/workflow/inbox_state`: how many Needs-you items arrived since the
 * caller last looked, and the newest ten. Seen state hides nothing: `count`
 * is everything that waits, seen or not. */
export interface InboxState {
  /** The time the caller last marked seen, or `null` until they first look. */
  seen_through: string | null;
  /** Items created after `seen_through`; every item when it is `null`. */
  unseen_count: number;
  /** Every Needs-you item waiting for the caller. */
  count: number;
  /** The newest items, newest first, whether or not they were seen. */
  newest: NeedItem[];
}

/** `workflow.inbox.mark_seen`: `seen_through` is the `created_at` of the newest
 * item the person had listed. The server clamps it to its own time and never
 * moves the cursor back. */
export interface MarkSeenInput {
  seen_through: string;
}

/** `receipt.result` of `workflow.inbox.mark_seen`. `advanced` is false when the
 * cursor was already at or past the time sent. */
export interface MarkSeenResult {
  seen_through: string;
  advanced: boolean;
}
