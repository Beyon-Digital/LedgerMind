//! Work the AI starts by itself: the triggers, how to read their state
//! from the automations list, and how to turn one on or pause it.
//!
//! A trigger is an automation whose action is `AGENT_RUN`. Turning one on
//! registers it if the workspace has none that can still run and then
//! activates it; the person who activates it is the person it acts as.
//! Pausing suspends it. A trigger that used up its run limit, was cancelled or
//! was disabled never runs again: turning the kind on registers a new one
//! under a fresh name (the old name stays with the old row). Every change
//! sends the row's `expected_version`, and a change that lost a race is
//! retried once on a fresh read. A row's settings cannot be edited: changing
//! them cancels it and registers another.

import {
  ApiError,
  commandIdempotencyKey,
  financeV2Api,
  type CallOptions,
  type JsonRecord,
} from "@finops/api-client";

import type { AutomationRead } from "./finance";

export type TriggerKind =
  | "DOCUMENT_REGISTERED"
  | "BANK_IMPORT_COMMITTED"
  | "DAILY_SWEEP"
  | "TAX_RETURN_PREP";

export interface TriggerDef {
  kind: TriggerKind;
  /** The automation name; unique per workspace entity. */
  name: string;
  title: string;
  /** The agent profile the row records (the server checks it per trigger). */
  profile_id: string;
  schedule_kind: "EVENT" | "DAILY";
  schedule: JsonRecord;
  /** The most runs one UTC day may start. */
  daily_cap: number;
  /** GST returns only: the days before a due date a reminder is raised on. */
  reminder_days?: readonly number[];
}

/** What a person sets for the GST return trigger. */
export interface ReturnSettings {
  daily_cap: number;
  reminder_days: readonly number[];
}
/** The server's bounds (`agent_triggers.rs`). */
export const MAX_RETURNS_A_DAY = 10;
export const MAX_REMINDER_DAY = 15;
export const MAX_REMINDERS = 4;

/** A trigger's lifetime budget when the UI sets one up (the server's ceiling). */
export const TRIGGER_MAX_RUNS = 10_000;

export const TRIGGERS: readonly TriggerDef[] = [
  {
    kind: "DOCUMENT_REGISTERED",
    name: "AI trigger: documents you upload",
    title: "Documents you upload",
    profile_id: "agent.ap_specialist",
    schedule_kind: "EVENT",
    schedule: {},
    daily_cap: 50,
  },
  {
    kind: "BANK_IMPORT_COMMITTED",
    name: "AI trigger: bank imports",
    title: "Bank imports",
    profile_id: "agent.controller_reviewer",
    schedule_kind: "EVENT",
    schedule: {},
    daily_cap: 20,
  },
  {
    kind: "DAILY_SWEEP",
    name: "AI trigger: daily review",
    title: "Daily review",
    profile_id: "agent.controller_reviewer",
    schedule_kind: "DAILY",
    schedule: { hour_utc: 3 },
    daily_cap: 1,
  },
];

/** Shown only where there is a GST registration to file for. */
export const GST_RETURNS: TriggerDef = {
  kind: "TAX_RETURN_PREP",
  name: "AI trigger: GST returns",
  title: "GST returns",
  profile_id: "agent.tax_preparer",
  schedule_kind: "DAILY",
  schedule: { hour_utc: 3 },
  daily_cap: 5,
  reminder_days: [7, 3, 1],
};

// ---------------------------------------------------------------------------
// Reading state
// ---------------------------------------------------------------------------

/** What a person sees: always a word, never colour alone. */
export type TriggerStatus = "on" | "paused" | "not_set_up" | "limit_reached";

export const STATUS_LABEL: Record<TriggerStatus, string> = {
  on: "On",
  paused: "Paused",
  not_set_up: "Not set up",
  limit_reached: "Run limit reached",
};

const isTriggerOf = (row: AutomationRead, kind: TriggerKind): boolean =>
  row.action_kind === "AGENT_RUN" && row.action?.trigger === kind;

/** A row holds its kind's slot only while it can still run. */
const CAN_STILL_RUN: ReadonlySet<string> = new Set(["NEEDS_REVIEW", "ACTIVE", "SUSPENDED"]);

