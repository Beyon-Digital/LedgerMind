//! Onboarding a client: the country starter chart, chart import, opening
//! balances, the setup checklist and a firm's templates (spec
//! `suite-payments-onboarding-workbench`, sections 3 to 6 and 11).
//!
//! Two kinds of call live here. The workspace calls are finance commands and
//! reads under `/api/v2/finance`: they act in the open workspace, every
//! command takes an idempotency key and answers with its receipt, and every
//! read is unwrapped from `{ok, data}`. The template calls are under
//! `/api/v2/firm`: like the rest of the firm API they act as the signed-in
//! person, and someone outside the firm gets 404 for everything.
//!
//! Money is exact four-decimal text, never a number. The sums the screens
//! show before posting (`openingTotals`) are worked out on integers.

import { apiFetch, requestJson } from "./http";
import type { CallOptions } from "./http";
import { unwrapV2Read } from "./finance-v2";
import type {
  ExecutionResult,
  MoneyString,
  UuidString,
} from "./finance-v2.generated";
import { scaledMoney } from "./money";

// ---------------------------------------------------------------------------
// The chart planner's rows (starter chart, import, template)
// ---------------------------------------------------------------------------

/** The stored account types. `REVENUE` reads "Income" to a person. */
export type ChartAccountType =
  | "ASSET"
  | "LIABILITY"
  | "EQUITY"
  | "REVENUE"
  | "EXPENSE";

export const CHART_ACCOUNT_TYPES: readonly ChartAccountType[] = [
  "ASSET",
  "LIABILITY",
  "EQUITY",
  "REVENUE",
  "EXPENSE",
];

const TYPE_LABELS: Record<ChartAccountType, string> = {
  ASSET: "Asset",
  LIABILITY: "Liability",
  EQUITY: "Equity",
  REVENUE: "Income",
  EXPENSE: "Expense",
};

/** The type as a person reads it. An unknown type is shown as written. */
export function chartTypeLabel(type: string): string {
  return TYPE_LABELS[type as ChartAccountType] ?? type;
}

/** What a planned row does. `keep` leaves the chart's own account as it is
 * (starter chart and templates only); `invalid` stops an import. */
export type ChartRowAction =
  | "create"
  | "update"
  | "unchanged"
  | "keep"
  | "invalid";

export type ChartRowChange = "name" | "type" | "parent";

/** One row of a chart plan. `messages` says, in words, why a row is invalid
 * or kept. */
export interface ChartPlanRow {
  /** Where the row came from: the spreadsheet row of a CSV (the header is 1),
   * or the position in a starter chart or template. */
  row: number;
  code: string;
  name: string;
  /** The stored type, or what was written when it is not one we know. */
  type: string;
  parent: string | null;
  /** False when the source says nothing about parents, so none changes. */
  parent_given: boolean;
  action: ChartRowAction;
  changes: ChartRowChange[];
  messages: string[];
}

export interface ChartPlanCounts {
  create: number;
  update: number;
  unchanged: number;
  keep: number;
  invalid: number;
}

/** What applying a chart plan wrote. */
export interface ChartApplied {
  /** Codes of the accounts created and updated. */
  created: string[];
  updated: string[];
  unchanged: number;
  kept: number;
  account_ids: UuidString[];
}

// ---------------------------------------------------------------------------
// Starter chart
// ---------------------------------------------------------------------------

export interface StarterChartParams {
  /** Two letters; left out, the workspace's own country. */
  country?: string;
  /** Also bring accounts nothing has used back to the chart's name and type.
   * An account with entries is never changed. */
  replace_unused?: boolean;
}

export interface StarterChartPreview {
  /** `in`, or `generic` for a country without a chart of its own. */
  chart: string;
  country: string;
  replace_unused: boolean;
  rows: ChartPlanRow[];
  counts: ChartPlanCounts;
}

export interface StarterChartApplied extends ChartApplied {
  chart: string;
  country: string;
  kept_rows: ChartPlanRow[];
}

// ---------------------------------------------------------------------------
// Chart import
// ---------------------------------------------------------------------------

