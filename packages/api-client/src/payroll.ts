//! Payroll (spec `.kiro/specs/payroll-india/`): the month's register, prepared
//! in another program, becomes a run that somebody else approves and posts as
//! one journal; salaries are then paid through payment runs.
//!
//! Money is a decimal string with four digits, never a number. Everything here
//! needs `payroll:read` or more: keep it out of logs, error reports and any
//! store that outlives the screen, and never put it in a message to Copilot.
//! A command answers with ids and states only; read the record again after it.

import { ApiError } from "./errors";
import { financeV2Api, unwrapV2Read } from "./finance-v2";
import type {
  JsonValue,
  MoneyString,
  UuidString,
} from "./finance-v2.generated";
import { requestJson } from "./http";
import type { CallOptions } from "./http";
import type { PaymentRunFormat, PaymentRunStatus } from "./payment-runs";
import { recordedResult } from "./receipt";

export const PAYROLL_ROLES = [
  "SALARY_EXPENSE",
  "EMPLOYER_PF_EXPENSE",
  "EMPLOYER_ESI_EXPENSE",
  "SALARY_PAYABLE",
  "PF_PAYABLE",
  "ESI_PAYABLE",
  "PT_PAYABLE",
  "TDS_SALARY_PAYABLE",
  "OTHER_DEDUCTIONS_PAYABLE",
] as const;
export type PayrollRole = (typeof PAYROLL_ROLES)[number];

/** What each account is for, as a person would say it. */
export const PAYROLL_ROLE_LABELS: Readonly<Record<PayrollRole, string>> = {
  SALARY_EXPENSE: "Salaries",
  EMPLOYER_PF_EXPENSE: "Employer PF",
  EMPLOYER_ESI_EXPENSE: "Employer ESI",
  SALARY_PAYABLE: "Salaries to pay",
  PF_PAYABLE: "PF to pay",
  ESI_PAYABLE: "ESI to pay",
  PT_PAYABLE: "Professional tax to pay",
  TDS_SALARY_PAYABLE: "Income tax on salaries to pay",
  OTHER_DEDUCTIONS_PAYABLE: "Other deductions to pay",
};

export interface PayrollAccount {
  role: PayrollRole;
  account_type: "EXPENSE" | "LIABILITY";
  account_id: UuidString | null;
  account_number: string | null;
  account_name: string | null;
}

export interface PayrollSettings {
  /** 0 before the first save. */
  revision: number;
  accounts: PayrollAccount[];
  pay_day?: number | null;
  pf_establishment_code?: string | null;
  esi_employer_code?: string | null;
  /** State code to registration number. */
  pt_registrations: Record<string, string>;
  bank_account_id?: UuidString | null;
}

/** An account a person has, or a new one to make (that needs `entity:manage`). */
export type PayrollAccountChoice =
  | { role: PayrollRole; account_id: UuidString }
  | { role: PayrollRole; account_number: string; account_name: string };

/** Everything as it should be from now on: what is left out is emptied. */
export interface SavePayrollSettingsInput {
  expected_revision: number;
  accounts: PayrollAccountChoice[];
  pay_day?: number;
  pf_establishment_code?: string;
  esi_employer_code?: string;
  pt_registrations?: Record<string, string>;
  bank_account_id?: UuidString;
}

/** Why a payment run cannot pay somebody. */
export type SalaryBankProblem =
  | "no_bank_details"
  | "payee_retired"
  | "payee_details_not_in_vault";

export interface EmployeeProfile {
  joined_on?: string | null;
  exit_on?: string | null;
  /** Two letters, for professional tax. */
  work_state?: string | null;
  pt_category?: string | null;
  pf_member?: boolean;
  uan?: string | null;
  pf_on_actual?: boolean;
  esi_number?: string | null;
  /** Which of the contact's bank details salaries go to. */
  beneficiary_id?: UuidString | null;
}

export interface Employee extends Required<EmployeeProfile> {
  employee_id: UuidString;
  employee_code: string;
  employee_name: string;
  party_id: UuidString;
  revision: number;
  effective_from: string;
  /** Masked. */
  bank_account: string | null;
  bank_problem: SalaryBankProblem | null;
}

