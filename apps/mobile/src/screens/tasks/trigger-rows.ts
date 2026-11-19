import {
  TRIGGER_RUN_TITLE,
  triggerFailureWords,
  triggerRunAttention,
  triggerStartedText,
  type TriggerRun,
  type TriggerRunAttention,
} from "@finops/api-client";
import type { IconName } from "@finops/icons";

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

function count(n: number, unit: string): string {
  return `${n} ${unit}${n === 1 ? "" : "s"}`;
}

/** The distance between two instants in words ("5 hours", "2 days"), without a
 * direction. `null` when the timestamp is not a date. */
function span(iso: string | null | undefined, now: number): string | null {
  if (!iso) return null;
  const at = Date.parse(iso);
  if (Number.isNaN(at)) return null;
  const abs = Math.abs(at - now);
  if (abs < MINUTE) return "less than a minute";
  if (abs < HOUR) return count(Math.round(abs / MINUTE), "minute");
  if (abs < DAY) return count(Math.round(abs / HOUR), "hour");
  return count(Math.round(abs / DAY), "day");
}

function ago(iso: string | null | undefined, now: number): string | null {
  const words = span(iso, now);
  return words ? `${words} ago` : null;
}

/** The time left to review a draft, or how long ago it lapsed; when the draft
 * has no expiry, when the run started. */
function awaitingWhen(run: TriggerRun, now: number): string | null {
  const expires = run.proposal?.expires_at ?? null;
  const left = span(expires, now);
  if (left) {
    return Date.parse(expires ?? "") < now
      ? `Expired ${left} ago`
      : `Expires in ${left}`;
  }
  const started = ago(run.created_at, now);
  return started ? `Started ${started}` : null;
}

const STATUS: Record<
  TriggerRunAttention,
  { label: string; tone: "warning" | "danger" | "neutral" }
> = {
  awaiting: { label: "To review", tone: "warning" },
  failed: { label: "Failed", tone: "danger" },
  expired: { label: "Expired", tone: "neutral" },
};

const ICON: Record<TriggerRunAttention, IconName> = {
  awaiting: "tasks",
  failed: "warning",
  expired: "tasks",
};

export interface TriggerTaskRow {
  key: string;
  title: string;
  subtitle: string;
  /** Always a text label: the state is never carried by its colour alone. */
  status: { label: string; tone: "warning" | "danger" | "neutral" };
  icon: IconName;
  /** A draft to review opens its approval; anything else opens the
   * conversation the run lives in. */
  route: string;
}

/** An automatic run that needs a person, as one Tasks row; `null` for a run
 * that finished with nothing to decide. */
export function triggerTaskRow(
  run: TriggerRun,
  now: number = Date.now(),
): TriggerTaskRow | null {
  const state = triggerRunAttention(run);
  if (!state) return null;
  const proposal = run.proposal;
  let detail: string | null;
  let when: string | null;
  if (state === "awaiting") {
    detail = proposal?.headline ?? null;
    when = awaitingWhen(run, now);
  } else if (state === "failed") {
    detail = triggerFailureWords(run.error_code);
    const failed = ago(run.updated_at, now);
    when = failed ? `Failed ${failed}` : null;
  } else {
    detail = proposal?.headline ?? null;
    const lapsed = ago(proposal?.expires_at ?? run.updated_at, now);
    when = lapsed ? `Expired ${lapsed}` : null;
  }
  return {
    key: `trigger:${run.run_id}`,
    title: TRIGGER_RUN_TITLE[state],
    // The row shows one line: what and when come first, the cause last.
    subtitle: [detail, when, triggerStartedText(run.kind)]
      .filter(Boolean)
      .join(" · "),
    status: STATUS[state],
    icon: ICON[state],
    route:
      state === "awaiting"
        ? `/ask/proposal?run=${encodeURIComponent(run.run_id)}`
        : `/ask?conversation=${encodeURIComponent(run.conversation_id)}`,
  };
}
