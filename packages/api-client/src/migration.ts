//! Client migration: bringing a client's books in from Tally, Zoho Books or
//! QuickBooks (`/api/v2/finance/imports`), and the words its screens share.
//!
//! Upload each export as a document first (`rawUpload`), then add it here by id.
//! The server reads files, posts and undoes in the background: read the import
//! again while {@link importBusy} says so.

import { unwrapV2Read } from "./finance-v2";
import type { MoneyString } from "./finance-v2";
import { requestJson } from "./http";
import type { CallOptions } from "./http";

const ROOT = "/api/v2/finance/imports";

export type ImportSource = "tally" | "zoho" | "quickbooks" | "other";

export const IMPORT_SOURCE_LABELS: Readonly<Record<ImportSource, string>> = {
  tally: "Tally",
  zoho: "Zoho Books",
  quickbooks: "QuickBooks",
  other: "Another product",
};

/** What a file holds. `masters` is Tally's XML with everything in it. */
export type ImportFileRole =
  | "masters"
  | "accounts"
  | "trial_balance"
  | "customers"
  | "vendors"
  | "open_invoices"
  | "open_bills";

export const IMPORT_ROLE_LABELS: Readonly<Record<ImportFileRole, string>> = {
  masters: "Tally masters",
  accounts: "Accounts",
  trial_balance: "Trial balance",
  customers: "Customers",
  vendors: "Suppliers",
  open_invoices: "Unpaid invoices",
  open_bills: "Unpaid bills",
};

export type ImportField =
  | "number"
  | "name"
  | "type"
  | "debit"
  | "credit"
  | "balance"
  | "party"
  | "reference"
  | "date"
  | "due_date"
  | "amount"
  | "currency"
  | "email"
  | "phone"
  | "gstin"
  | "tax_number"
  | "street"
  | "city"
  | "region"
  | "postal_code"
  | "country"
  | "notes";

export const IMPORT_FIELD_LABELS: Readonly<Record<ImportField, string>> = {
  number: "Account number",
  name: "Name",
  type: "Type",
  debit: "Debit",
  credit: "Credit",
  balance: "Balance",
  party: "Customer or supplier",
  reference: "Number",
  date: "Date",
  due_date: "Due date",
  amount: "Amount still open",
  currency: "Currency",
  email: "Email",
  phone: "Phone",
  gstin: "GSTIN",
  tax_number: "Tax number",
  street: "Street",
  city: "City",
  region: "State",
  postal_code: "Postal code",
  country: "Country",
  notes: "Notes",
};

/** Column positions, from 0. */
export type ImportColumns = Partial<Record<ImportField, number>>;

export interface ImportFileSettings {
  columns?: ImportColumns;
  /** Which is written first in this file's dates. */
  date_order?: "day" | "month" | null;
  /** Tally: whether an amount below zero is a debit. It is, when left out. */
  negative_is_debit?: boolean | null;
}

/** What was found in a table, for a person to check against its first rows. */
export interface ImportFileLayout {
  /** As a spreadsheet numbers it; 0 when no heading row was found. */
  heading_row?: number;
  headings?: string[];
  sample?: string[][];
  suggested?: ImportColumns;
  date_order?: "day" | "month" | null;
}

export interface ImportFile {
  id: string;
  name: string;
  role: ImportFileRole;
  state: "waiting" | "read" | "failed";
  /** A file counts only once a person has confirmed how it was read. */
  confirmed: boolean;
  rows: number;
  fields: ImportField[];
  layout: ImportFileLayout;
  settings: ImportFileSettings;
  /** Rows that could not be used, in words. */
  problems: string[];
  /** Rows passed over on purpose, in words. */
  skipped: string[];
}

export type ImportState =
  | "open"
  | "posting"
  | "posted"
  | "reversing"
  | "reversed"
  | "discarded";