/** Somebody new: a contact we have (`party_id`), or a name to make one for. */
export type NewEmployee = EmployeeProfile & { code: string } & (
    | { name: string }
    | { party_id: UuidString }
  );

export const REGISTER_FIELDS = [
  "employee_code",
  "employee_name",
  "gross",
  "pf_employee",
  "esi_employee",
  "professional_tax",
  "income_tax",
  "other_deductions",
  "total_deductions",
  "net",
  "pf_employer",
  "esi_employer",
] as const;
export type RegisterField = (typeof REGISTER_FIELDS)[number];

export const REGISTER_FIELD_LABELS: Readonly<Record<RegisterField, string>> = {
  employee_code: "Employee code",
  employee_name: "Employee name",
  gross: "Total earnings",
  pf_employee: "Employee PF",
  esi_employee: "Employee ESI",
  professional_tax: "Professional tax",
  income_tax: "Income tax (TDS)",
  other_deductions: "Other deductions",
  total_deductions: "Total deductions",
  net: "Net pay",
  pf_employer: "Employer PF",
  esi_employer: "Employer ESI",
};

/** A register cannot be read without these. */
export const REQUIRED_REGISTER_FIELDS: readonly RegisterField[] = [
  "employee_code",
  "gross",
  "net",
];

/** The columns of the file, counted from 0, each field is read from. An amount
 * may be the sum of several. */
export type RegisterColumns = Partial<Record<RegisterField, number[]>>;

export interface Pay {
  gross: MoneyString;
  pf_employee: MoneyString;
  esi_employee: MoneyString;
  professional_tax: MoneyString;
  income_tax: MoneyString;
  other_deductions: MoneyString;
  net: MoneyString;
  pf_employer: MoneyString;
  esi_employer: MoneyString;
}

export interface RegisterCheck {
  code: string;
  /** The register cannot be accepted with it. */
  stops: boolean;
  /** A sentence to show as it is. */
  message: string;
  /** Rows as a spreadsheet numbers them. */
  rows: number[];
}

export interface RegisterRow {
  row: number;
  employee_code: string;
  name_in_file: string;
  /** `null` when the code is nobody's yet. */
  employee_id: UuidString | null;
  employee_name: string | null;
  pay: Pay;
}

export type RegisterState = "READ" | "MAPPED" | "ACCEPTED" | "DISCARDED";

export interface RegisterSummary {
  register_id: UuidString;
  /** The first of the month. */
  period_month: string;
  file_name: string;
  state: RegisterState;
  run_id: UuidString | null;
  created_at: string;
  row_version: number;
}

export interface PayrollRegister extends RegisterSummary {
  month_words: string;
  /** What to confirm the columns against; `null` once discarded. */
  file: {
    heading_row: number;
    row_count: number;
    headings: string[] | null;
    sample: string[][];
    suggested: RegisterColumns;
  } | null;
  /** The columns a person confirmed. */
  columns: RegisterColumns | null;
  /** These are `null` until then. */
  rows: RegisterRow[] | null;
  totals: Pay | null;
  checks: RegisterCheck[] | null;
  can_accept: boolean;
}

export type PayrollRunState =
  | "DRAFT"
  | "SUBMITTED"
  | "APPROVED"
  | "POSTED"
  | "REVERSED"
  | "DISCARDED";

export interface PayrollRunSummary {
  run_id: UuidString;
  period_month: string;
  kind: "REGULAR" | "ADJUSTMENT";
  source: "REGISTER" | "COMPUTED";
  state: PayrollRunState;
  currency: string;
  approval_id: UuidString | null;
  journal_id: UuidString | null;
  reversal_journal_id: UuidString | null;
  created_by_id: UuidString;
  created_at: string;
  row_version: number;
  employee_count: number;
  gross: MoneyString;
  deductions: MoneyString;
  employer_cost: MoneyString;
  net: MoneyString;
}

export interface PayrollRunLine extends Pay {
  employee_id: UuidString;
  employee_code: string;
  employee_name: string;
}

export interface PayrollJournalLine {
  role: PayrollRole;
  /** `null` when no account is chosen for it: posting would be refused. */
  account_number: string | null;
  debit: MoneyString;
  credit: MoneyString;
}

