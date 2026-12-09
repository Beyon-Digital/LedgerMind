//! A stand-in server for the tests of Home, Tasks and Done for you: the reads
//! (`needs_you`, `done_for_you`, `coming_up`, members, periods), the commands
//! and the few v1 routes a row can call. Not shipped: only the tests import it.

import { vi } from "vitest";
import {
  configureClientEnvironment,
  type AiActivityEntry,
  type Autonomy,
  type ComingUpItem,
  type DoneForYouItem,
  type NeedItem,
} from "@finops/api-client";

export const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });

export const BOOK = "book-1";
export const ME = "u-me";
export const ASHA = "u-asha";

export const hoursFromNow = (h: number) => new Date(Date.now() + h * 3_600_000).toISOString();

export function needItem(over: Partial<NeedItem> = {}): NeedItem {
  return {
    key: "approval:a1",
    kind: "approval",
    id: "a1",
    title: "Approve reopening a closed period",
    detail: null,
    who: "Asha",
    created_at: hoursFromNow(-3),
    expires_at: hoursFromNow(20),
    amount: null,
    currency: null,
    readable: null,
    rule: null,
    waiting_reason: { code: "approval", words: "Waiting for your decision" },
    decide: {
      kind: "inline",
      approve: { via: "workflow.approval.decide", id: "a1" },
      reject: { via: "workflow.approval.decide", id: "a1" },
    },
    open: null,
    record: null,
    ...over,
  };
}

export function doneItem(over: Partial<DoneForYouItem> = {}): DoneForYouItem {
  return {
    approval_id: "d1",
    operation: "journal.post",
    amount: "1200.0000",
    currency: "INR",
    requested_at: hoursFromNow(-5),
    ran_at: hoursFromNow(-5),
    channel: "REST",
    channel_words: "a tool call over REST",
    readable: {
      version: 2,
      headline: "Post a journal of 1200.0000 INR dated 2026-11-18",
      amount: "1200.0000",
      currency: "INR",
      changes: [],
      accounts: { kind: "none", reason: "No ledger account is touched." },
      tax: { kind: "none", reason: "No tax is recorded on this journal." },
      lines: [],
      model_text: [],
      undo: "A person can undo it by posting a reversing journal.",
    },
    rule: {
      outcome_words: "Done on its own",
      rule_words: "Post journals up to 5000.0000 INR in an open period",
      text: "Done on its own: Post journals up to 5000.0000 INR in an open period",
    },
    state: "done",
    state_words: "Done",
    reviewed: null,
    undone: null,
    compensated: null,
    undo: {
      available: true,
      reason: null,
      words: "Undo",
      compensator: "journal.reverse",
      date_choice: true,
    },
    record: { kind: "journal", id: "j1" },
    ...over,
  };
}

export function comingItem(over: Partial<ComingUpItem> = {}): ComingUpItem {
  return {
    key: "payable_due:p1",
    kind: "payable_due",
    id: "p1",
    date: "2026-11-22",
    overdue: false,
    when_words: "In 2 days",
    title: "Bill VB-9 from Acme Supplies falls due",
    why: "Due on 22 Nov and still open.",
    amount: "450.0000",
    currency: "INR",
    open: { href_kind: "bill", id: "bill-9" },
    record: { kind: "bill", id: "bill-9" },
    offer: null,
    ...over,
  };
}

/** The autonomy read under "Review everything", for an owner who may change it. */
export function autonomyRead(over: Partial<Autonomy> = {}): Autonomy {
  return {
    preset: "review_everything",
    label: "Review everything",
    summary: "Nothing is done on its own: every change Copilot proposes waits for a person.",
    revision: 3,
    policy_set_id: "set-1",
    changed_by_name: "Asha Rao",
    changed_at: hoursFromNow(-48),
    cap: null,
    currency: null,
    base_currency: "INR",
    default_words: "Anything no rule covers waits for a person",
    rules: [],
    always_person: [
      "Releasing a payment always needs a person",
      "Marking a return filed always needs a person",
    ],
    never: ["Copilot can never change these settings", "Copilot can never decide an approval"],
    can_change: true,
    who_can_change: "Only the company owner can change this",
    ...over,
  };
}

/** The autonomy read under "Routine on its own" with a cap. */
export function routineRead(cap = "5000.0000", over: Partial<Autonomy> = {}): Autonomy {
  return autonomyRead({
    preset: "routine_on_its_own",
    label: "Routine on its own",
    summary: `Journals up to ${cap} INR dated in an open period are posted on their own. Writes into a period that is not open are refused. Everything else waits for a person.`,
    cap,
    currency: "INR",
    rules: [
      {
        rule_key: "routine_journal",
        effect: "ALLOW",
        words: `Post journals up to ${cap} INR in an open period`,
      },
    ],
    ...over,
  });
}

let entrySeq = 0;