/** The most a chart CSV may hold: it travels in a command payload. */
export const CHART_IMPORT_MAX_BYTES = 60_000;
export const CHART_IMPORT_MAX_ROWS = 2_000;

export interface ChartImportPreview {
  /** What is wrong with the file as a whole. When not empty there are no
   * rows and nothing can be imported. */
  file_problems: string[];
  /** Header names the import does not read. */
  ignored_columns: string[];
  rows: ChartPlanRow[];
  counts: ChartPlanCounts;
  /** No row is invalid. */
  can_apply: boolean;
  /** At least one row would be created or updated. */
  has_changes?: boolean;
  /** Send this back with the import; `null` when the file cannot be read. */
  digest: string | null;
}

export interface ChartImportInput {
  csv: string;
  /** `digest` of the preview the person confirmed. The import is refused
   * (`preview_out_of_date`) when the chart has moved since. */
  preview_digest: string;
}

/** Whether a previewed file can be imported now. */
export function canImportChart(preview: ChartImportPreview): boolean {
  return (
    preview.file_problems.length === 0 &&
    preview.can_apply &&
    preview.digest !== null &&
    preview.has_changes !== false
  );
}

// ---------------------------------------------------------------------------
// Opening balances
// ---------------------------------------------------------------------------

/** One line of the trial balance: a debit or a credit, not both. */
export interface OpeningLine {
  account_number: string;
  debit?: MoneyString;
  credit?: MoneyString;
}

/** A customer invoice or supplier bill still open on the opening date. */
export interface OpeningItem {
  party_id: UuidString;
  /** The number it had where it came from. */
  reference: string;
  document_date: string;
  due_date: string;
  amount: MoneyString;
}

/** A whole opening batch: the trial balance as of a date, including the
 * receivables and payables control accounts, and the open items behind
 * those two balances. */
export interface OpeningBatch {
  as_of_date: string;
  lines: OpeningLine[];
  receivables?: OpeningItem[];
  payables?: OpeningItem[];
}

export interface OpeningTotals {
  debit: MoneyString;
  credit: MoneyString;
  /** Debits less credits; zero when the trial balance balances. */
  difference: MoneyString;
  receivables: MoneyString;
  payables: MoneyString;
}

export interface OpeningPreviewTotals extends OpeningTotals {
  /** The control accounts' balances in the trial balance: receivables as a
   * debit balance, payables as a credit balance. */
  receivable_control: MoneyString;
  payable_control: MoneyString;
}

export interface OpeningJournalLine {
  account_number: string;
  debit: MoneyString;
  credit: MoneyString;
}

export interface OpeningPreview {
  as_of_date: string;
  currency: string;
  can_post: boolean;
  /** Every reason the batch cannot be posted yet, in words. */
  problems: string[];
  totals: OpeningPreviewTotals;
  /** The account open items are booked against. */
  opening_balance_account: string;
  receivable_control: string | null;
  payable_control: string | null;
  /** The journal posting would make; empty while there are problems. */
  journal: OpeningJournalLine[];
  /** How many invoices and bills posting would issue. */
  documents: number;
}

export interface OpeningBatchLine {
  account_number: string;
  account_name: string;
  debit: MoneyString;
  credit: MoneyString;
}

export interface OpeningBatchItem {
  item_id: UuidString;
  side: "RECEIVABLE" | "PAYABLE";
  party_id: UuidString;
  party_name: string;
  reference: string;
  document_date: string;
  due_date: string;
  amount: MoneyString;
  /** The invoice or bill this item was issued as. */
  header_id: UuidString;
  document_number: string | null;
  open_item_id: UuidString;
}

export interface OpeningBatchRecord {
  batch_id: UuidString;
  status: "POSTED" | "REVERSED";
  as_of_date: string;
  currency: string;
  journal_id: UuidString | null;
  total_debit: MoneyString;
  total_credit: MoneyString;
  receivables_total: MoneyString;
  payables_total: MoneyString;
  opening_balance_account: string;
  posted_at: string;
  reversed_at: string | null;
  reversal_date: string | null;
  reversal_reason: string | null;
  reversal_journal_id: UuidString | null;
  lines: OpeningBatchLine[];
  items: OpeningBatchItem[];
}