export interface PayrollRunEvent {
  seq: number;
  kind: string;
  note: string | null;
  actor_id: UuidString;
  created_at: string;
}

export interface PayrollRun extends PayrollRunSummary {
  totals: Pay;
  lines: PayrollRunLine[];
  /** The journal posting makes, by account; no line is about one person. */
  journal: PayrollJournalLine[];
  events: PayrollRunEvent[];
}

export interface SalaryOwed {
  employee_id: UuidString;
  employee_code: string;
  employee_name: string;
  party_id: UuidString;
  /** Below zero: an amount to recover. */
  outstanding: MoneyString;
  /** Of it, what is in a payment run that is not finished. */
  in_payment_run: MoneyString;
  bank_account: string | null;
  bank_problem: SalaryBankProblem | null;
}

export interface SalariesOwed {
  items: SalaryOwed[];
  total: MoneyString;
  in_payment_runs: MoneyString;
}

export interface SalaryRunSummary {
  run_id: UuidString;
  status: PaymentRunStatus;
  format: PaymentRunFormat;
  pay_date: string;
  currency: string;
  line_count: number;
  control_total: MoneyString;
  bank_account_id: UuidString;
  bank_account_name: string;
  bank_details_stored: boolean;
  file_name: string | null;
  file_sha256: string | null;
  created_at: string;
  exported_at: string | null;
  ended_at: string | null;
  row_version: number;
}

export interface SalaryRunLine {
  line_id: UuidString;
  employee_id: UuidString;
  employee_code: string;
  employee_name: string;
  /** Masked. */
  bank_account: string | null;
  amount: MoneyString;
  method: "NEFT" | "RTGS" | "TRANSFER";
  payment_reference: string;
  state: "INCLUDED" | "REMOVED" | "CANCELLED" | "IN_FILE" | "PAID" | "RETURNED";
  return_reason: string | null;
  salary_payment_id: UuidString | null;
}

export interface SalaryRun extends SalaryRunSummary {
  lines: SalaryRunLine[];
}

export interface SalaryPayment {
  payment_id: UuidString;
  paid_on: string;
  bank_account_id: UuidString;
  bank_account_name: string;
  reference: string;
  total: MoneyString;
  payment_run_id: UuidString | null;
  created_at: string;
  reversed_on: string | null;
  reversal_reason: string | null;
  lines: {
    employee_id: UuidString;
    employee_code: string;
    employee_name: string;
    amount: MoneyString;
    journal_id: UuidString;
  }[];
}

export interface RegisterStep {
  register_id: UuidString;
  state: RegisterState;
  row_version: number;
  run_id?: UuidString | null;
}

export interface PayrollRunStep {
  run_id: UuidString;
  state: PayrollRunState;
  row_version: number;
}

export interface SalaryRunStep {
  run_id: UuidString;
  status: PaymentRunStatus;
  row_version: number;
  /** Somebody who is owed was left out for want of bank details. */
  left_out?: boolean;
}

export interface RunAtVersion {
  run_id: UuidString;
  expected_version: number;
}

export interface RegisterAtVersion {
  register_id: UuidString;
  expected_version: number;
}

/** What the bank paid: everything still in an exported salary run, or by hand
 * (`lines` left out pays all that is owed). */
export type RecordSalariesInput = {
  paid_on: string;
  reference?: string;
  /** One journal per person, for a bank that shows each payment by itself. Their
   * amounts then show in the ledger. */
  separately?: boolean;
} & (
  | { payment_run_id: UuidString }
  | {
      bank_account_id: UuidString;
      /** At most 100. */
      lines?: { employee_id: UuidString; amount: MoneyString }[];
    }
);

/** The largest register the server takes, in bytes. */
export const MAX_REGISTER_BYTES = 1_500_000;

async function read<T>(
  name: string,
  params: Record<string, string>,
  options: CallOptions,
): Promise<T> {
  const query = new URLSearchParams(params).toString();
  return unwrapV2Read<T>(
    await requestJson<JsonValue>(
      `/api/v2/finance/reads/payroll/${name}${query ? `?${query}` : ""}`,
      {},
      options,
    ),
  );
}

const list = async <T>(name: string, options: CallOptions): Promise<T[]> =>
  (await read<{ items: T[] }>(name, {}, options)).items;