/** The row of one trigger kind that can still run, or undefined. */
export function findTrigger(
  rows: readonly AutomationRead[],
  kind: TriggerKind,
): AutomationRead | undefined {
  return rows.find((row) => isTriggerOf(row, kind) && CAN_STILL_RUN.has(row.state));
}

/** The newest row of one trigger kind in any state (the list is newest first). */
export function latestTrigger(
  rows: readonly AutomationRead[],
  kind: TriggerKind,
): AutomationRead | undefined {
  return rows.find((row) => isTriggerOf(row, kind));
}

/** `row` is the trigger that can still run; `latest` is the newest of its kind,
 * which tells a spent trigger from one never set up. */
export function triggerStatus(
  row: AutomationRead | undefined,
  latest?: AutomationRead,
): TriggerStatus {
  switch (row?.state) {
    case "ACTIVE":
      return "on";
    case "SUSPENDED":
      return "paused";
    case undefined:
      return latest?.state === "EXHAUSTED" ? "limit_reached" : "not_set_up";
    default:
      // Registered but never turned on.
      return "not_set_up";
  }
}

/** The first name of this trigger no row of the workspace uses: a retired row
 * keeps its name for good. */
export function freshName(def: TriggerDef, rows: readonly AutomationRead[]): string {
  const used = new Set(rows.map((row) => row.name));
  if (!used.has(def.name)) return def.name;
  let n = 2;
  while (used.has(`${def.name} (${n})`)) n += 1;
  return `${def.name} (${n})`;
}

/** The day cap a row carries, falling back to the trigger's default. */
export function dailyCap(row: AutomationRead | undefined, def: TriggerDef): number {
  const cap = row?.action?.daily_cap;
  return typeof cap === "number" && Number.isFinite(cap) ? cap : def.daily_cap;
}

/** The days a GST return row reminds on, most first. */
export function reminderDays(row: AutomationRead | undefined, def: TriggerDef): readonly number[] {
  const days = row?.action?.reminder_days;
  return Array.isArray(days) && days.every((day) => typeof day === "number")
    ? days
    : (def.reminder_days ?? []);
}

/** Runs started today (UTC). A counter from an earlier day is zero. */
export function runsToday(row: AutomationRead | undefined, now: Date = new Date()): number {
  if (!row || row.runs_day !== now.toISOString().slice(0, 10)) return 0;
  return row.runs_today;
}

/** Who the trigger acts as. The API has no directory of names, so the person
 * who turned it on reads as "You" and anyone else as a teammate. */
export function runsAs(row: AutomationRead | undefined, me: string | null): string | null {
  if (!row?.run_as_user_id) return null;
  return me !== null && row.run_as_user_id === me ? "You" : "Another team member";
}

// ---------------------------------------------------------------------------
// Changing state
// ---------------------------------------------------------------------------

/** Why a change did not happen, in a form the screen can word. */
export type TriggerFailure =
  | "forbidden"
  | "changed"
  | "failed"
  /** The old settings went and the new ones did not come: it is off. */
  | "left_off";

export class TriggerError extends Error {
  constructor(readonly kind: TriggerFailure) {
    super(kind);
    this.name = "TriggerError";
  }
}

function classify(code: string | null | undefined, status?: number): TriggerFailure {
  if (status === 403 || code === "FORBIDDEN") return "forbidden";
  if (status === 409 || /VERSION_CONFLICT|IDEMPOTENCY_CONFLICT/.test(code ?? "")) return "changed";
  return "failed";
}

interface Receipt {
  state?: string;
  error_code?: string | null;
  result?: { automation?: AutomationRead } | null;
}

/** Post one automation command and return the automation it answered with. */
async function post(
  operation: string,
  payload: JsonRecord,
  options: CallOptions,
): Promise<AutomationRead> {
  // The key is derived from the payload, so a retry of the same attempt
  // replays the recorded result instead of acting twice.
  const key = commandIdempotencyKey(operation, payload);
  let receipt: Receipt | undefined;
  try {
    receipt = (await financeV2Api.commandWithRecovery(operation, payload, key, options))
      .receipt as unknown as Receipt;
  } catch (e) {
    throw new TriggerError(e instanceof ApiError ? classify(e.code, e.status) : "failed");
  }
  const automation = receipt?.result?.automation;
  if (receipt?.state !== "SUCCEEDED" || !automation) {
    throw new TriggerError(classify(receipt?.error_code));
  }
  return automation;
}