export interface OpeningRead {
  /** The batch in force; `null` when none is posted. */
  posted: OpeningBatchRecord | null;
  /** Every batch of this book, newest first. */
  batches: OpeningBatchRecord[];
}

export interface OpeningReverseInput {
  batch_id: UuidString;
  reason: string;
  /** Left out, the batch's own date, which leaves every balance on every
   * date as it was before the batch. */
  accounting_date?: string | null;
}

/** Scale-4 integer as plain money text, the way the server writes it. */
function plainMoney(total: bigint): MoneyString {
  const negative = total < 0n;
  const abs = negative ? -total : total;
  const fraction = String(abs % 10000n).padStart(4, "0");
  return `${negative ? "-" : ""}${abs / 10000n}.${fraction}`;
}

/** The sums of a batch as it is being entered, exact. A blank or malformed
 * amount counts as zero; the server names it when the batch is previewed. */
export function openingTotals(batch: OpeningBatch): OpeningTotals {
  const sum = (values: Array<string | undefined>): bigint =>
    values.reduce((total, value) => total + scaledMoney(value), 0n);
  const debit = sum(batch.lines.map((line) => line.debit));
  const credit = sum(batch.lines.map((line) => line.credit));
  return {
    debit: plainMoney(debit),
    credit: plainMoney(credit),
    difference: plainMoney(debit - credit),
    receivables: plainMoney(
      sum((batch.receivables ?? []).map((i) => i.amount)),
    ),
    payables: plainMoney(sum((batch.payables ?? []).map((i) => i.amount))),
  };
}

// ---------------------------------------------------------------------------
// Setup checklist
// ---------------------------------------------------------------------------

export type SetupItemKey =
  | "company_details"
  | "chart_of_accounts"
  | "tax_registration"
  | "opening_balances"
  | "bank_account"
  | "first_document";

/** The steps a person, or a firm's template, may mark as not needed. */
export type OptionalSetupStep =
  | "tax_registration"
  | "opening_balances"
  | "bank_account";

export const OPTIONAL_SETUP_STEPS: readonly OptionalSetupStep[] = [
  "tax_registration",
  "opening_balances",
  "bank_account",
];

/** Where a setup item is done, by kind; the client maps it to a screen. */
export type SetupHrefKind =
  | "settings.company"
  | "setup.chart"
  | "settings.tax"
  | "setup.opening"
  | "banking.accounts"
  | "documents.new";

export interface SetupItem {
  key: SetupItemKey;
  title: string;
  state: "done" | "open";
  /** Why a done item is done without its record: opening balances `skipped`
   * because the books already carry entries, or a step `not_needed`. */
  reason: "skipped" | "not_needed" | null;
  /** What the books show for this item, in words. */
  detail: string;
  open: { href_kind: SetupHrefKind; id: string | null };
}

/** An open setup item in the shape of a Needs you row (`needs-you.ts`), so it
 * can be listed beside approvals and work items. */
export interface SetupNeed {
  /** `setup:<item key>`. */
  key: string;
  kind: "setup";
  id: SetupItemKey;
  title: string;
  detail: string;
  who: string;
  created_at: string | null;
  expires_at: null;
  amount: null;
  currency: null;
  readable: null;
  rule: null;
  waiting_reason: { code: "setup"; words: string };
  decide: { kind: "open_record"; href_kind: SetupHrefKind; id: null };
  open: { href_kind: SetupHrefKind; id: null };
  record: null;
}

export interface SetupChecklist {
  /** All six items, in the order a person does them. */
  items: SetupItem[];
  open_count: number;
  complete: boolean;
  needs_you: SetupNeed[];
}

// ---------------------------------------------------------------------------
// Firm templates
// ---------------------------------------------------------------------------

export interface TemplateAccount {
  code: string;
  name: string;
  /** A stored type or an everyday word for one (`Income`, `Assets`). */
  type: string;
  /** The code of the account this one sits under; `null` is the top. */
  parent?: string | null;
}

