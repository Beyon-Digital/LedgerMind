//! A list as a real table: a checkbox, what the row is, its columns and its own
//! controls. On a phone the columns fold under the row's name, so nothing a
//! person needs is off to the side.

import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  TableSelectCell,
  TableSelectHead,
  type RowSelection,
} from "@finops/ui/primitives";

import { useViewport } from "../../../app/viewport";
import { navigate } from "../../../lib/router";
import type { ListColumn } from "./columns";
import type { ListViewState } from "./useListView";

/** What a click on the row itself must leave alone. */
const OWN_CLICK = "a,button,input,select,textarea,label,[role]";

/** Figures are first wanted largest first; everything else first to last. A
 * third press gives the server's order back. */
function nextSort<Row>(view: ListViewState<Row>, column: ListColumn<Row>) {
  const first = column.numeric ? "descending" : "ascending";
  const second = column.numeric ? "ascending" : "descending";
  if (view.sort?.column !== column.id) return { column: column.id, direction: first } as const;
  if (view.sort.direction === first) return { column: column.id, direction: second } as const;
  return null;
}

export interface ListTableProps<Row> {
  /** The table's name, for example "Bills". */
  label: string;
  view: ListViewState<Row>;
  rows: readonly Row[];
  rowId: (row: Row) => string;
  /** The row in a few words, for its checkbox: "Orbit Traders INV-7". */
  rowName: (row: Row) => string;
  selection?: RowSelection<string>;
  /** Where the row opens. A click anywhere on it goes there too; the keyboard
   * uses the link in the first cell. */
  href?: (row: Row) => string | undefined;
  /** The row is on its way out: only its first cell still shows. */
  leaving?: (row: Row) => boolean;
  /** Rows taller than a line or two read from the top. */
  tall?: boolean;
  busy?: boolean;
}

export function ListTable<Row>({
  label,
  view,
  rows,
  rowId,
  rowName,
  selection,
  href,
  leaving,
  tall = false,
  busy = false,
}: ListTableProps<Row>): React.JSX.Element {
  const { compact } = useViewport();
  const lead = view.visible.find((column) => column.lead);
  const others = view.visible.filter((column) => !column.lead);
  const cells = compact ? others.filter((column) => column.phone === "end") : others;
  const under = compact
    ? others.filter((column) => column.phone !== "end" && column.phone !== "lead")
    : [];
  const align = tall ? "align-top py-4" : undefined;

  const heading = (column: ListColumn<Row>) => (
    <TableHead
      key={column.id}
      numeric={column.numeric}
      sort={view.sort?.column === column.id ? view.sort.direction : "none"}
      onSort={column.sortBy ? () => view.setSort(nextSort(view, column)) : undefined}
    >
      {column.controls ? <span className="sr-only">{column.label}</span> : column.label}
    </TableHead>
  );

  return (
    <Table aria-label={label} aria-busy={busy || undefined}>
      <TableHeader>
        <TableRow>
          {selection ? (
            <TableSelectHead
              checked={selection.headChecked}
              onCheckedChange={selection.toggleAll}
              label={`Select all ${label.toLocaleLowerCase()}`}
            />
          ) : null}
          {lead ? heading(lead) : null}
          {cells.map(heading)}
        </TableRow>
      </TableHeader>
      <TableBody>
        {rows.map((row) => {
          const id = rowId(row);
          const target = href?.(row);
          const gone = leaving?.(row) ?? false;
          const lines = gone
            ? []
            : under.flatMap((column) => {
                const shown = column.cell(row, "under");
                return shown == null || shown === "" ? [] : [<div key={column.id}>{shown}</div>];
              });
          return (
            <TableRow
              key={id}
              data-testid="list-row"
              selected={selection?.isSelected(id)}
              className={target ? "cursor-pointer hover:bg-surface-2" : undefined}
              onClick={
                target
                  ? (event) => {
                      if (event.metaKey || event.ctrlKey || event.shiftKey) return;
                      if (event.target instanceof Element && event.target.closest(OWN_CLICK))
                        return;
                      if (window.getSelection()?.toString()) return;
                      navigate(target);
                    }
                  : undefined
              }
            >
              {selection ? (
                gone ? (
                  <TableCell />
                ) : (
                  <TableSelectCell
                    checked={selection.isSelected(id)}
                    onCheckedChange={(checked) => selection.toggle(id, checked)}
                    label={`Select ${rowName(row)}`}
                    className={tall ? "align-top py-2" : undefined}
                  />
                )
              ) : null}
              {lead ? (
                <TableCell className={align}>
                  {lead.cell(row)}
                  {lines.length > 0 ? (
                    <div className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-1 text-text-2">
                      {lines}
                    </div>
                  ) : null}
                </TableCell>
              ) : null}
              {cells.map((column) => (
                <TableCell key={column.id} numeric={column.numeric} className={align}>
                  {gone ? null : column.cell(row, "cell")}
                </TableCell>
              ))}
            </TableRow>
          );
        })}
      </TableBody>
    </Table>
  );
}
