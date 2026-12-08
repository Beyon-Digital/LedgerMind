//! One table shape for every report. The screen renders it and the CSV export
//! reads it, so the same rows are exported as shown. Money cells hold the
//! four-decimal text the server sent: nothing here parses or adds amounts. The
//! screen writes them in their currency; the export keeps the exact text.

import { displayMoney } from "../../lib/finance";
import type {
  AgingPage,
  BalanceSheet,
  IncomeStatement,
  StatementGroup,
  StatementPage,
  TieOut,
  TrialBalance,
} from "./api";
import { formatDay } from "./period";

export interface ReportColumn {
  label: string;
  align?: "right";
  /** Its cells are amounts of money. */
  money?: true;
}

/** `section` heads a group, `total` closes one, `note` carries a sentence. */
export type RowKind = "section" | "line" | "total" | "note";

export interface ReportRow {
  kind: RowKind;
  cells: string[];
}

export interface ReportTable {
  columns: ReportColumn[];
  rows: ReportRow[];
  /** The column naming each row's currency; without one, amounts are in the
   * books' currency. */
  currencyColumn?: number;
}

const money = displayMoney;

export const UNKNOWN_PARTY = "Unknown party";

const sentence = (text: string): string => {
  const lower = text.toLowerCase();
  return lower.charAt(0).toUpperCase() + lower.slice(1);
};

type StatementSection = IncomeStatement["revenue"];

function sectionRows(section: StatementSection): ReportRow[] {
  return [
    { kind: "section", cells: [sentence(section.name), "", ""] },
    ...section.rows.map(
      (r): ReportRow => ({
        kind: "line",
        cells: [r.account_number, r.account_name, money(r.net_balance)],
      }),
    ),
    {
      kind: "total",
      cells: ["", `Total ${section.name.toLowerCase()}`, money(section.total)],
    },
  ];
}

const STATEMENT_COLUMNS: ReportColumn[] = [
  { label: "Account" },
  { label: "Name" },
  { label: "Amount", align: "right", money: true },
];

export function incomeTable(data: IncomeStatement): ReportTable | null {
  if (data.revenue.rows.length === 0 && data.expenses.rows.length === 0) return null;
  return {
    columns: STATEMENT_COLUMNS,
    rows: [
      ...sectionRows(data.revenue),
      ...sectionRows(data.expenses),
      { kind: "total", cells: ["", "Net income", money(data.net_income)] },
    ],
  };
}

export function balanceTable(data: BalanceSheet): ReportTable | null {
  if (
    data.assets.rows.length === 0 &&
    data.liabilities.rows.length === 0 &&
    data.equity.rows.length === 0
  ) {
    return null;
  }
  return {
    columns: STATEMENT_COLUMNS,
    rows: [
      ...sectionRows(data.assets),
      ...sectionRows(data.liabilities),
      ...sectionRows(data.equity),
      {
        kind: "total",
        cells: ["", "Liabilities plus equity", money(data.liabilities_plus_equity)],
      },
      {
        kind: "note",
        cells: [
          "",
          data.balanced
            ? "Assets equal liabilities plus equity."
            : "Assets do not equal liabilities plus equity.",
          "",
        ],
      },
    ],
  };
}

export function trialTable(data: TrialBalance): ReportTable | null {
  if (data.rows.length === 0) return null;
  return {
    columns: [
      { label: "Account" },
      { label: "Name" },
      { label: "Debits", align: "right", money: true },
      { label: "Credits", align: "right", money: true },
      { label: "Net balance", align: "right", money: true },
    ],
    rows: [
      ...data.rows.map(
        (r): ReportRow => ({
          kind: "line",
          cells: [
            r.account_number,
            r.account_name,
            money(r.debit_total),
            money(r.credit_total),
            money(r.net_balance),
          ],
        }),
      ),
      {
        kind: "total",
        cells: ["", "Total", money(data.total_debits), money(data.total_credits), ""],
      },
      {
        kind: "note",
        cells: [
          "",
          data.balanced ? "Debits equal credits." : "Debits do not equal credits.",
          "",
          "",
          "",
        ],
      },
    ],
  };
}

/** `CURRENT` comes back in capitals; the other labels (`1-30`, `91+`) are shown as returned. */
export function bucketLabel(label: string): string {
  return label === "CURRENT" ? "Current" : label;
}

/**
 * Aging as a table with one column per bucket: each open item's remaining
 * amount sits in its own bucket's column, and the totals rows carry the
 * server's per-currency bucket totals. Pages are concatenated; nothing is added.
 */