export interface FirmTemplateInput {
  name: string;
  description?: string;
  accounts: TemplateAccount[];
  not_needed?: OptionalSetupStep[];
}

/** A template in a list: without its chart. */
export interface FirmTemplateSummary {
  id: UuidString;
  name: string;
  description: string;
  status: "ACTIVE" | "ARCHIVED";
  version: number;
  account_count: number;
  not_needed: OptionalSetupStep[];
  created_at: string;
  updated_at: string;
}

export interface FirmTemplate
  extends Omit<FirmTemplateSummary, "account_count"> {
  accounts: TemplateAccount[];
}

/** A workspace's chart and choices in the shape a template is saved in. */
export interface ChartTemplateExport {
  accounts: TemplateAccount[];
  not_needed: OptionalSetupStep[];
}

export interface TemplateApplyInput {
  firm_id: UuidString;
  template_id: UuidString;
}

export interface TemplateApplied extends ChartApplied {
  template: {
    id: UuidString;
    firm_id: UuidString;
    name: string;
    version: number;
  };
  not_needed: OptionalSetupStep[];
  /** Accounts the template would change that have entries or are used for
   * posting, each with the reason it was left alone. */
  kept_rows: ChartPlanRow[];
}

// ---------------------------------------------------------------------------
// Calls
// ---------------------------------------------------------------------------

const READS = "/api/v2/finance/reads";
const COMMANDS = "/api/v2/finance/commands";
const seg = encodeURIComponent;
const templatesPath = (firm: string): string =>
  `/api/v2/firm/firms/${seg(firm)}/templates`;
const templatePath = (firm: string, template: string): string =>
  `${templatesPath(firm)}/${seg(template)}`;

function query(params: Record<string, string | boolean | undefined>): string {
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (value !== undefined) search.set(key, String(value));
  }
  const text = search.toString();
  return text ? `?${text}` : "";
}

async function read<T>(path: string, options: CallOptions): Promise<T> {
  return unwrapV2Read<T>(
    await requestJson<unknown>(`${READS}/${path}`, {}, options),
  );
}

/** A read whose input does not fit a query string: it travels in the body,
 * and the server still writes nothing. */
async function readWithBody<T>(
  path: string,
  body: unknown,
  options: CallOptions,
): Promise<T> {
  return unwrapV2Read<T>(
    await requestJson<unknown>(
      `${READS}/${path}`,
      { method: "POST", body: JSON.stringify(body) },
      options,
    ),
  );
}

function command(
  operation: string,
  payload: unknown,
  idempotencyKey: string,
  options: CallOptions,
): Promise<ExecutionResult> {
  return requestJson<ExecutionResult>(
    `${COMMANDS}/${operation}`,
    {
      method: "POST",
      body: JSON.stringify({ idempotency_key: idempotencyKey, payload }),
    },
    options,
  );
}

/** The typed result of a command that succeeded. */
export function commandResult<T>(execution: ExecutionResult): T {
  return execution.receipt.result as T;
}

