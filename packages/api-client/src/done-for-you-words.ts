//! Done for you: the words and rules behind a row and its Undo (AI-first
//! surface, requirements 1.1 to 1.8). Pure, so every state is tested without a
//! screen. Money is a string end to end and is never parsed here.

import type {
  DoneForYouAction,
  DoneForYouItem,
  DoneForYouPerson,
  DoneForYouRecord,
} from "./activity";
import { readableView } from "./readable";
import { relativeWords } from "./surface-words";

/** The part of a workspace member these words read: who they are, and whether
 * they are the signed-in person. Both clients' member records have it. */
export interface MemberName {
  user_id: string;
  label?: string | null;
  is_you?: boolean;
}

/** The title of a row: what Copilot changed, by name; never an identifier. */
export function itemTitle(item: Pick<DoneForYouItem, "readable">): string {
  return readableView(item.readable)?.headline ?? "A change Copilot made";
}

/** Rows nobody has checked come first, then the rest, each group in the order
 * the server sent (newest first). The sort is stable. `unchecked` remembers
 * whether a row was unchecked when it was first seen, so a row a person has just
 * undone or marked stays where they acted instead of jumping below the others. */
export function orderForReview(
  items: readonly DoneForYouItem[],
  unchecked: ReadonlyMap<string, boolean> = new Map(),
): DoneForYouItem[] {
  const first = (item: DoneForYouItem) =>
    unchecked.get(item.approval_id) ?? item.state === "done";
  return [...items.filter(first), ...items.filter((item) => !first(item))];
}

/** The record a screen can open: a discarded draft no longer exists, so it has
 * none. Each client maps the record's kind to its own screen. */
export function openableRecord(
  record: DoneForYouRecord | null,
  state?: DoneForYouItem["state"],
): DoneForYouRecord | null {
  if (!record) return null;
  return record.kind === "document" && state === "discarded" ? null : record;
}

/** The record an Undo or a separate reversal wrote, with the words for its link;
 * `null` when it has no screen of its own (a discarded draft is the same
 * document, which no longer exists). */
export function compensationRecord(
  item: Pick<DoneForYouItem, "undone" | "compensated" | "state">,
): { record: DoneForYouRecord; label: string } | null {
  const record = openableRecord(
    (item.undone ?? item.compensated)?.record ?? null,
    item.state,
  );
  if (!record) return null;
  return {
    record,
    label:
      record.kind === "journal"
        ? "Open the reversal"
        : "Open the resolved item",
  };
}

/** A person by name, or "you" for the signed-in member when the member list is
 * known. */
export function personName(
  person: DoneForYouPerson | null,
  members: readonly MemberName[] = [],
): string | null {
  if (!person) return null;
  const member = members.find((m) => m.user_id === person.user_id);
  return member?.is_you ? "you" : person.name;
}

/** A member by their label, "you" for the signed-in member, or "a teammate" when
 * the member list does not say. */
export function memberName(
  userId: string,
  members: readonly MemberName[] = [],
): string {
  const member = members.find((m) => m.user_id === userId);
  if (member?.is_you) return "you";
  return member?.label?.trim() || "a teammate";
}

function byWhen(
  action: DoneForYouAction,
  members: readonly MemberName[],
  now: number,
): string {
  const who = personName(action.by, members);
  const when = relativeWords(action.at, now);
  return [who ? `by ${who}` : null, when].filter(Boolean).join(", ");
}

/** Where an item stands after the write, in one line; `null` while it is simply
 * done and nobody has looked. The line names the person and when, so a state
 * never rests on a colour or a badge alone. */
export function standing(
  item: DoneForYouItem,
  members: readonly MemberName[] = [],
  now: number = Date.now(),
): string | null {
  const record = item.undone ?? item.compensated;
  if (record) {
    const detail = byWhen(record, members, now);
    return detail ? `${item.state_words} ${detail}` : item.state_words;
  }
  if (item.reviewed) {
    const detail = byWhen(item.reviewed, members, now);
    return detail ? `Reviewed ${detail}` : "Reviewed";
  }
  return null;
}