export function agingTable(
  pages: readonly AgingPage[],
  partyNames: ReadonlyMap<string, string>,
): ReportTable | null {
  const first = pages[0];
  if (!first) return null;
  const labels = first.bucket_labels;
  const rows = pages.flatMap((p) => p.rows);
  if (rows.length === 0) return null;

  const columns: ReportColumn[] = [
    { label: "Party" },
    { label: "Document" },
    { label: "Due date" },
    { label: "Currency" },
    ...labels.map(
      (label): ReportColumn => ({ label: bucketLabel(label), align: "right", money: true }),
    ),
  ];
  const blanks = (): string[] => labels.map(() => "");

  const lines = rows.map((row): ReportRow => {
    const amounts = blanks();
    const index = labels.indexOf(row.bucket);
    amounts[index >= 0 ? index : amounts.length - 1] = money(row.residual_as_of);
    return {
      kind: "line",
      cells: [
        partyNames.get(row.party_id) ?? UNKNOWN_PARTY,
        row.document_number,
        formatDay(row.due_date),
        row.currency,
        ...amounts,
      ],
    };
  });

  const totals = first.totals.map(
    (t): ReportRow => ({
      kind: "total",
      cells: [
        "Total",
        `${t.item_count} ${t.item_count === 1 ? "item" : "items"}`,
        "",
        t.currency,
        ...labels.map((_, i) => money(t.bucket_totals[i])),
      ],
    }),
  );
  return { columns, rows: [...lines, ...totals], currencyColumn: 3 };
}

const LINE_LABELS: Record<string, string> = {
  DOCUMENT_ISSUED: "Document issued",
  SETTLEMENT_DECLARED: "Payment or credit declared",
  ALLOCATION_APPLIED: "Applied to a document",
  ALLOCATION_REVERSED: "Application reversed",
  SETTLEMENT_CONSUMED: "Refund",
  SETTLEMENT_RELEASED: "Held amount released",
};

export function statementLineLabel(kind: string): string {
  return LINE_LABELS[kind] ?? sentence(kind.replace(/_/g, " "));
}

/** Later pages repeat each currency's group with its next lines: join them in first-seen order. */
export function mergeStatementPages(pages: readonly StatementPage[]): StatementGroup[] {
  const groups = new Map<string, StatementGroup>();
  for (const page of pages) {
    for (const group of page.statements) {
      const key = `${group.book_id}|${group.currency}`;
      const seen = groups.get(key);
      groups.set(
        key,
        seen
          ? { ...seen, lines: [...seen.lines, ...group.lines], has_more: group.has_more }
          : group,
      );
    }
  }
  return [...groups.values()];
}

/** Statement lines as returned, between each currency's opening and closing balance. */
export function statementTable(pages: readonly StatementPage[]): ReportTable | null {
  const first = pages[0];
  if (!first) return null;
  const groups = mergeStatementPages(pages);
  if (groups.length === 0) return null;
  const rows: ReportRow[] = [];
  for (const group of groups) {
    rows.push({
      kind: "line",
      cells: [
        group.currency,
        formatDay(first.from),
        "Opening balance",
        "",
        money(group.opening_balance),
      ],
    });
    for (const line of group.lines) {
      rows.push({
        kind: "line",
        cells: [
          group.currency,
          formatDay(line.accounting_date),
          statementLineLabel(line.kind),
          line.reference ?? "",
          money(line.amount),
        ],
      });
    }
    rows.push({
      kind: "total",
      cells: [
        group.currency,
        formatDay(first.to),
        "Closing balance",
        "",
        money(group.closing_balance),
      ],
    });
  }
  return {
    columns: [
      { label: "Currency" },
      { label: "Date" },
      { label: "Activity" },
      { label: "Reference" },
      { label: "Amount", align: "right", money: true },
    ],
    rows,
    currencyColumn: 0,
  };
}

/** Exact-text comparison: a control account ties out only when its difference is `0.0000`. */
export function tieOutTable(data: TieOut): ReportTable | null {
  if (data.rows.length === 0 && data.gaps.length === 0) return null;
  const width = 8;
  return {
    currencyColumn: 2,
    columns: [
      { label: "Side" },
      { label: "Control account" },
      { label: "Currency" },
      { label: "GL balance", align: "right", money: true },
      { label: "Subledger", align: "right", money: true },
      { label: "Held", align: "right", money: true },
      { label: "Difference", align: "right", money: true },
      { label: "Status" },
    ],
    rows: [
      ...data.rows.map(
        (r): ReportRow => ({
          kind: "line",
          cells: [
            r.side === "AR" ? "Invoices" : r.side === "AP" ? "Bills" : r.side,
            r.account_number,
            r.currency,
            money(r.gl_balance),
            money(r.subledger_residual),
            money(r.settlement_held),
            money(r.difference),
            (r.difference ?? "").trim() === "0.0000" ? "Ties out" : "Needs review",
          ],
        }),
      ),
      ...data.gaps.map(
        (g): ReportRow => ({
          kind: "note",
          cells: [`${g.role}: ${g.reason}`, ...Array.from({ length: width - 1 }, () => "")],
        }),
      ),
    ],
  };
}
