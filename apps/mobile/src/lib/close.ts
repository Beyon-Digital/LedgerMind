//! UX v2.0.1 lifecycle lane — the month-end close data layer.
//!
//! Wraps `close.run.open` → `close.readiness.evaluate` → `close.period.commit`
//! (SOFT_CLOSED then CLOSED; the gate re-evaluates live under the period lock)
//! plus the `close/*` reads. Everything here is server-authoritative: no
//! client-side verdict math and no optimistic "closed" — a denied commit is
//! surfaced with its recorded blocker set, never hidden.

import {
  ApiError,
  commandIdempotencyKey,
  financeV2,
  financeV2Api,
  unwrapV2Read,
  type CallOptions,
  type ExecutionResult,
  type FiscalPeriodRead,
  type JsonRecord,
  type JsonValue,
  type UuidString,
} from "@finops/api-client";
import { decide } from "./attempt-key";

// ---------------------------------------------------------------------------
// Wire shapes (decoded defensively — reads return JsonRecord rows)
// ---------------------------------------------------------------------------

export interface CloseDefinition {
  definition_id: UuidString;
  entity_id: UuidString;
  book_id: UuidString;
  code: string;
  name: string;
  version: number;
  status: string;
}

export interface CloseCheck {
  check_key: string;
  ordinal: number;
  kind: string;
  level: string;
  evidence_required: boolean;
  waivable: boolean;
}

export interface CloseRun {
  run_id: UuidString;
  entity_id: UuidString;
  book_id: UuidString;
  fiscal_period_id: UuidString;
  definition_id: UuidString;
  definition_version: number;
  status: string;
  row_version: number;
}

/** One check verdict inside a readiness evaluation / commit result. */
export interface CheckOutcome {
  check_key: string;
  kind: string;
  level: string;
  verdict: string;
  source_version: JsonValue;
  detail: JsonValue;
}

/** `close.readiness.evaluate` result body. */
export interface ReadinessResult {
  snapshot_id: UuidString;
  run_id: UuidString;
  book_head: number;
  results: CheckOutcome[];
  hard_blockers: string[];
}

/** `close.period.commit` result body. */
export interface CommitResult {
  run_id: UuidString;
  to_state: string;
  snapshot_id: UuidString;
  results: CheckOutcome[];
  waived: string[];
  signoffs_carried: boolean;
  deny_reason: string | null;
  period_state: string;
}

export type CloseStage = "SOFT_CLOSED" | "CLOSED";

// ---------------------------------------------------------------------------
// Defensive decoding
// ---------------------------------------------------------------------------

function rec(value: JsonValue | undefined): JsonRecord {
  return value != null && typeof value === "object" && !Array.isArray(value)
    ? (value as JsonRecord)
    : {};
}

function str(value: JsonValue | undefined): string {
  return typeof value === "string" ? value : "";
}

function num(value: JsonValue | undefined): number {
  const n = Number(value);
  return Number.isFinite(n) ? n : 0;
}

function strList(value: JsonValue | undefined): string[] {
  return Array.isArray(value)
    ? value.filter((v): v is string => typeof v === "string")
    : [];
}

function decodeOutcome(value: JsonValue | undefined): CheckOutcome {
  const r = rec(value);
  return {
    check_key: str(r.check_key),
    kind: str(r.kind),
    level: str(r.level),
    verdict: str(r.verdict),
    source_version: r.source_version ?? null,
    detail: r.detail ?? null,
  };
}

export function decodeRun(value: JsonValue | undefined): CloseRun {
  const r = rec(value);
  return {
    run_id: str(r.run_id),
    entity_id: str(r.entity_id),
    book_id: str(r.book_id),
    fiscal_period_id: str(r.fiscal_period_id),
    definition_id: str(r.definition_id),
    definition_version: num(r.definition_version),
    status: str(r.status),
    row_version: num(r.row_version),
  };
}