export const IMPORT_STATE_LABELS: Readonly<Record<ImportState, string>> = {
  open: "Being prepared",
  posting: "Posting",
  posted: "Posted",
  reversing: "Undoing",
  reversed: "Undone",
  discarded: "Discarded",
};

interface ImportHead {
  id: string;
  source: ImportSource;
  /** `YYYY-MM-DD`: the books are taken over at the end of this day. */
  as_of_date: string;
  state: ImportState;
  /** Why the last posting or undoing did not happen, in words. */
  problem: string | null;
  /** The opening-balance batch it was posted as. */
  batch_id: string | null;
  created_at: string;
  updated_at: string;
}

/** An import in the list; `files` is how many it has. */
export type ImportSummary = ImportHead & { files: number };
export type ClientImport = ImportHead & { files: ImportFile[] };

/** Whether the server is still working on it. */
export const importBusy = (item: {
  state: ImportState;
  files?: number | Pick<ImportFile, "state">[];
}): boolean =>
  item.state === "posting" ||
  item.state === "reversing" ||
  (Array.isArray(item.files) &&
    item.files.some((file) => file.state === "waiting"));

/** Whether its files and choices can be changed. */
export const importEditable = (item: { state: ImportState }): boolean =>
  item.state === "open" || item.state === "reversed";

/** The settings that confirm a file as it was suggested or already set. */
export function confirmedSettings(file: ImportFile): ImportFileSettings {
  const chosen = file.settings.columns ?? {};
  return {
    ...file.settings,
    columns: Object.keys(chosen).length
      ? chosen
      : (file.layout.suggested ?? {}),
    date_order: file.settings.date_order ?? file.layout.date_order ?? null,
  };
}

export interface ImportTotals {
  debit: MoneyString;
  credit: MoneyString;
  difference: MoneyString;
  receivables: MoneyString;
  payables: MoneyString;
  receivable_control: MoneyString;
  payable_control: MoneyString;
}

export interface ImportReview {
  can_post: boolean;
  /** What {@link migrationApi.post} approves. */
  digest: string;
  /** At most 200, in words; `problem_count` is how many there are. */
  problems: string[];
  problem_count: number;
  notes: string[];
  totals: ImportTotals;
  accounts: { all: number; new: number };
  contacts: { all: number; new: number };
  open_invoices: number;
  open_bills: number;
  /** Contacts in credit, moved to an advance account. At most 200. */
  advances: {
    side: "receivable" | "payable";
    contact: string;
    reference: string;
    amount: MoneyString;
    account_number: string;
  }[];
  advance_count: number;
}

export interface ReviewedAccount {
  key: string;
  source_number: string | null;
  source_name: string;
  source_type: string;
  /** A debit above zero. */
  balance: MoneyString;
  /** `null` while a person has to choose. */
  account_number: string | null;
  account_name: string;
  new: boolean;
  chosen: boolean;
}

export interface ReviewedContact {
  key: string;
  name: string;
  customer: boolean;
  vendor: boolean;
  party_id: string | null;
  new: boolean;
  chosen: boolean;
  notes: string | null;
}

export interface ReviewedItem {
  side: "receivable" | "payable";
  contact: string | null;
  reference: string;
  date: string;
  due_date: string;
  amount: MoneyString;
}

interface ReviewLists {
  accounts: ReviewedAccount;
  contacts: ReviewedContact;
  invoices: ReviewedItem;
  bills: ReviewedItem;
}

export type AccountChoice =
  | { action: "use"; number: string }
  | {
      action: "create";
      number?: string;
      name?: string;
      kind?: "ASSET" | "LIABILITY" | "EQUITY" | "REVENUE" | "EXPENSE";
    };

export type ContactChoice =
  | { action: "use"; party_id: string }
  | { action: "create" };

/** By the `key` of the reviewed row; `null` forgets an earlier choice. */
export interface ImportChoices {
  accounts?: Record<string, AccountChoice | null>;
  contacts?: Record<string, ContactChoice | null>;
}

