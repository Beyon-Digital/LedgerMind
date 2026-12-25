//! The reads and commands of the standard layout (ADR-0014,
//! `.kiro/specs/standard-layout/design.md`, "API contract" B1 to B6). Money is
//! the server's exact text throughout; nothing here converts it to a number.

import {
  financeV2Api,
  requestJson,
  unwrapV2Read,
  type CallOptions,
  type ExecutionResult,
  type JsonRecord,
  type JsonValue,
  type PaymentSuggestion,
  type SortParams,
} from "@finops/api-client";

import { boughtFields, type Bought } from "./purchase-facts";
import { Refused } from "./attempt-key";

// ---------------------------------------------------------------------------
// Wire rows
// ---------------------------------------------------------------------------

/** B1 `banking/account_summaries`. */
export interface BankAccountSummary {
  bank_account_id: string;
  display_name: string;
  currency: string;
  status: string;
  funding_account_id: string | null;
  /** Null when the books cannot say: another currency, or no ledger account. */
  book_balance: string | null;
  to_review_count: number;
}

export interface MatchSuggestion {
  match_id: string;
  session_id: string;
  label: string;
}

/** An entry already in the books that moves the bank account by the line's
 * amount and that no line explains yet. */
export interface RecordedEntry {
  journal_id: string;
  journal_number: number;
  accounting_date: string;
  label: string;
}

/** B2 `banking/review_queue`; `amount` is positive, `direction` says which way. */
export interface ReviewLine {
  bank_line_id: string;
  bank_account_id: string;
  bank_account_name: string;
  booking_date: string;
  value_date: string | null;
  amount: string;
  direction: "IN" | "OUT";
  currency: string;
  description: string | null;
  reference: string | null;
  payee: string | null;
  row_version: number;
  open_session_id: string | null;
  suggestion: MatchSuggestion | null;
  recorded_entry?: RecordedEntry | null;
  /** The bank rule that wins this line, worked out when the queue is read. */
  rule_suggestion?: RuleSuggestion | null;
  /** Exported payments this line could be, best first. */
  payment_suggestions?: PaymentSuggestion[];
}

export interface RuleSuggestion {
  rule_id: string | null;
  name: string;
  row_version: number;
  account_id: string;
}

/** The exported payment this line most likely is. Categorizing such a line is
 * refused: the payment would be in the books twice. */
export const paymentOf = (line: ReviewLine): PaymentSuggestion | null =>
  line.recorded_entry ? null : (line.payment_suggestions?.[0] ?? null);

/** The rule to go by: only for a line nothing in the books explains. */
export function ruleOf(
  line: ReviewLine,
): (RuleSuggestion & { rule_id: string }) | null {
  const rule =
    line.recorded_entry || line.suggestion || paymentOf(line)
      ? null
      : line.rule_suggestion;
  return rule?.rule_id ? { ...rule, rule_id: rule.rule_id } : null;
}

export type DocumentKind = "INVOICE" | "BILL";

export type DisplayStatus =
  | "DRAFT"
  | "AWAITING_APPROVAL"
  | "AWAITING_PAYMENT"
  | "OVERDUE"
  | "PAID"
  | "VOID"
  | "ISSUED";

/** B5 `commercial/list_with_status`: the header fields a list shows. */
export interface StatusDocument {
  header_id: string;
  party_id: string | null;
  party_name?: string | null;
  document_number: string | null;
  temporary_ref: string | null;
  issue_date: string | null;
  due_date: string | null;
  currency: string;
  gross_total: string;
  /** The header's own status. A draft's header totals are zero, so its amount
   * is its lines' gross. */
  status?: string;
  lines_gross_total?: string | null;
  display_status: DisplayStatus;
  outstanding_amount: string | null;
  bill_id?: string | null;
}

/** B5 `commercial/status_totals`. */
export interface StatusTotal {
  currency: string;
  bucket: DisplayStatus;
  count: number;
  total: string;
}

/** B6 `reporting/cash_flow_monthly`, oldest first. */
export interface CashFlowMonth {
  month: string;
  currency: string;
  cash_in: string;
  cash_out: string;
  net: string;
}

/** B6 `reporting/income_statement_monthly`. */
export interface IncomeMonth {
  month: string;
  currency: string;
  income: string;
  expense: string;
  net_profit: string;
}

export interface Page<T> {
  items: T[];
  next_cursor: string | null;
}

// ---------------------------------------------------------------------------
// Reads
// ---------------------------------------------------------------------------

type Params = Record<string, string | number | null | undefined>;