export function decodeReadiness(value: JsonValue | undefined): ReadinessResult {
  const r = rec(value);
  return {
    snapshot_id: str(r.snapshot_id),
    run_id: str(r.run_id),
    book_head: num(r.book_head),
    results: Array.isArray(r.results) ? r.results.map(decodeOutcome) : [],
    hard_blockers: strList(r.hard_blockers),
  };
}

export function decodeCommit(value: JsonValue | undefined): CommitResult {
  const r = rec(value);
  return {
    run_id: str(r.run_id),
    to_state: str(r.to_state),
    snapshot_id: str(r.snapshot_id),
    results: Array.isArray(r.results) ? r.results.map(decodeOutcome) : [],
    waived: strList(r.waived),
    signoffs_carried: r.signoffs_carried === true,
    deny_reason: typeof r.deny_reason === "string" ? r.deny_reason : null,
    period_state: str(r.period_state),
  };
}

// ---------------------------------------------------------------------------
// Reads
// ---------------------------------------------------------------------------

export async function listCloseDefinitions(
  bookId: string,
  options: CallOptions = {},
): Promise<CloseDefinition[]> {
  const rows = unwrapV2Read<JsonValue>(
    await financeV2.reads.readCloseListDefinitions(
      { book_id: bookId },
      options,
    ),
  );
  const items = Array.isArray(rows) ? rows : rec(rows).items;
  if (!Array.isArray(items)) return [];
  return items.map((row) => {
    const r = rec(row);
    return {
      definition_id: str(r.definition_id),
      entity_id: str(r.entity_id),
      book_id: str(r.book_id),
      code: str(r.code),
      name: str(r.name) || str(r.code),
      version: num(r.version),
      status: str(r.status),
    };
  });
}

export async function listCloseChecks(
  definition: CloseDefinition,
  options: CallOptions = {},
): Promise<CloseCheck[]> {
  const rows = unwrapV2Read<JsonValue>(
    await financeV2.reads.readCloseListChecks(
      {
        definition_id: definition.definition_id,
        definition_version: definition.version,
      },
      options,
    ),
  );
  const items = Array.isArray(rows) ? rows : rec(rows).items;
  if (!Array.isArray(items)) return [];
  return items
    .map((row) => {
      const r = rec(row);
      return {
        check_key: str(r.check_key),
        ordinal: num(r.ordinal),
        kind: str(r.kind),
        level: str(r.level),
        evidence_required: r.evidence_required === true,
        waivable: r.waivable === true,
      };
    })
    .sort((a, b) => a.ordinal - b.ordinal);
}

export async function getCloseRun(
  runId: string,
  options: CallOptions = {},
): Promise<CloseRun | null> {
  const row = unwrapV2Read<JsonValue>(
    await financeV2.reads.readCloseGetRun({ run_id: runId }, options),
  );
  if (row == null) return null;
  const run = decodeRun(row);
  return run.run_id ? run : null;
}

export async function listFiscalPeriods(
  bookId: string,
  options: CallOptions = {},
): Promise<FiscalPeriodRead[]> {
  return (await financeV2Api.reads.fiscalPeriods(bookId, options)).items;
}

// ---------------------------------------------------------------------------
// Commands — persistent idempotency + receipt recovery
// ---------------------------------------------------------------------------

/** `close.run.open` — the run id is server-derived from
 * (entity, book, period, key); a stable content key replays the same run.
 * When another open run already covers the period the server answers
 * IDEMPOTENCY_CONFLICT with reason `close_runs:<run_id>` — the caller adopts
 * that run rather than fabricating a second one. */
export async function openCloseRun(
  bookId: string,
  definitionId: string,
  fiscalPeriodId: string,
  options: CallOptions = {},
): Promise<CloseRun> {
  const payload: JsonRecord = {
    definition_id: definitionId,
    fiscal_period_id: fiscalPeriodId,
  };
  // A period can be closed, reopened and closed again: each opens a new run.
  const exec: ExecutionResult = await decide(
    "close.run.open",
    [bookId, payload],
    (key) =>
      financeV2Api.commandWithRecovery("close.run.open", payload, key, {
        ...options,
        headers: { "x-book-id": bookId, ...options.headers },
      }),
  );
  // The open receipt nests the run: {run:{…}} — the adopt path decodes the
  // flat get_run shape instead, so keep both branches honest.
  const result = exec.receipt.result;
  const run =
    result != null && typeof result === "object" && !Array.isArray(result)
      ? ((result as JsonRecord).run ?? result)
      : result;
  return decodeRun(run);
}

