//! What the client-setup screens share: cache keys, one idempotency key for
//! each thing a person does, where a checklist item is done, and the sentence
//! for each refusal.

import { useMemo, useRef } from "react";
import {
  ApiError,
  commandIdempotencyKey,
  commandResult,
  type ExecutionResult,
  type SetupHrefKind,
} from "@finops/api-client";

import { settingsHref } from "../../app/nav";
import { workspaceKeys } from "../../lib/query";
import { firmKeys } from "../firm/api";

export const SETUP_HREF = "/app/setup";
export const CHART_HREF = "/app/setup/chart";
export const OPENING_HREF = "/app/setup/opening";
export const TEMPLATES_HREF = "/app/firm/templates";

export const PAGE = "mx-auto flex w-full max-w-app flex-col gap-4";

export const setupKeys = {
  all: (tenant: string) => [...workspaceKeys.tenant(tenant), "setup"] as const,
  checklist: (tenant: string) => [...setupKeys.all(tenant), "checklist"] as const,
  starter: (tenant: string, replaceUnused: boolean) =>
    [...setupKeys.all(tenant), "starter", replaceUnused] as const,
  opening: (tenant: string) => [...setupKeys.all(tenant), "opening"] as const,
  openingPreview: (tenant: string, batch: unknown) =>
    [...setupKeys.all(tenant), "opening-preview", batch] as const,
  chartTemplate: (tenant: string) => [...setupKeys.all(tenant), "chart-template"] as const,
  templates: (firm: string) => [...firmKeys.firm(firm), "templates"] as const,
  template: (firm: string, id: string) => [...setupKeys.templates(firm), id] as const,
};

const ITEM_HREFS: Record<SetupHrefKind, string> = {
  "settings.company": settingsHref("business"),
  "setup.chart": CHART_HREF,
  "settings.tax": settingsHref("tax"),
  "setup.opening": OPENING_HREF,
  "banking.accounts": "/app/money/bank",
  "documents.new": "/app/money/invoices/new",
};

/** The screen that does a checklist item; `null` for one this app has not got. */
export function setupHref(kind: string): string | null {
  return ITEM_HREFS[kind as SetupHrefKind] ?? null;
}

// ---------------------------------------------------------------------------
// one key for each attempt
// ---------------------------------------------------------------------------

/** The server answered and did nothing, so the next try is a new attempt. Any
 * other failure may have happened after the work was done. */
function refused(error: unknown): boolean {
  return (
    error instanceof ApiError && error.status >= 400 && error.status < 500 && error.status !== 429
  );
}

export interface Attempt {
  /** Do one thing under one key. The same payload keeps its key until the
   * server answers, so a retry after a dropped connection is recorded once;
   * after an answer the same payload is a new act (posting again what was
   * reversed). */
  hold: <T>(payload: unknown, send: (key: string) => Promise<T>) => Promise<T>;
  /** `hold`, for a call that answers with its receipt. */
  run: <T>(payload: unknown, send: (key: string) => Promise<ExecutionResult>) => Promise<T>;
}

export function useAttempt(operation: string): Attempt {
  const open = useRef<{ digest: string; key: string } | null>(null);
  return useMemo(() => {
    const hold = async <T>(payload: unknown, send: (key: string) => Promise<T>): Promise<T> => {
      const digest = commandIdempotencyKey(operation, payload);
      if (open.current?.digest !== digest) {
        open.current = { digest, key: `${operation}-${globalThis.crypto.randomUUID()}` };
      }
      try {
        const done = await send(open.current.key);
        open.current = null;
        return done;
      } catch (error) {
        if (refused(error)) open.current = null;
        throw error;
      }
    };
    return {
      hold,
      run: <T>(payload: unknown, send: (key: string) => Promise<ExecutionResult>) =>
        hold(payload, async (key) => {
          const done = await send(key);
          if (done.receipt.state !== "SUCCEEDED") {
            const { error_code: code, error_reason: reason } = done.receipt;
            throw new ApiError(409, "conflict", reason ?? "", code ?? undefined);
          }
          return commandResult<T>(done);
        }),
    };
  }, [operation]);
}

// ---------------------------------------------------------------------------
// refusals in words
// ---------------------------------------------------------------------------

const list = (text: string): string => text.split(",").join(", ");
const sentence = (text: string): string => {
  const words = text.trim();
  return words.charAt(0).toUpperCase() + words.slice(1) + (/[.!?]$/.test(words) ? "" : ".");
};

const RULES: ReadonlyArray<readonly [RegExp, string | ((found: RegExpExecArray) => string)]> = [
  [
    /opening_items_in_use:(.+)/,
    (found) =>
      `Already paid or settled: ${list(found[1] ?? "")}. Undo that before reversing the opening balances.`,
  ],
  [/opening_already_posted/, "Opening balances are already posted. Reverse them first."],
  [/opening_already_reversed/, "These opening balances were already reversed."],
  [/opening_has_problems:\d+:(.+)/, (found) => sentence(found[1] ?? "")],
  [/preview_out_of_date/, "The chart has changed since you chose the file. Check it again."],
  [/import_has_invalid_rows/, "Some rows have problems. Fix them and choose the file again."],
  [
    /template_not_available/,
    "That template can’t be used here. This workspace must be a client of its firm.",
  ],
  [
    /template_does_not_fit:([^:]*):(.+)/,
    (found) => `Account ${found[1]}: ${sentence(found[2] ?? "")}`,
  ],
  [/template_(?:invalid|conflict):(.+)/, (found) => sentence(found[1] ?? "")],
  [/reason_required/, "Say why."],
  [/reason_too_long/, "Use fewer words for the reason."],
  [
    /period:[0-9a-f-]+:state=|fiscal_period_missing|covering_period_missing|period_closed/i,
    "That date is not in an open accounting period.",
  ],
  [/capability:/, "Your role here can’t do this."],
];

export const DROPPED = "The connection dropped. Try again: it is recorded once, not twice.";

/** The server's reason alone: "[FORBIDDEN] reason (403)" is "reason". */
export const reasonOf = (error: ApiError): string =>
  error.message
    .replace(/^\[[A-Z_]+\]\s*/, "")
    .replace(/\s*\(\d{3}\)\s*$/, "")
    .trim();

/** What to tell a person when a setup command is refused. Never a code. */
export function setupRefusal(error: unknown, fallback: string): string {
  if (!(error instanceof ApiError)) return fallback;
  const reason = reasonOf(error);
  for (const [pattern, words] of RULES) {
    const found = pattern.exec(reason);
    if (found) return typeof words === "string" ? words : words(found);
  }
  if (error.code === "PERIOD_CLOSED") return "That date is not in an open accounting period.";
  if (error.status === 0 || error.status >= 500) return DROPPED;
  if (error.status === 403) return "Your role here can’t do this.";
  return fallback;
}

/** A firm-template call is not a finance command: it answers with a status and
 * a reason already in words. */
export function templateRefusal(error: unknown): string {
  if (error instanceof ApiError) {
    const reason = reasonOf(error);
    if (error.status === 403) return "Only a partner or manager can do that.";
    if (error.status === 404) return "That template is no longer available.";
    if ((error.status === 409 || error.status === 400) && reason) return sentence(reason);
  }
  return "Something went wrong. Try again.";
}
