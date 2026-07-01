import type { ColumnDef } from "@tanstack/react-table";

import { MoneyCell } from "@/components/money-cell";
import type { LedgerEntry } from "@/lib/graphql/types";

/**
 * Column definitions for the data-driven `Ledger_View` `DataTable`.
 *
 * Unlike the scaffold's fixture columns in `lib/columns.tsx`, these columns are
 * typed over the real {@link LedgerEntry} shape returned by
 * `getTransactionLedger`. The monetary columns (`debits`, `credits`) render
 * through the shared {@link MoneyCell}, which is right-aligned, monospace, and
 * `tabular-nums` so decimal points align on a common vertical axis (Req 3.5,
 * 2.2, 15.2). Each amount is an exact {@link LedgerEntry.debits}/`credits`
 * `MonetaryString` — the cell formats it through the `Decimal_Engine` and never
 * coerces it through a JavaScript `number`; an invalid value surfaces a
 * non-blocking marker (Req 2.5).
 *
 * The header cells for the monetary columns are right-aligned to match their
 * right-aligned figures.
 */
export const ledgerColumns: ColumnDef<LedgerEntry>[] = [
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
    cell: ({ row }) => <MoneyCell value={row.original.debits} aria-label="Debits" />,
  },
  {
    accessorKey: "credits",
    header: () => <div className="text-right">Credits</div>,
    cell: ({ row }) => (
      <MoneyCell value={row.original.credits} aria-label="Credits" />
    ),
  },
];