/** A lost answer is retried with the SAME key, so nothing happens twice. */
async function run<T>(
  operation: string,
  payload: object,
  key: string,
  options: CallOptions,
): Promise<T> {
  return recordedResult<T>(
    await financeV2Api.commandWithRecovery(
      operation,
      payload as Record<string, JsonValue>,
      key,
      options,
    ),
  );
}

export const payroll = {
  settings: (options: CallOptions = {}): Promise<PayrollSettings> =>
    read("settings", {}, options),

  saveSettings: (
    input: SavePayrollSettingsInput,
    key: string,
    options: CallOptions = {},
  ): Promise<{ revision: number }> =>
    run("payroll.settings.save", input, key, options),

  employees: (options: CallOptions = {}): Promise<Employee[]> =>
    list("employees", options),

  /** 1 to 100 at a time, all or none. */
  enroll: (
    employees: NewEmployee[],
    key: string,
    options: CallOptions = {},
  ): Promise<{ added: true }> =>
    run("payroll.employee.enroll", { employees }, key, options),

  /** The whole profile as it is from `effective_from`. */
  reviseEmployee: (
    input: EmployeeProfile & {
      employee_id: UuidString;
      expected_revision: number;
      effective_from: string;
    },
    key: string,
    options: CallOptions = {},
  ): Promise<{ revision: number }> =>
    run("payroll.employee.revise", input, key, options),

  registers: (options: CallOptions = {}): Promise<RegisterSummary[]> =>
    list("registers", options),

  register: (
    registerId: UuidString,
    options: CallOptions = {},
  ): Promise<PayrollRegister> =>
    read("register", { register_id: registerId }, options),

  /** Bring in a CSV or tab-separated file for a month (`YYYY-MM`). Send its
   * text here, never through the document upload, which other people can see. */
  readRegister: (
    input: { month: string; file_name: string; content: string },
    key: string,
    options: CallOptions = {},
  ): Promise<RegisterStep> => run("payroll.register.read", input, key, options),

  /** A person says which column is which; `heading_row` counts from 1. */
  mapRegister: (
    input: RegisterAtVersion & {
      heading_row: number;
      columns: RegisterColumns;
    },
    key: string,
    options: CallOptions = {},
  ): Promise<RegisterStep> => run("payroll.register.map", input, key, options),

  /** Erase what the file said. */
  discardRegister: (
    input: RegisterAtVersion,
    key: string,
    options: CallOptions = {},
  ): Promise<RegisterStep> =>
    run("payroll.register.discard", input, key, options),

  /** The rows become the month's run, in draft. */
  acceptRegister: (
    input: RegisterAtVersion,
    key: string,
    options: CallOptions = {},
  ): Promise<RegisterStep> =>
    run("payroll.register.accept", input, key, options),

  runs: (options: CallOptions = {}): Promise<PayrollRunSummary[]> =>
    list("runs", options),

  run: (runId: UuidString, options: CallOptions = {}): Promise<PayrollRun> =>
    read("run", { run_id: runId }, options),

  submit: (
    input: RunAtVersion,
    key: string,
    options: CallOptions = {},
  ): Promise<PayrollRunStep> => run("payroll.run.submit", input, key, options),

  withdraw: (
    input: RunAtVersion,
    key: string,
    options: CallOptions = {},
  ): Promise<PayrollRunStep> =>
    run("payroll.run.withdraw", input, key, options),

  /** Approve, or send back with a note. Whoever asked cannot decide, unless
   * nobody else could. */
  decide: (
    input: RunAtVersion & { approve: boolean; note?: string },
    key: string,
    options: CallOptions = {},
  ): Promise<PayrollRunStep> => run("payroll.run.decide", input, key, options),

  post: (
    input: RunAtVersion,
    key: string,
    options: CallOptions = {},
  ): Promise<PayrollRunStep> => run("payroll.run.post", input, key, options),

  /** The exact opposite of the month's journal. Refused `salary_already_paid`
   * while anybody has been paid from it. */
  reverse: (
    input: RunAtVersion & { reason: string; accounting_date?: string },
    key: string,
    options: CallOptions = {},
  ): Promise<PayrollRunStep> => run("payroll.run.reverse", input, key, options),

  discard: (
    input: RunAtVersion,
    key: string,
    options: CallOptions = {},
  ): Promise<PayrollRunStep> => run("payroll.run.discard", input, key, options),

  outstanding: (options: CallOptions = {}): Promise<SalariesOwed> =>
    read("outstanding", {}, options),

  salaryRuns: (options: CallOptions = {}): Promise<SalaryRunSummary[]> =>
    list("pay_runs", options),

  salaryRun: (
    runId: UuidString,
    options: CallOptions = {},
  ): Promise<SalaryRun> => read("pay_run", { run_id: runId }, options),

  /** A draft payment run of what is owed; without `employee_ids`, to everybody
   * who can be paid. Take a line out, cancel, export, download and mark a
   * payment returned with `paymentRuns`: for a salary run those answer with a
   * [`SalaryRunStep`], so read the run again here. Exporting releases the money. */
  createSalaryRun: (
    input: {
      bank_account_id: UuidString;
      pay_date: string;
      format: PaymentRunFormat;
      /** 1 to 100. */
      employee_ids?: UuidString[];
    },
    key: string,
    options: CallOptions = {},
  ): Promise<SalaryRunStep> =>
    run("payroll.pay_run.create", input, key, options),

  salaryPayments: (options: CallOptions = {}): Promise<SalaryPayment[]> =>
    list("salary_payments", options),

  recordPaid: (
    input: RecordSalariesInput,
    key: string,
    options: CallOptions = {},
  ): Promise<{ payment_id: UuidString }> =>
    run("payroll.salary.record_payment", input, key, options),

  reversePayment: (
    input: { payment_id: UuidString; reversed_on: string; reason: string },
    key: string,
    options: CallOptions = {},
  ): Promise<{ payment_id: UuidString; reversed: true }> =>
    run("payroll.salary.reverse_payment", input, key, options),
};

