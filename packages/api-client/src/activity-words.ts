//! The AI activity log: the words and rules behind a row and its filters
//! (AI-first surface, requirements 6.1 to 6.6). Pure, so every state is tested
//! without a screen. Money is a string end to end and is never parsed here.

import {
  AI_ACTIVITY_CHANNELS,
  AI_ACTIVITY_OUTCOMES,
  type AiActivityChannel,
  type AiActivityEntry,
  type AiActivityOutcome,
  type DoneForYouItem,
  type DoneForYouState,
} from "./activity";

/** An outcome as the filter lists it and as a row's badge reads when the server
 * sends no name or detail of its own (a person's name and "Discarded" come from
 * the entry's own `outcome_words`). */
export const OUTCOME_LABELS: Record<AiActivityOutcome, string> = {
  done_on_its_own: "Done on its own",
  undone: "Undone",
  reversed_separately: "Reversed separately",
  approved: "Approved by a person",
  approved_not_run: "Approved but not run",
  held: "Held and waiting",
  rejected: "Rejected by a person",
  expired: "Expired",
  failed: "Failed",
  refused: "Refused",
  stopped_before_review: "Stopped before review",
  changed_without_review: "Changed without review",
};

export const CHANNEL_LABELS: Record<AiActivityChannel, string> = {
  CHAT: "Chat",
  REST: "REST",
  MCP: "MCP",
  TRIGGER: "Automatic task",
};

/** The channel of an entry as one short label; a tool call records none. */
export function channelLabel(entry: Pick<AiActivityEntry, "channel">): string {
  return entry.channel ? CHANNEL_LABELS[entry.channel] : "Tool call";
}

export const ANY_FILTER = "all";

export interface FilterOption {
  value: string;
  label: string;
}

export const OUTCOME_OPTIONS: FilterOption[] = [
  { value: ANY_FILTER, label: "Any outcome" },
  ...AI_ACTIVITY_OUTCOMES.map((value) => ({
    value,
    label: OUTCOME_LABELS[value],
  })),
];

export const CHANNEL_OPTIONS: FilterOption[] = [
  { value: ANY_FILTER, label: "Any channel" },
  ...AI_ACTIVITY_CHANNELS.map((value) => ({
    value,
    label: CHANNEL_LABELS[value],
  })),
];

/** A filter value of the select, or `undefined` for "any" (an unknown value is
 * also "any": the server would refuse it). */
export function outcomeFilter(value: string): AiActivityOutcome | undefined {
  return AI_ACTIVITY_OUTCOMES.find((outcome) => outcome === value);
}

export function channelFilter(value: string): AiActivityChannel | undefined {
  return AI_ACTIVITY_CHANNELS.find((channel) => channel === value);
}

/** Why the day range cannot be sent, or `null`. Days are `YYYY-MM-DD`, which sort
 * as text. */
export function rangeError(from: string, to: string): string | null {
  return from && to && from > to
    ? "The first day is after the last day."
    : null;
}

/** The badge tone of an outcome. The words always carry the meaning; the tone
 * only repeats it. */
export function outcomeTone(
  outcome: AiActivityOutcome,
): "neutral" | "success" | "danger" {
  switch (outcome) {
    case "done_on_its_own":
    case "approved":
      return "success";
    case "failed":
    case "refused":
    case "changed_without_review":
      return "danger";
    default:
      return "neutral";
  }
}

/** The state of a write that ran, as Done for you names it. The entry says which
 * kind of "separate" compensation in its own words (the type documents this). */
function stateOf(entry: AiActivityEntry): DoneForYouState {
  switch (entry.outcome) {
    case "undone":
      return "undone";
    case "reversed_separately":
      if (entry.outcome_words === "Discarded") return "discarded";
      if (entry.outcome_words === "Dispute resolved") return "dispute_resolved";
      return "reversed_separately";
    default:
      return entry.reviewed ? "reviewed" : "done";
  }
}

/** The entry as a Done-for-you item, when it is one: a governed write that ran on
 * its own (and so carries Undo, review and compensation). Undo, "Looks right",
 * Correct and the Undo dialog are the same ones Done for you uses, so a row here
 * can only offer what the same row there offers. `null` for every other entry. */
export function asDoneItem(entry: AiActivityEntry): DoneForYouItem | null {
  const ranOnItsOwn =
    entry.outcome === "done_on_its_own" ||
    entry.outcome === "undone" ||
    entry.outcome === "reversed_separately";
  if (
    entry.kind !== "approval" ||
    !ranOnItsOwn ||
    !entry.approval_id ||
    !entry.undo
  ) {
    return null;
  }
  return {
    approval_id: entry.approval_id,
    operation: entry.operation,
    amount: entry.amount,
    currency: entry.currency,
    requested_at: entry.at,
    ran_at: entry.ran_at,
    channel: entry.channel ?? "",
    channel_words: entry.channel_words,
    readable: entry.readable,
    rule: entry.rule,
    state: stateOf(entry),
    state_words: entry.outcome_words,
    reviewed: entry.reviewed,
    undone: entry.undone,
    compensated: entry.compensated,
    undo: entry.undo,
    record: entry.record,
  };
}

/** A moment as a date and time in the viewer's zone ("20 Nov 2026, 14:05"), or
 * the text itself when it is not a date. */
export function absoluteWhen(iso: string): string {
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return iso;
  return at.toLocaleString("en", {
    day: "numeric",
    month: "short",
    year: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

/** Why Undo is not on offer for an entry that carries an Undo state, in the
 * server's words (an ungated tool call: "Undo is not available"; a write with no
 * compensator: "use Correct"). `null` when Undo is on offer, or when the record
 * was already compensated (the row says so itself). */
export function undoNote(entry: Pick<AiActivityEntry, "undo">): string | null {
  const undo = entry.undo;
  if (!undo || undo.available || undo.reason === "compensated") return null;
  return undo.words;
}
