import * as React from "react";
import {
  flexRender,
  getCoreRowModel,
  useReactTable,
  type ColumnDef,
  type RowSelectionState,
} from "@tanstack/react-table";

import { cn } from "../lib/utils";

/**
 * Props for the high-density {@link DataTable}.
 *
 * The component is generic over `TData` (the shape of a single row datum) and
 * `TValue` (the cell value type used by the column definitions), matching the
 * `@tanstack/react-table` `ColumnDef` signature.
 */
export interface DataTableProps<TData, TValue> {
  /** Column definitions passed straight through to `@tanstack/react-table`. */
  columns: ColumnDef<TData, TValue>[];
  /** The row data. This array is never mutated by the component. */
  data: TData[];
  /** Enable per-row selection checkboxes. Defaults to `true`. */
  enableRowSelection?: boolean;
  /** Pin the header row to the top of the scroll region. Defaults to `true`. */
  stickyHeader?: boolean;
}

/**
 * A reusable selection checkbox column injected at the head of the column list
 * when `enableRowSelection` is on. Kept module-private so callers only ever
 * supply their domain columns.
 */
function selectionColumn<TData, TValue>(): ColumnDef<TData, TValue> {
  return {
    id: "__select__",
    enableSorting: false,
    header: ({ table }) => (
      <input
        type="checkbox"
        aria-label="Select all rows"
        checked={table.getIsAllRowsSelected()}
        ref={(el) => {
          if (el) el.indeterminate = table.getIsSomeRowsSelected();
        }}
        onChange={table.getToggleAllRowsSelectedHandler()}
      />
    ),
    cell: ({ row }) => (
      <input
        type="checkbox"
        aria-label="Select row"
        checked={row.getIsSelected()}
        disabled={!row.getCanSelect()}
        onChange={row.getToggleSelectedHandler()}
      />
    ),
  };
}

/**
 * `DataTable` — the high-density ledger table.
 *
 * Built on `@tanstack/react-table`. Renders exactly `data.length` body rows
 * plus a single header row, deriving every row from the table's row model
 * without ever mutating the input `data` array. When `stickyHeader` is enabled
 * the header row is pinned to the top edge of the scroll region. When
 * `enableRowSelection` is enabled a floating selection bar is rendered iff one
 * or more rows are selected, reporting the live selected-row count.
 */
export function DataTable<TData, TValue>({
  columns,
  data,
  enableRowSelection = true,
  stickyHeader = true,
}: DataTableProps<TData, TValue>): React.JSX.Element {
  const [rowSelection, setRowSelection] = React.useState<RowSelectionState>({});

  // Prepend the selection column without mutating the caller's `columns` array.
  const resolvedColumns = React.useMemo<ColumnDef<TData, TValue>[]>(
    () =>
      enableRowSelection
        ? [selectionColumn<TData, TValue>(), ...columns]
        : columns,
    [columns, enableRowSelection],
  );

  const table = useReactTable({
    data,
    columns: resolvedColumns,
    state: enableRowSelection ? { rowSelection } : undefined,
    enableRowSelection,
    onRowSelectionChange: enableRowSelection ? setRowSelection : undefined,
    getCoreRowModel: getCoreRowModel(),
  });

  const selectedCount = enableRowSelection
    ? table.getSelectedRowModel().rows.length
    : 0;

  return (
    <div className="relative w-full">
      <div className="w-full overflow-auto rounded-md border border-border">
        <table className="w-full border-collapse text-sm text-ink">
          <thead
            className={cn(
              "bg-surface",
              stickyHeader && "sticky top-0 z-10",
            )}
          >
            {table.getHeaderGroups().map((headerGroup) => (
              <tr key={headerGroup.id} className="border-b border-border">
                {headerGroup.headers.map((header) => (
                  <th
                    key={header.id}
                    className="h-9 px-3 text-left align-middle font-medium text-muted"
                  >
                    {header.isPlaceholder
                      ? null
                      : flexRender(
                          header.column.columnDef.header,
                          header.getContext(),
                        )}
                  </th>
                ))}
              </tr>
            ))}
          </thead>
          <tbody>
            {table.getRowModel().rows.map((row) => (
              <tr
                key={row.id}
                data-state={row.getIsSelected() ? "selected" : undefined}
                className="border-b border-border last:border-0 hover:bg-bg data-[state=selected]:bg-bg"
              >
                {row.getVisibleCells().map((cell) => (
                  <td key={cell.id} className="h-9 px-3 align-middle">
                    {flexRender(cell.column.columnDef.cell, cell.getContext())}
                  </td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      </div>

      {enableRowSelection && selectedCount > 0 ? (
        <div
          role="status"
          aria-live="polite"
          className="absolute bottom-4 left-1/2 z-20 -translate-x-1/2 rounded-md border border-border bg-surface px-4 py-2 text-sm font-medium text-ink shadow-pop"
        >
          {selectedCount} selected
        </div>
      ) : null}
    </div>
  );
}
DataTable.displayName = "DataTable";