export const onboardingApi = {
  /** What applying the country starter chart would do, row by row. */
  starterChart: (
    params: StarterChartParams = {},
    options: CallOptions = {},
  ): Promise<StarterChartPreview> =>
    read(
      `setup/starter_chart${query({
        country: params.country,
        replace_unused: params.replace_unused,
      })}`,
      options,
    ),
  /** `setup.chart.apply_starter`: add the starter accounts that are missing. */
  applyStarterChart: (
    input: StarterChartParams,
    idempotencyKey: string,
    options: CallOptions = {},
  ): Promise<ExecutionResult> =>
    command("setup.chart.apply_starter", input, idempotencyKey, options),

  /** Every row of a chart CSV with what importing it would do. */
  previewChartImport: (
    csv: string,
    options: CallOptions = {},
  ): Promise<ChartImportPreview> =>
    readWithBody("accounts/preview_import", { csv }, options),
  /** `core.accounts.import_csv`: the file exactly as previewed, or nothing. */
  importChart: (
    input: ChartImportInput,
    idempotencyKey: string,
    options: CallOptions = {},
  ): Promise<ExecutionResult> =>
    command("core.accounts.import_csv", input, idempotencyKey, options),

  /** Why a batch cannot be posted yet, its totals and what it would post. */
  previewOpening: (
    batch: OpeningBatch,
    options: CallOptions = {},
  ): Promise<OpeningPreview> =>
    readWithBody("setup/preview_opening", batch, options),
  /** The opening batch in force and the earlier ones. */
  opening: (options: CallOptions = {}): Promise<OpeningRead> =>
    read("setup/opening", options),
  /** `setup.opening.post`: one journal and one document for each open item. */
  postOpening: (
    batch: OpeningBatch,
    idempotencyKey: string,
    options: CallOptions = {},
  ): Promise<ExecutionResult> =>
    command("setup.opening.post", batch, idempotencyKey, options),
  /** `setup.opening.reverse`: refused while any opening item has been paid. */
  reverseOpening: (
    input: OpeningReverseInput,
    idempotencyKey: string,
    options: CallOptions = {},
  ): Promise<ExecutionResult> =>
    command("setup.opening.reverse", input, idempotencyKey, options),

  /** What this workspace still needs, worked out from its books. */
  checklist: (options: CallOptions = {}): Promise<SetupChecklist> =>
    read("setup/checklist", options),
  /** `setup.checklist.choose`: the whole list of optional steps this company
   * does not need; a step left out is needed again. */
  chooseSetupSteps: (
    notNeeded: OptionalSetupStep[],
    idempotencyKey: string,
    options: CallOptions = {},
  ): Promise<ExecutionResult> =>
    command(
      "setup.checklist.choose",
      { not_needed: notNeeded },
      idempotencyKey,
      options,
    ),

  /** This workspace's chart and choices, ready to save as a template. */
  chartTemplate: (options: CallOptions = {}): Promise<ChartTemplateExport> =>
    read("setup/chart_template", options),
  /** `setup.template.apply`: apply a firm's template to this workspace as the
   * signed-in person, who must be in the firm and on this client. */
  applyTemplate: (
    input: TemplateApplyInput,
    idempotencyKey: string,
    options: CallOptions = {},
  ): Promise<ExecutionResult> =>
    command("setup.template.apply", input, idempotencyKey, options),

  /** The firm's templates in use, without their charts. Any member. */
  templates: async (
    firm: string,
    options: CallOptions = {},
  ): Promise<FirmTemplateSummary[]> =>
    (
      await requestJson<{ templates: FirmTemplateSummary[] }>(
        templatesPath(firm),
        {},
        options,
      )
    ).templates,
  /** One template with its chart. Any member. */
  template: (
    firm: string,
    template: string,
    options: CallOptions = {},
  ): Promise<FirmTemplate> =>
    requestJson<FirmTemplate>(templatePath(firm, template), {}, options),
  /** Save a new template. Partners and managers. */
  createTemplate: (
    firm: string,
    input: FirmTemplateInput,
    options: CallOptions = {},
  ): Promise<FirmTemplate> =>
    requestJson<FirmTemplate>(
      templatesPath(firm),
      { method: "POST", body: JSON.stringify(input) },
      options,
    ),
  /** Replace a template. `expectedVersion` is the version that was read; a
   * template someone else changed answers 409. */
  updateTemplate: (
    firm: string,
    template: string,
    expectedVersion: number,
    input: FirmTemplateInput,
    options: CallOptions = {},
  ): Promise<FirmTemplate> =>
    requestJson<FirmTemplate>(
      templatePath(firm, template),
      {
        method: "PUT",
        body: JSON.stringify({ expected_version: expectedVersion, ...input }),
      },
      options,
    ),
  /** Take a template out of use. It is kept and can no longer be applied. */
  archiveTemplate: async (
    firm: string,
    template: string,
    options: CallOptions = {},
  ): Promise<void> => {
    const { release } = await apiFetch(
      templatePath(firm, template),
      { method: "DELETE" },
      options,
    );
    release();
  },
};