function register(def: TriggerDef, name: string, options: CallOptions): Promise<AutomationRead> {
  return post(
    "agent.automation.register",
    {
      name,
      profile_id: def.profile_id,
      book_id: null,
      schedule_kind: def.schedule_kind,
      schedule: def.schedule,
      action_kind: "AGENT_RUN",
      action: {
        trigger: def.kind,
        daily_cap: def.daily_cap,
        ...(def.reminder_days ? { reminder_days: [...def.reminder_days] } : {}),
      },
      approval_mode: "REQUIRED",
      max_runs: TRIGGER_MAX_RUNS,
    },
    options,
  );
}

function transition(
  operation: `agent.automation.${"activate" | "suspend" | "cancel"}`,
  row: Pick<AutomationRead, "automation_id" | "row_version">,
  options: CallOptions,
): Promise<AutomationRead> {
  return post(
    operation,
    { automation_id: row.automation_id, expect_version: row.row_version },
    options,
  );
}

/** Run `attempt` on the rows we have; if it lost a race, read again and try once
 * more on what is there now. */
async function withOneRetry(
  rows: readonly AutomationRead[],
  refetch: () => Promise<readonly AutomationRead[]>,
  attempt: (rows: readonly AutomationRead[]) => Promise<AutomationRead>,
): Promise<AutomationRead> {
  try {
    return await attempt(rows);
  } catch (e) {
    if (!(e instanceof TriggerError) || e.kind !== "changed") throw e;
    return attempt(await refetch());
  }
}

/** Turn a trigger on: register it if the workspace has none that can still run,
 * then activate. */
export function turnOnTrigger(
  def: TriggerDef,
  rows: readonly AutomationRead[],
  refetch: () => Promise<readonly AutomationRead[]>,
  options: CallOptions = {},
): Promise<AutomationRead> {
  return withOneRetry(rows, refetch, async (current) => {
    const live = findTrigger(current, def.kind);
    // Someone else turned it on while we were looking: nothing left to do.
    if (live?.state === "ACTIVE") return live;
    const registered = live ?? (await register(def, freshName(def, current), options));
    return transition("agent.automation.activate", registered, options);
  });
}

const sameSettings = (row: AutomationRead, def: TriggerDef): boolean =>
  dailyCap(row, def) === def.daily_cap &&
  [...reminderDays(row, def)].sort().join() === [...(def.reminder_days ?? [])].sort().join();

/** Turn a trigger on with the settings in `def`. A row that has others is
 * cancelled and a new one registered, since a row cannot be edited. */
export function turnOnWith(
  def: TriggerDef,
  rows: readonly AutomationRead[],
  refetch: () => Promise<readonly AutomationRead[]>,
  options: CallOptions = {},
): Promise<AutomationRead> {
  let removed = false;
  return withOneRetry(rows, refetch, async (current) => {
    const live = findTrigger(current, def.kind);
    if (live && sameSettings(live, def)) return turnOnTrigger(def, current, refetch, options);
    if (live) {
      await transition("agent.automation.cancel", live, options);
      removed = true;
    }
    const registered = await register(def, freshName(def, current), options);
    return transition("agent.automation.activate", registered, options);
  }).catch((e: unknown) => {
    throw removed ? new TriggerError("left_off") : e;
  });
}

/** Pause a trigger that is on. */
export function pauseTrigger(
  kind: TriggerKind,
  rows: readonly AutomationRead[],
  refetch: () => Promise<readonly AutomationRead[]>,
  options: CallOptions = {},
): Promise<AutomationRead> {
  return withOneRetry(rows, refetch, async (current) => {
    const live = findTrigger(current, kind);
    if (!live) throw new TriggerError("changed");
    // Already paused by someone else: nothing left to do.
    if (live.state !== "ACTIVE") return live;
    return transition("agent.automation.suspend", live, options);
  });
}
