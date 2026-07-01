import type { ColumnDef } from "@tanstack/react-table";

/**
 * Row model for the high-density ledger DataTable demo.
 *
 * Monetary fields (`debits`, `credits`) are kept as pre-formatted strings — the
 * scaffold never parses or rounds money into IEEE-754 floats. They are rendered
 * right-aligned with the `tabular-nums` font-variant so digits align in columns
 * (Requirement 2.4).
 */
export interface LedgerRow {
  id: string;
  postedAt: string;
  description: string;
  /** Pre-formatted debit amount, e.g. "1,200.00". Rendered tabular-nums, right-aligned. */
  debits: string;
  /** Pre-formatted credit amount, e.g. "0.00". Rendered tabular-nums, right-aligned. */
  credits: string;
}

/**
 * Renders a monetary cell: right-aligned and `tabular-nums` so the figures line
 * up vertically (Requirement 2.4). The monospace font reinforces the alignment
 * but `tabular-nums` is the load-bearing class for the numeric figure.
 */
function MoneyCell({ value }: { value: string }): React.JSX.Element {
  return (
    <div className="text-right font-mono tabular-nums">{value}</div>
  );
}

/**
 * Column definitions for the ledger DataTable. The monetary columns (`debits`,
 * `credits`) right-align both header and cell and apply `tabular-nums` to the
 * numeric figure.
 */
export const ledgerColumns: ColumnDef<LedgerRow>[] = [
  {
    accessorKey: "postedAt",
    header: "Posted",
  },
  {
    accessorKey: "description",
    header: "Description",
  },
  {
    accessorKey: "debits",
    header: () => <div className="text-right">Debits</div>,
    cell: ({ row }) => <MoneyCell value={row.original.debits} />,
  },
  {
    accessorKey: "credits",
    header: () => <div className="text-right">Credits</div>,
    cell: ({ row }) => <MoneyCell value={row.original.credits} />,
  },
];