/** Extract the existing open run's id from an IDEMPOTENCY_CONFLICT error
 * (`reason` is `close_runs:<uuid>`) so the UI can adopt the live run. */
export function conflictRunId(error: unknown): string | null {
  if (!(error instanceof ApiError) || error.code !== "IDEMPOTENCY_CONFLICT")
    return null;
  const match = /close_runs:([0-9a-fA-F-]{36})/.exec(error.message);
  return match?.[1] ?? null;
}

/** `close.readiness.evaluate` — every call is a NEW evaluation (a fresh key
 * records a fresh snapshot); it never rewrites the run's row_version. */
export async function evaluateReadiness(
  bookId: string,
  runId: string,
  expectedVersion: number,
  options: CallOptions = {},
): Promise<ReadinessResult> {
  const payload: JsonRecord = {
    run_id: runId,
    expected_version: expectedVersion,
  };
  // Fresh evaluation per call — the nonce keeps the key unique so a re-check
  // can never replay yesterday's snapshot as today's readiness.
  const key = commandIdempotencyKey("close.readiness.evaluate", {
    ...payload,
    issued_at: Date.now(),
  });
  const exec = await financeV2Api.commandWithRecovery(
    "close.readiness.evaluate",
    payload,
    key,
    {
      ...options,
      headers: { "x-book-id": bookId, ...options.headers },
    },
  );
  return decodeReadiness(exec.receipt.result);
}

/** `close.period.commit` — content-keyed: retries replay the same decision,
 * never double-commit. Scopes stay SHORT: the server caps idempotency keys
 * at 128 chars, and `scope-bookid-state` + the 64-char payload hash would
 * overflow it. A gate denial comes back as FORBIDDEN (403); the caller
 * re-evaluates to render the recorded blocker set. */
export async function commitClosePeriod(
  bookId: string,
  runId: string,
  toState: CloseStage,
  expectedVersion: number,
  options: CallOptions = {},
): Promise<CommitResult> {
  const payload: JsonRecord = {
    run_id: runId,
    to_state: toState,
    expected_version: expectedVersion,
    waiver_note: null,
  };
  const exec = await decide("close.period.commit", [bookId, payload], (key) =>
    financeV2Api.commandWithRecovery("close.period.commit", payload, key, {
      ...options,
      headers: { "x-book-id": bookId, ...options.headers },
    }),
  );
  return decodeCommit(exec.receipt.result);
}

// ---------------------------------------------------------------------------
// Pure helpers (unit-tested)
// ---------------------------------------------------------------------------

const GREEN_VERDICTS = new Set(["PASS", "WAIVED"]);

export function isGreenCheck(outcome: CheckOutcome): boolean {
  return GREEN_VERDICTS.has(outcome.verdict);
}

/** The checks standing between this run and commit — HARD-level rows that
 * are not green, plus any check_key the gate named in `hard_blockers` even
 * if the row resolved green elsewhere. */
export function blockingChecks(
  result: Pick<ReadinessResult, "results" | "hard_blockers">,
): CheckOutcome[] {
  const named = new Set(result.hard_blockers);
  const hard = result.results.filter(
    (r) => r.level === "HARD" && !isGreenCheck(r),
  );
  for (const key of named) {
    if (!hard.some((r) => r.check_key === key)) {
      const row = result.results.find((r) => r.check_key === key);
      if (row) hard.push(row);
    }
  }
  return hard;
}

export function isBlocked(
  result: Pick<ReadinessResult, "results" | "hard_blockers">,
): boolean {
  return blockingChecks(result).length > 0;
}

