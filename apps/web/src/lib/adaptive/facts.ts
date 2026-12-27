//! Reading counts out of the data screens already load. Nothing here asks the
//! server for anything: an unrecognised query or shape teaches nothing.

import type { Facts } from "./store";

type Row = Record<string, unknown>;

const isRow = (value: unknown): value is Row =>
  typeof value === "object" && value !== null && !Array.isArray(value);

/** The rows of a list answer: a plain array, `items` or `objects`, or every page
 * of an infinite query. `null` when it is none of these. */
export function rowsOf(data: unknown): Row[] | null {
  if (Array.isArray(data)) return data.filter(isRow);
  if (!isRow(data)) return null;
  if (Array.isArray(data.pages)) {
    const pages = data.pages.map(rowsOf);
    return pages.every((page) => page !== null) ? pages.flat() : null;
  }
  for (const name of ["items", "objects"]) {
    const list = data[name];
    if (Array.isArray(list)) return list.filter(isRow);
  }
  return null;
}

const upper = (value: unknown): string => (typeof value === "string" ? value.toUpperCase() : "");

/** What the rows of a list answer say; nothing when it is not a list. */
function fromRows(data: unknown, read: (rows: Row[]) => Facts): Facts | null {
  const rows = rowsOf(data);
  return rows ? read(rows) : null;
}

/** What one successful query says, keyed on the part of the key after
 * `["lm", tenant]`. */
export function factsFrom(path: readonly unknown[], data: unknown): Facts | null {
  const [area, second, third] = path;
  if (area === "needs-you" && second === "home") {
    return isRow(data) && typeof data.count === "number" ? { needsYou: data.count } : null;
  }
  if (area === "coming-up" && path.length === 1) {
    const rows = rowsOf(data);
    if (!rows) return null;
    const of = (kind: string) => rows.filter((row) => row.kind === kind);
    return {
      overdueReceivables: of("receivable_due").filter((row) => row.overdue === true).length,
      billsDue: of("payable_due").length,
      expectedBills: of("expected_supplier_bill").length,
      expectedStatements: of("expected_bank_statement").length,
      periodEnding: of("period_end").length,
    };
  }
  if (area === "overview" && path.length === 1) {
    if (!isRow(data)) return null;
    const facts: Facts = {};
    // Whether anything is owed. The overview's counts are of ledger accounts,
    // which exist in empty books, so the balances are what say it.
    const owes = (amount: unknown) =>
      typeof amount === "string" ? Number(/[1-9]/.test(amount)) : undefined;
    const receivable = owes(data.receivables);
    const payable = owes(data.payables);
    if (receivable !== undefined) facts.receivables = receivable;
    if (payable !== undefined) facts.payables = payable;
    if (Array.isArray(data.activity)) facts.postings = data.activity.length;
    return facts;
  }
  if (area === "money-in" && second === "open-items" && third === "all") {
    const rows = rowsOf(data);
    return rows
      ? { receivables: rows.filter((row) => upper(row.lifecycle) === "OPEN").length }
      : null;
  }
  if (area === "money-in" && second === "customers")
    return fromRows(data, (rows) => ({ customers: rows.length }));
  // Only the unfiltered bill list says how many wait; a filtered one would not.
  if (area === "money-out" && second === "bills" && third === "") {
    const rows = rowsOf(data);
    return rows
      ? {
          billsToReview: rows.filter((row) =>
            ["RECEIVED", "SUBMITTED"].includes(upper(row.lifecycle)),
          ).length,
        }
      : null;
  }
  if (area === "money-out" && second === "evidence" && path.length === 2) {
    return fromRows(data, (rows) => ({ documents: rows.length }));
  }
  if (area === "contacts" && path.length === 2) {
    if (second === "CUSTOMER") return fromRows(data, (rows) => ({ customers: rows.length }));
    if (second === "VENDOR") return fromRows(data, (rows) => ({ vendors: rows.length }));
    return null;
  }
  if (area === "cash-accounts" && path.length === 1)
    return fromRows(data, (rows) => ({ bankAccounts: rows.length }));
  if (area === "approvals" && second === "requested")
    return fromRows(data, (rows) => ({ approvalsRequested: rows.length }));
  if (area === "tax" && second === "registrations")
    return fromRows(data, (rows) => ({ taxRegistrations: rows.length }));
  return null;
}