async function readPage<T>(
  name: string,
  params: Params,
  bookId: string | null,
  options: CallOptions = {},
): Promise<Page<T>> {
  const qs = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (value !== null && value !== undefined && value !== "")
      qs.set(key, String(value));
  }
  const suffix = qs.size ? `?${qs.toString()}` : "";
  const body = unwrapV2Read<{ items?: T[]; next_cursor?: string | null }>(
    await requestJson<JsonValue>(
      `/api/v2/finance/reads/${name}${suffix}`,
      {},
      bookId
        ? { ...options, headers: { "x-book-id": bookId, ...options.headers } }
        : options,
    ),
  );
  // An answer without items is not an empty list: say it could not be read.
  if (!body || !Array.isArray(body.items))
    throw new Error("The server did not send a list.");
  return { items: body.items, next_cursor: body.next_cursor ?? null };
}

const PAGE = 50;

export const bankAccountSummaries = async (
  bookId: string | null,
  options: CallOptions = {},
): Promise<BankAccountSummary[]> =>
  (
    await readPage<BankAccountSummary>(
      "banking/account_summaries",
      {},
      bookId,
      options,
    )
  ).items;

export const reviewQueue = (
  filter: {
    bankAccountId?: string | null;
    cursor?: string | null;
  } & SortParams,
  bookId: string | null,
  options: CallOptions = {},
) =>
  readPage<ReviewLine>(
    "banking/review_queue",
    {
      bank_account_id: filter.bankAccountId,
      sort: filter.sort,
      direction: filter.direction,
      cursor: filter.cursor,
      limit: PAGE,
    },
    bookId,
    options,
  );

export const listWithStatus = (
  filter: {
    kind: DocumentKind;
    bucket?: DisplayStatus | null;
    q?: string;
    cursor?: string | null;
  } & SortParams,
  bookId: string | null,
  options: CallOptions = {},
) =>
  readPage<StatusDocument>(
    "commercial/list_with_status",
    {
      kind: filter.kind,
      bucket: filter.bucket,
      q: filter.q?.trim(),
      sort: filter.sort,
      direction: filter.direction,
      cursor: filter.cursor,
      limit: PAGE,
    },
    bookId,
    options,
  );

export const statusTotals = async (
  kind: DocumentKind,
  bookId: string | null,
  options: CallOptions = {},
): Promise<StatusTotal[]> =>
  (
    await readPage<StatusTotal>(
      "commercial/status_totals",
      { kind },
      bookId,
      options,
    )
  ).items;

export const cashFlowMonthly = async (
  months: number,
  bookId: string | null,
  options: CallOptions = {},
): Promise<CashFlowMonth[]> =>
  (
    await readPage<CashFlowMonth>(
      "reporting/cash_flow_monthly",
      { months },
      bookId,
      options,
    )
  ).items;

export const incomeStatementMonthly = async (
  months: number,
  bookId: string | null,
  options: CallOptions = {},
): Promise<IncomeMonth[]> =>
  (
    await readPage<IncomeMonth>(
      "reporting/income_statement_monthly",
      { months },
      bookId,
      options,
    )
  ).items;

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/** Runs a command and returns its receipt's result. Anything but SUCCEEDED
 * throws with the server's reason, so no screen reports a refusal as done. */
export async function runCommand(
  operation: string,
  payload: JsonRecord,
  key: string,
  bookId: string,
): Promise<JsonRecord> {
  const answer: ExecutionResult = await financeV2Api.commandWithRecovery(
    operation,
    payload,
    key,
    { headers: { "x-book-id": bookId } },
  );
  const receipt = answer.receipt;
  if (receipt?.state !== "SUCCEEDED") {
    throw new CommandRefused(
      receipt?.error_reason ??
        receipt?.error_code ??
        "It did not go through. Nothing was recorded.",
    );
  }
  return (receipt.result ?? {}) as JsonRecord;
}

/** A recorded refusal: the next try is a new attempt with a new key. */
export class CommandRefused extends Refused {}

/** The longest memo either one-step entry takes. */
export const MEMO_MAX = 255;

/** B3 `banking.line.categorize`. */
export interface CategorizeInput {
  bank_line_id: string;
  book_id: string;
  account_id: string;
  party_id?: string | null;
  memo: string;
  /** Only when the person says it is a separate payment from the entry already
   * in the books: a second entry is posted. */
  confirm_separate_entry?: boolean;
  bought?: Bought;
}

export const categorizeLine = (input: CategorizeInput, key: string) =>
  runCommand(
    "banking.line.categorize",
    {
      bank_line_id: input.bank_line_id,
      book_id: input.book_id,
      account_id: input.account_id,
      ...(input.party_id ? { party_id: input.party_id } : {}),
      memo: input.memo,
      ...(input.confirm_separate_entry ? { confirm_separate_entry: true } : {}),
      ...(input.bought ? boughtFields(input.bought) : {}),
    },
    key,
    input.book_id,
  );

/** B3 with `match_journal_id`: the line is matched to the entry already in the
 * books and nothing new is posted. */
export const matchRecordedEntry = (
  input: { bank_line_id: string; book_id: string; match_journal_id: string },
  key: string,
) => runCommand("banking.line.categorize", { ...input }, key, input.book_id);