/** One entry of the AI activity log: a governed write the policy let through. */
export function activityEntry(over: Partial<AiActivityEntry> = {}): AiActivityEntry {
  entrySeq += 1;
  const id = `ent-${entrySeq}`;
  return {
    key: `approval:${id}`,
    kind: "approval",
    at: hoursFromNow(-entrySeq),
    approval_id: id,
    decision_id: null,
    audit_id: null,
    operation: "journal.post",
    operation_words: "Post a journal",
    headline: `Post a journal of 1200.0000 INR dated 2026-11-18 (${id})`,
    amount: "1200.0000",
    currency: "INR",
    channel: "REST",
    channel_words: "a tool call over REST",
    outcome: "done_on_its_own",
    outcome_words: "Done on its own",
    started_by: null,
    decided: null,
    readable: null,
    rule: {
      outcome_words: "Done on its own",
      rule_words: "Post journals up to 5000.0000 INR in an open period",
      text: "Done on its own: Post journals up to 5000.0000 INR in an open period",
    },
    grouped: false,
    note: null,
    record: { kind: "journal", id: `j-${id}` },
    ran_at: hoursFromNow(-entrySeq),
    reviewed: null,
    undone: null,
    compensated: null,
    undo: {
      available: true,
      reason: null,
      words: "Undo",
      compensator: "journal.reverse",
      date_choice: true,
    },
    ...over,
  };
}

type Receipt = Record<string, unknown>;

export interface World {
  needs: NeedItem[];
  done: DoneForYouItem[];
  unreviewed: number;
  coming: ComingUpItem[];
  autonomy: Autonomy;
  /** The AI activity log, newest first; the stand-in applies the filters. */
  activity: AiActivityEntry[];
  /** Rows the stand-in examines per activity call; a filter that matches rarely
   * then answers an empty page with a cursor, as the server does. `null` is all. */
  activityScan: number | null;
  /** The query of every activity read, in order. */
  activityReads: URLSearchParams[];
  periods: unknown[];
  members: unknown[];
  /** The pending suggestions the accept dialog reads. */
  suggestions: unknown[];
  /** Rows per Needs-you page when a test pages; `null` honours the limit asked. */
  pageSize: number | null;
  /** Reads that fail: `needs`, `needs_next` (the second page), `done`,
   * `done_next`, `coming`, `members`, `autonomy`, `activity`, `activity_next`. */
  fail: Set<string>;
  /** The receipt a command answers, by operation. Unset answers success. */
  commands: Record<string, (payload: Record<string, unknown>, key: string) => Receipt | Response>;
  /** A command that waits for this promise before it answers, by operation. */
  hold: Record<string, Promise<void>>;
  /** v1 routes by `METHOD path`. */
  http: Record<string, () => Response>;
  calls: Array<{ method: string; path: string; body: unknown; headers: Record<string, string> }>;
  /** Home's cards and chart. Their reads fail with `banks`, `invoices`,
   * `bills`, `income` or `cash` in `fail`. */
  accounts: unknown[];
  invoices: unknown[];
  bills: unknown[];
  income: unknown[];
  cash: unknown[];
}

export function makeWorld(over: Partial<World> = {}): World {
  return {
    needs: [],
    done: [],
    unreviewed: 0,
    coming: [],
    autonomy: autonomyRead(),
    activity: [],
    activityScan: null,
    activityReads: [],
    periods: [],
    members: [
      { membership_id: "m-me", user_id: ME, label: "Me", is_you: true, role: "OWNER" },
      { membership_id: "m-asha", user_id: ASHA, label: "Asha", is_you: false, role: "MEMBER" },
    ],
    suggestions: [],
    pageSize: null,
    fail: new Set(),
    commands: {},
    hold: {},
    http: {},
    calls: [],
    accounts: [],
    invoices: [],
    bills: [],
    income: [],
    cash: [],
    ...over,
  };
}

export const succeeded = (result: unknown = {}): Receipt => ({ state: "SUCCEEDED", result });
export const refused = (reason: string, code = "FORBIDDEN"): Receipt => ({
  state: "DENIED",
  error_code: code,
  error_reason: reason,
});

/** What the server really does with a refused write: an HTTP error whose body
 * carries the code and the reason, not a receipt. */
export const refusedOverHttp = (reason: string, code = "FORBIDDEN", status = 403): Response =>
  json({ error: { code, reason, next_action: null } }, status);

/** A decided row leaves the server's list: it is named by its own id or by the
 * id its deciding path takes (a bill's, for a bill approval). */
function settle(world: World, id: unknown): void {
  world.needs = world.needs.filter(
    (item) => item.id !== id && !(item.decide.kind === "inline" && item.decide.approve.id === id),
  );
}

