//! Setting a workspace up from the phone: a bank account, the close checklist,
//! the next fiscal year, reopening a closed period, and tax registrations. The
//! same operations and payloads as the web's `suite/api` and
//! `tax/TaxRegistrations`.

import {
  taxV2Api,
  type ExecutionResult,
  type TaxPack,
  type TaxRegistration,
} from "@finops/api-client";

import { SalesRefused, runSalesCommand } from "./sales";

/** The bank account's own key: its name, as the web makes it. */
const accountKey = (name: string): string =>
  name
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .slice(0, 100) || "account";

/** Only the last digits are sent or kept, never the full number. */
export const openBankAccount = (
  input: {
    display_name: string;
    institution: string;
    currency: string;
    last_digits: string;
    /** Where its payments post: `placeFor`. */
    ledger_account_id: string;
  },
  key: string,
) =>
  runSalesCommand(
    "banking.account.open",
    {
      account_key: accountKey(input.display_name),
      display_name: input.display_name.trim(),
      currency: input.currency,
      external_ref_masked: `****${input.last_digits}`,
      connector: "CSV",
      posting_role: "LEDGER",
      ledger_account_id: input.ledger_account_id,
      ...(input.institution.trim()
        ? { institution: input.institution.trim() }
        : {}),
    },
    key,
    null,
  );

// ---------------------------------------------------------------------------
// close
// ---------------------------------------------------------------------------

/** The web's starter checklist. */
export const STARTER_CHECKS = [
  {
    check_key: "ar-ap-tie-out",
    kind: "AR_AP_CONTROL_TIE_OUT",
    level: "HARD",
    label: "Invoices and bills agree with the ledger",
  },
  {
    check_key: "suspense-review",
    kind: "SUSPENSE_REVIEW",
    level: "HARD",
    label: "Nothing is left in suspense",
  },
  {
    check_key: "scheduled-postings",
    kind: "SCHEDULED_POSTINGS",
    level: "SOFT",
    label: "Scheduled postings are up to date",
  },
  {
    check_key: "open-work",
    kind: "OPEN_WORK_ITEMS",
    level: "SOFT",
    label: "No review items are waiting",
  },
  {
    check_key: "control-findings",
    kind: "CONTROL_FINDINGS",
    level: "SOFT",
    label: "No unresolved control findings",
  },
] as const;

export const createChecklist = (
  bookId: string,
  checkKeys: ReadonlySet<string>,
  key: string,
) =>
  runSalesCommand(
    "close.definition.create",
    {
      code: "month-end",
      name: "Month-end close",
      owner: "Finance",
      required_signoffs: 0,
      exception_policy: { waive_soft: true },
      activate: true,
      checks: STARTER_CHECKS.filter((c) => checkKeys.has(c.check_key)).map(
        (c) => ({
          check_key: c.check_key,
          kind: c.kind,
          level: c.level,
          params: {},
          evidence_required: false,
          waivable: c.level === "SOFT",
        }),
      ),
    },
    key,
    bookId,
  );

/** The day after the last fiscal year: a period's end is the next one's first
 * day. Null when there is no period to go on from. */
export function nextYearStart(
  periods: ReadonlyArray<{ end_date: string }>,
): string | null {
  const ends = periods
    .map((period) => period.end_date.slice(0, 10))
    .filter((end) => /^\d{4}-\d{2}-\d{2}$/.test(end))
    .sort();
  return ends.at(-1) ?? null;
}

export const openFiscalYear = (bookId: string, start: string, key: string) =>
  runSalesCommand(
    "close.fiscal_year.open",
    { expected_start_date: start },
    key,
    bookId,
  );

export interface ReopenOutcome {
  /** `waiting`: a person who may approve it has to, in the Inbox. */
  state: "reopened" | "waiting";
}

const FINISHED = new Set(["REJECTED", "EXPIRED", "REVOKED", "CONSUMED"]);

/** Asks to reopen a closed period, and reopens it when the request already has
 * its approval. Asking again for the same reason finds the same request, so
 * this is also how it is finished once someone has approved it. */
export async function reopenPeriod(
  bookId: string,
  periodId: string,
  reason: string,
  key: string,
): Promise<ReopenOutcome> {
  // A request that was refused or ran out is finished: the next number asks
  // afresh, where the same one would only find the old answer again.
  let request: Record<string, unknown> = {};
  for (let nonce = 1; nonce <= 5; nonce += 1) {
    request = await runSalesCommand(
      "close.period.request_reopen",
      { fiscal_period_id: periodId, reason, request_nonce: nonce },
      `${key}-request-${nonce}`,
      bookId,
    );
    if (!FINISHED.has(String(request["approval_state"]))) break;
  }
  if (request["approval_state"] !== "APPROVED") return { state: "waiting" };
  await runSalesCommand(
    "close.period.reopen",
    {
      fiscal_period_id: periodId,
      reason: String(request["reason"] ?? reason),
      expected_version: Number(request["expected_version"] ?? 0),
      approval_id: String(request["approval_id"] ?? ""),
    },
    key,
    bookId,
  );
  return { state: "reopened" };
}

// ---------------------------------------------------------------------------
// tax registrations
// ---------------------------------------------------------------------------

export interface EnableOption {
  value: string;
  label: string;
  pack: TaxPack;
  jurisdiction: string;
}

/** Jurisdictions of the workspace's country with a pack and no active
 * registration yet. */
export function enableOptions(
  packs: readonly TaxPack[],
  registrations: readonly TaxRegistration[],
  country: string,
): EnableOption[] {
  const taken = new Set(
    registrations
      .filter((r) => r.is_active)
      .map((r) => `${r.pack_id}:${r.jurisdiction}`),
  );
  const prefix = country.toUpperCase();
  return packs.flatMap((pack) =>
    pack.jurisdictions
      .filter((j) => j.id === prefix || j.id.startsWith(`${prefix}-`))
      .filter((j) => !taken.has(`${pack.pack_id}:${j.id}`))
      .map((j) => ({
        value: `${pack.pack_id}:${j.id}`,
        label: `${pack.display_name} · ${j.name}`,
        pack,
        jurisdiction: j.id,
      })),
  );
}

export type TaxChange =
  | { kind: "enable"; option: EnableOption; number: string }
  | { kind: "update" | "disable"; registration: TaxRegistration };

export async function changeRegistration(
  change: TaxChange,
  key: string,
): Promise<void> {
  let answer: ExecutionResult;
  if (change.kind === "enable") {
    const number = change.number.trim();
    answer = await taxV2Api.enableRegistration(
      {
        pack_id: change.option.pack.pack_id,
        jurisdiction: change.option.jurisdiction,
        ...(number ? { registration_number: number } : {}),
      },
      key,
    );
  } else if (change.kind === "update")
    answer = await taxV2Api.upgradeRegistration(change.registration.id, key);
  else answer = await taxV2Api.disableRegistration(change.registration.id, key);
  const receipt = answer.receipt;
  if (receipt?.state !== "SUCCEEDED")
    throw new SalesRefused(
      receipt?.error_reason ?? receipt?.error_code ?? "",
      receipt?.error_code ?? null,
    );
}