/** What an Undo does, by the command it runs, said before a person confirms. */
export function undoSentence(compensator: string | undefined): string {
  switch (compensator) {
    case "journal.reverse":
      return "This posts a reversing journal: every line is swapped, debit for credit, so the books return to where they were. The original journal stays as it is.";
    case "commercial.document.discard":
      return "This discards the draft Copilot prepared. Nothing had been issued.";
    case "receivables.open_item.resolve_dispute":
      return "This resolves the dispute Copilot raised.";
    default:
      return "This reverses the change.";
  }
}

export interface UndoRefusal {
  words: string;
  /** Another attempt can succeed: a different date, or the same once the
   * connection is back. Otherwise the refusal is final and the row says why. */
  retry: boolean;
}

/** Whether a refusal's reason says the person lacks the permission: a missing
 * capability or scope, or a plain "forbidden". */
export function lacksPermission(reason: string): boolean {
  return /^(capability|scope):|forbidden|permission|scope/i.test(reason);
}

const PERIOD = /^period:[^:]*:state=([A-Z_]+):name=(.+)$/;

/** A refused Undo in words. The server names the period for a date outside an
 * open one; every other reason is a fixed sentence, never a code. */
export function undoRefusal(reason: string): UndoRefusal {
  const period = PERIOD.exec(reason);
  if (period) {
    return {
      words: `The period ${period[2]} is not open. Choose a date in an open period.`,
      retry: true,
    };
  }
  if (reason.startsWith("no_covering_period:")) {
    return {
      words:
        "No fiscal period covers that date. Choose a date in an open period.",
      retry: true,
    };
  }
  switch (reason) {
    case "journal_carries_tax":
      return {
        words: "This journal carries tax; undo it with Correct.",
        retry: false,
      };
    case "document_not_a_draft":
      return { words: "It was issued; use Correct.", retry: false };
    case "undo_not_available":
    case "date_not_applicable":
      return {
        words: "Undo is not available for this kind of change; use Correct.",
        retry: false,
      };
  }
  if (lacksPermission(reason)) {
    return {
      words:
        "You don’t have permission to undo this. Ask a workspace owner to undo it or to change your access.",
      retry: false,
    };
  }
  return {
    words: "Undo did not go through. Nothing was changed.",
    retry: true,
  };
}

/** A date as `YYYY-MM-DD`, the day before another (UTC arithmetic on the
 * calendar date only, no time zone). */
export function dayBefore(date: string): string {
  const [y, m, d] = date.slice(0, 10).split("-").map(Number);
  const before = new Date(Date.UTC(y ?? 1970, (m ?? 1) - 1, (d ?? 1) - 1));
  return before.toISOString().slice(0, 10);
}

export interface OpenPeriod {
  name: string;
  start_date: string;
  end_date: string;
}

/** Fiscal periods are half-open: a date belongs to the period that starts on or
 * before it and ends after it. A date on a shared boundary belongs to the later
 * period. */
export function dateInOpenPeriod(
  date: string,
  periods: readonly OpenPeriod[],
): boolean {
  return periods.some(
    (p) => p.start_date.slice(0, 10) <= date && date < p.end_date.slice(0, 10),
  );
}

/** The earliest and latest day an open period covers, for the date field's
 * bounds; a date between them can still fall in a closed period, which
 * `dateInOpenPeriod` checks. */
export function openBounds(
  periods: readonly OpenPeriod[],
): { min: string; max: string } | null {
  if (periods.length === 0) return null;
  const sorted = [...periods].sort((a, b) =>
    a.start_date.localeCompare(b.start_date),
  );
  const first = sorted[0] as OpenPeriod;
  const lastEnd = sorted.reduce(
    (end, p) => (p.end_date > end ? p.end_date : end),
    first.end_date,
  );
  return { min: first.start_date.slice(0, 10), max: dayBefore(lastEnd) };
}

/** The open periods in a sentence, for the date's help text. */
export function openPeriodsWords(
  periods: readonly OpenPeriod[],
): string | null {
  if (periods.length === 0) return null;
  const names = [...periods]
    .sort((a, b) => a.start_date.localeCompare(b.start_date))
    .map((p) => p.name);
  return names.length <= 4
    ? `Open periods: ${names.join(", ")}.`
    : `${names.length} periods are open, from ${names[0]} to ${names[names.length - 1]}.`;
}