export function install(world: World): void {
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => "tenant-x",
    fetchImpl: vi.fn(async (input, init = {}) => {
      const url = new URL(String(input));
      const path = url.pathname;
      const method = init.method ?? "GET";
      const body = typeof init.body === "string" ? (JSON.parse(init.body) as unknown) : undefined;
      if (method !== "GET") {
        const headers = Object.fromEntries(new Headers(init.headers).entries());
        world.calls.push({ method, path, body, headers });
      }

      if (path.endsWith("/reads/workflow/needs_you")) {
        const cursor = url.searchParams.get("cursor");
        if (world.fail.has(cursor ? "needs_next" : "needs")) return json({ error: "down" }, 500);
        const limit = world.pageSize ?? Number(url.searchParams.get("limit") ?? 25);
        const start = cursor ? Number(cursor) : 0;
        const items = world.needs.slice(start, start + limit);
        const next = start + limit < world.needs.length ? String(start + limit) : null;
        return json({ ok: true, data: { items, next_cursor: next, count: world.needs.length } });
      }
      if (path.endsWith("/reads/copilot/done_for_you")) {
        const cursor = url.searchParams.get("cursor");
        if (world.fail.has(cursor ? "done_next" : "done")) return json({ error: "down" }, 500);
        const limit = world.pageSize ?? Number(url.searchParams.get("limit") ?? 20);
        const start = cursor ? Number(cursor) : 0;
        const next = start + limit < world.done.length ? String(start + limit) : null;
        return json({
          ok: true,
          data: {
            items: world.done.slice(start, start + limit),
            next_cursor: next,
            unreviewed: world.unreviewed,
            window_days: 30,
          },
        });
      }
      if (path.endsWith("/reads/reporting/coming_up")) {
        if (world.fail.has("coming")) return json({ error: "down" }, 500);
        return json({
          ok: true,
          data: {
            today: "2026-11-20",
            days: Number(url.searchParams.get("days") ?? 14),
            timezone: "Asia/Kolkata",
            count: world.coming.length,
            items: world.coming,
          },
        });
      }
      const card = (name: string, data: unknown) =>
        world.fail.has(name) ? json({ error: "down" }, 500) : json({ ok: true, data });
      if (path.endsWith("/reads/banking/account_summaries")) {
        return card("banks", { items: world.accounts });
      }
      if (path.endsWith("/reads/commercial/status_totals")) {
        return url.searchParams.get("kind") === "BILL"
          ? card("bills", { items: world.bills })
          : card("invoices", { items: world.invoices });
      }
      if (path.endsWith("/reads/reporting/income_statement_monthly")) {
        return card("income", { items: world.income });
      }
      if (path.endsWith("/reads/reporting/cash_flow_monthly")) {
        return card("cash", { items: world.cash });
      }
      if (path.endsWith("/reads/workflow/autonomy")) {
        if (world.fail.has("autonomy")) return json({ error: "down" }, 500);
        return json({ ok: true, data: world.autonomy });
      }
      if (path.endsWith("/reads/copilot/ai_activity")) {
        const cursor = url.searchParams.get("cursor");
        world.activityReads.push(url.searchParams);
        if (world.fail.has(cursor ? "activity_next" : "activity")) {
          return json({ error: "down" }, 500);
        }
        const param = (name: string) => url.searchParams.get(name);
        const day = (entry: AiActivityEntry) => entry.at.slice(0, 10);
        const matches = (entry: AiActivityEntry) =>
          (!param("outcome") || entry.outcome === param("outcome")) &&
          (!param("channel") || entry.channel === param("channel")) &&
          (!param("from") || day(entry) >= (param("from") as string)) &&
          (!param("to") || day(entry) <= (param("to") as string));
        const limit = Number(param("limit") ?? 25);
        const start = cursor ? Number(cursor) : 0;
        const scan = world.activityScan ?? world.activity.length;
        const items: AiActivityEntry[] = [];
        let at = start;
        while (at < world.activity.length && at - start < scan && items.length < limit) {
          const entry = world.activity[at] as AiActivityEntry;
          if (matches(entry)) items.push(entry);
          at += 1;
        }
        return json({
          ok: true,
          data: { items, next_cursor: at < world.activity.length ? String(at) : null },
        });
      }
      if (path === "/api/v2/finance/identity/members") {
        if (world.fail.has("members")) return json({ error: "down" }, 500);
        return json({ ok: true, data: { items: world.members } });
      }
      if (path.endsWith("/context/active_primary_book")) return json({ ok: true, data: BOOK });
      if (path.endsWith("/core/fiscal_periods")) {
        return json({ ok: true, data: { items: world.periods } });
      }
      if (path === "/api/v1/copilot/suggestions/pending") return json(world.suggestions);

      const command = path.match(/\/commands\/([^/]+)$/);
      if (command && command[1]) {
        const request = body as { idempotency_key: string; payload: Record<string, unknown> };
        await world.hold[command[1]];
        const handler = world.commands[command[1]];
        const answer = handler ? handler(request.payload, request.idempotency_key) : succeeded({});
        if (answer instanceof Response) return answer;
        const receipt = answer;
        if (receipt["state"] === "SUCCEEDED") {
          const payload = request.payload;
          settle(world, payload["approval_id"] ?? payload["bill_id"] ?? payload["suggestion_id"]);
        }
        return json({ receipt, effects: [] });
      }

      const handler = world.http[`${method} ${path}`];
      if (handler) {
        const response = handler();
        if (response.ok) settle(world, path.split("/").at(-2));
        return response;
      }
      return json({ ok: true, data: null });
    }) as typeof fetch,
  });
}