/** Where a rule sends a line, and what it says was bought. */
export interface RuleOutcome {
  rule_id: string;
  account_name: string | null;
  party_id?: string | null;
  tax_code?: string | null;
  catalog_item_id?: string | null;
  hsn_sac?: string | null;
}

/** The rules in use, by rule. */
export async function ruleOutcomes(
  options: CallOptions = {},
): Promise<Record<string, RuleOutcome>> {
  const page = await readPage<RuleOutcome>(
    "banking/list_rules",
    { status: "ACTIVE" },
    null,
    options,
  );
  return Object.fromEntries(page.items.map((rule) => [rule.rule_id, rule]));
}

const RULE_REFUSALS: ReadonlyArray<readonly [RegExp, string]> = [
  [/no_rule_matches/, "No rule matches this line any more."],
  [/rule_no_longer_wins/, "Another rule comes first for this line now."],
  [/rule_changed/, "The rule changed since this list was loaded."],
  [/line_not_found/, "This line is no longer here."],
  [/line_not_awaiting_review/, "This line has already been dealt with."],
  [
    /foreign_currency_not_supported|RATE_REQUIRED/,
    "A rule cannot post in another currency yet. Categorize it instead.",
  ],
  [/capability:/, "You do not have permission to do this."],
];

/** Sends a line where its rule says, at the version the person saw. The command
 * succeeds even when it refuses the line, so the line's own answer is read. */
export async function acceptRule(
  line: ReviewLine,
  bookId: string,
  key: string,
): Promise<void> {
  const rule = ruleOf(line);
  if (!rule) throw new Error("No rule matches this line.");
  const out = await runCommand(
    "banking.rule.apply",
    {
      book_id: bookId,
      lines: [
        {
          bank_line_id: line.bank_line_id,
          rule_id: rule.rule_id,
          expected_rule_version: rule.row_version,
        },
      ],
    },
    key,
    bookId,
  );
  const answer = (
    out.lines as { outcome?: string; reason?: string | null }[] | undefined
  )?.[0];
  if (!answer) throw new Error("The server did not answer for this line.");
  if (answer.outcome !== "REFUSED") return;
  const reason = answer.reason ?? "";
  throw new CommandRefused(
    oneStepRefusal(new Error(reason))
      ? reason
      : (RULE_REFUSALS.find(([pattern]) => pattern.test(reason))?.[1] ??
        "The rule could not post this line. Categorize it instead."),
  );
}

/** The refusals of the one-step entries that need saying in plain words. The
 * reason arrives in the message, from a receipt or from an HTTP refusal. */
export type OneStepRefusal = "recorded" | "second_person" | "unmatchable";

export function oneStepRefusal(error: unknown): OneStepRefusal | null {
  const text = error instanceof Error ? error.message : "";
  if (text.includes("already_recorded:")) return "recorded";
  if (text.includes("bill_needs_second_person")) return "second_person";
  if (text.includes("entry_cannot_be_matched")) return "unmatchable";
  return null;
}

export const REFUSAL_WORDS: Record<OneStepRefusal, string> = {
  recorded: "This payment is already in the books.",
  second_person:
    "Someone else has to approve this bill. Enter it as a bill instead.",
  unmatchable: "That entry can no longer be matched.",
};

/** B4 `purchases.expense.record`. */
export interface ExpenseInput {
  book_id: string;
  bank_account_id: string;
  expense_date: string;
  currency: string;
  amount: string;
  account_id: string;
  vendor_party_id?: string | null;
  memo: string;
  evidence_id?: string | null;
  bought?: Bought;
}

export const recordExpense = (input: ExpenseInput, key: string) =>
  runCommand(
    "purchases.expense.record",
    {
      book_id: input.book_id,
      bank_account_id: input.bank_account_id,
      expense_date: input.expense_date,
      currency: input.currency,
      amount: input.amount,
      account_id: input.account_id,
      ...(input.vendor_party_id
        ? { vendor_party_id: input.vendor_party_id }
        : {}),
      memo: input.memo,
      ...(input.evidence_id ? { evidence_id: input.evidence_id } : {}),
      ...(input.bought ? boughtFields(input.bought) : {}),
    },
    key,
    input.book_id,
  );

/** Confirm a suggested match with the reconciliation commands the match screen
 * uses: read it, confirm it if it is still proposed, then commit it. */
export async function confirmSuggestedMatch(
  match: { match_id: string; state: string; row_version: number },
  bookId: string,
  key: string,
): Promise<void> {
  let version: number | null = match.row_version;
  if (match.state !== "CONFIRMED") {
    const confirmed = await runCommand(
      "recon.match.confirm",
      { match_id: match.match_id, expected_version: match.row_version },
      `${key}-confirm`,
      bookId,
    );
    version =
      typeof confirmed.row_version === "number" ? confirmed.row_version : null;
  }
  await runCommand(
    "recon.match.commit",
    {
      match_id: match.match_id,
      expected_version: version,
      accounting_date: null,
    },
    `${key}-commit`,
    bookId,
  );
}