export interface ImportFormat {
  role: ImportFileRole;
  /** Where to find the export in the other product. */
  how: string;
  /** Whether its maker publishes the layout. */
  documented: boolean;
  undocumented?: string;
  fields: ImportField[];
}

const seg = encodeURIComponent;

const post = (body?: unknown): RequestInit => ({
  method: "POST",
  ...(body === undefined ? {} : { body: JSON.stringify(body) }),
});

async function call<T>(
  path: string,
  init: RequestInit,
  options: CallOptions,
): Promise<T> {
  return unwrapV2Read<T>(await requestJson(`${ROOT}${path}`, init, options));
}

export const migrationApi = {
  /** The files each source gives and how to export them. */
  formats: async (
    options: CallOptions = {},
  ): Promise<{ source: ImportSource; files: ImportFormat[] }[]> =>
    (
      await call<{
        sources: { source: ImportSource; files: ImportFormat[] }[];
      }>("/formats", {}, options)
    ).sources,
  list: async (options: CallOptions = {}): Promise<ImportSummary[]> =>
    (await call<{ items: ImportSummary[] }>("", {}, options)).items,
  /** Needs `x-book-id` in the options' headers, as other v2 writes do. */
  create: (source: ImportSource, asOfDate: string, options: CallOptions = {}) =>
    call<ClientImport>("", post({ source, as_of_date: asOfDate }), options),
  read: (id: string, options: CallOptions = {}) =>
    call<ClientImport>(`/${seg(id)}`, {}, options),

  /** The same file twice for one purpose is kept once. */
  addFile: (
    id: string,
    mediaId: string,
    role: ImportFileRole,
    options: CallOptions = {},
  ) =>
    call<ClientImport>(
      `/${seg(id)}/files`,
      post({ media_id: mediaId, role }),
      options,
    ),
  /** Set how a file is read. It is read again; with `confirmed` it counts. */
  setFile: (
    id: string,
    file: string,
    settings: ImportFileSettings,
    confirmed: boolean,
    options: CallOptions = {},
  ) =>
    call<ClientImport>(
      `/${seg(id)}/files/${seg(file)}`,
      post({ settings, confirmed }),
      options,
    ),
  removeFile: (id: string, file: string, options: CallOptions = {}) =>
    call<ClientImport>(
      `/${seg(id)}/files/${seg(file)}/remove`,
      post(),
      options,
    ),

  /** What posting would do. Writes nothing. */
  review: (id: string, options: CallOptions = {}) =>
    call<ImportReview>(`/${seg(id)}/review`, {}, options),
  /** One of the review's long lists, at most 500 rows at a time. */
  reviewList: <L extends keyof ReviewLists>(
    id: string,
    list: L,
    page: { offset?: number; limit?: number; new?: boolean } = {},
    options: CallOptions = {},
  ) => {
    const query = new URLSearchParams();
    for (const [name, value] of Object.entries(page))
      if (value !== undefined) query.set(name, String(value));
    const suffix = query.toString();
    return call<{ items: ReviewLists[L][]; total: number; offset: number }>(
      `/${seg(id)}/review/${list}${suffix ? `?${suffix}` : ""}`,
      {},
      options,
    );
  },
  /** Answers with the review as the choices leave it. */
  choose: (id: string, choices: ImportChoices, options: CallOptions = {}) =>
    call<ImportReview>(`/${seg(id)}/choices`, post(choices), options),

  /** Approve the review with this digest. Refused (409) when it changed. */
  post: (id: string, digest: string, options: CallOptions = {}) =>
    call<ClientImport>(`/${seg(id)}/post`, post({ digest }), options),
  /** Undo a posted import. Accounts and contacts stay, with nothing on them. */
  reverse: (id: string, reason: string, options: CallOptions = {}) =>
    call<ClientImport>(`/${seg(id)}/reverse`, post({ reason }), options),
  discard: (id: string, options: CallOptions = {}) =>
    call<{ discarded: string }>(`/${seg(id)}/discard`, post(), options),
};