/** Advisory (SOFT) failures — surfaced as warnings, never blockers. */
export function advisoryChecks(
  result: Pick<ReadinessResult, "results">,
): CheckOutcome[] {
  return result.results.filter((r) => r.level !== "HARD" && !isGreenCheck(r));
}

/** The period the close journey targets: the earliest OPEN period (periods
 * close in order), else the earliest SOFT_CLOSED one awaiting a full close. */
export function pickClosePeriod(
  periods: FiscalPeriodRead[],
): FiscalPeriodRead | null {
  const byStart = (a: FiscalPeriodRead, b: FiscalPeriodRead) =>
    a.start_date.localeCompare(b.start_date) || a.seq - b.seq;
  const open = periods.filter((p) => p.state === "OPEN").sort(byStart);
  if (open.length > 0) return open[0]!;
  const soft = periods.filter((p) => p.state === "SOFT_CLOSED").sort(byStart);
  return soft[0] ?? null;
}

/** Commit stages needed to take `period.state` to CLOSED. */
export function commitStages(periodState: string): CloseStage[] {
  if (periodState === "OPEN") return ["SOFT_CLOSED", "CLOSED"];
  if (periodState === "SOFT_CLOSED") return ["CLOSED"];
  return [];
}

/** Human label for a check_key / kind (`bank_reconciliation` →
 * "Bank reconciliation"). Unknown keys render their own text — never a
 * fabricated label that hides the real check. */
export function checkTitle(
  outcome: Pick<CheckOutcome, "check_key" | "kind">,
): string {
  const raw = outcome.check_key || outcome.kind;
  return raw
    .toLowerCase()
    .split(/[_-]+/)
    .filter(Boolean)
    .map((w) => w[0]!.toUpperCase() + w.slice(1))
    .join(" ");
}

export interface CheckResolution {
  /** Where the underlying work lives (native route). */
  href: string;
  /** CTA label. */
  label: string;
}

/** Map a check kind to the surface that resolves it — navigation only,
 * never a fake fix. */
export function resolutionForCheck(kind: string): CheckResolution | null {
  switch (kind) {
    case "BANK_RECONCILIATION":
      return { href: "/banking", label: "Open bank activity" };
    case "AR_AP_CONTROL_TIE_OUT":
      return { href: "/accounting/accounts", label: "Open accounting" };
    case "INVENTORY_GL_TIE_OUT":
      return { href: "/inventory", label: "Open inventory" };
    case "SUSPENSE_REVIEW":
      return { href: "/accounting/accounts", label: "Open accounting" };
    case "SCHEDULED_POSTINGS":
      return { href: "/tasks", label: "Open Inbox" };
    case "INTERCOMPANY_BALANCE":
      return { href: "/reports", label: "Open group reporting" };
    case "CONTROL_FINDINGS":
      return { href: "/automations", label: "Open audit" };
    case "OPEN_WORK_ITEMS":
      return { href: "/tasks", label: "Open Inbox" };
    default:
      return null;
  }
}

export function verdictLabel(verdict: string): string {
  switch (verdict) {
    case "PASS":
      return "Passed";
    case "WAIVED":
      return "Waived";
    case "FAIL":
      return "Failed";
    case "UNAVAILABLE":
      return "Unavailable";
    case "STALE":
      return "Stale — data moved";
    default:
      return verdict || "Unknown";
  }
}

/** Compact single-line rendering of a check's `detail` blob — values print
 * verbatim (server wording preserved); nested objects stay readable. */
export function checkDetailText(detail: JsonValue): string | null {
  if (detail == null) return null;
  if (typeof detail === "string") return detail || null;
  if (typeof detail === "number" || typeof detail === "boolean")
    return String(detail);
  if (typeof detail === "object") {
    const parts = Object.entries(detail as JsonRecord).map(([key, value]) => {
      const v =
        typeof value === "string" ||
        typeof value === "number" ||
        typeof value === "boolean"
          ? String(value)
          : JSON.stringify(value);
      return `${key.replaceAll("_", " ")}: ${v}`;
    });
    return parts.length ? parts.join(" · ") : null;
  }
  return null;
}