/** The columns to show a person first: what the server suggested, or what they
 * confirmed before. */
export function columnsToConfirm(register: PayrollRegister): RegisterColumns {
  return register.columns ?? register.file?.suggested ?? {};
}

/** Why these columns cannot be confirmed yet, in words; empty when they can. */
export function columnProblems(columns: RegisterColumns): string[] {
  const problems = REQUIRED_REGISTER_FIELDS.filter(
    (field) => !columns[field]?.length,
  ).map((field) => `Choose the column for ${lower(field)}.`);
  const users = new Map<number, RegisterField[]>();
  for (const field of REGISTER_FIELDS)
    for (const column of columns[field] ?? [])
      users.set(column, [...(users.get(column) ?? []), field]);
  for (const fields of users.values())
    if (fields.length > 1)
      problems.push(
        `One column is used for both ${fields.map(lower).join(" and ")}.`,
      );
  return problems;
}

function lower(field: RegisterField): string {
  const label = REGISTER_FIELD_LABELS[field];
  return label.charAt(0).toLowerCase() + label.slice(1);
}

const REASONS: Readonly<Record<string, string>> = {
  register_has_problems: "Some rows do not add up. Fix them, then try again.",
  month_already_has_a_run: "This month already has a payroll run.",
  run_has_problems: "Some employees still have problems to fix.",
  payroll_accounts_missing: "Choose payroll's accounts in its settings first.",
  salary_already_paid:
    "Salaries of this month have been paid. Reverse those payments first.",
  self_approval: "Somebody else has to approve this.",
  amount_exceeds_outstanding: "That is more than the employee is owed.",
  nobody_to_pay: "Nobody can be paid now.",
  pay_date_passed: "Choose today or a later date.",
  salary_payable_shared: "Salaries to pay needs an account of its own.",
  account_number_taken: "That account number is in use. Choose another.",
  file_too_large: "The file is too large. Save the register alone as CSV.",
};

/** What a refused payroll command says to a person; `null` when the server's
 * own words are the better ones. */
export function payrollRefusal(error: unknown): string | null {
  if (!(error instanceof ApiError)) return null;
  const found = Object.keys(REASONS).find((reason) =>
    new RegExp(`(^|[^a-z_])${reason}([^a-z_]|$)`).test(error.message),
  );
  return found ? (REASONS[found] ?? null) : null;
}
