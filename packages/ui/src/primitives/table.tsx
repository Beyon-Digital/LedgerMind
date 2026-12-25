import { ArrowDown, ArrowUp, ChevronsUpDown } from "../icons";
import * as React from "react";

import { cn } from "../lib/utils";
import { Checkbox } from "./checkbox";
import { useControllable } from "./use-controllable";

export interface TableProps extends React.ComponentPropsWithoutRef<"table"> {
  /** Classes for the scrolling box around the table. */
  containerClassName?: string;
}

/**
 * A plain, semantic table for lists of records: real `table`, `thead`, `th` and
 * `td` elements, 1px row rules, no shadows or stripes. A table wider than its
 * place scrolls sideways inside its own box, so a figure is never wrapped or
 * cut. Name it with `aria-label` or `aria-labelledby`.
 */
export const Table = React.forwardRef<HTMLTableElement, TableProps>(function Table(
  { className, containerClassName, ...props },
  ref,
) {
  return (
    <div data-slot="table-container" className={cn("w-full overflow-x-auto", containerClassName)}>
      <table
        ref={ref}
        data-slot="table"
        className={cn("w-full border-collapse text-left text-sm text-text", className)}
        {...props}
      />
    </div>
  );
});

export const TableHeader = React.forwardRef<
  HTMLTableSectionElement,
  React.ComponentPropsWithoutRef<"thead">
>(function TableHeader(props, ref) {
  return <thead ref={ref} data-slot="table-header" {...props} />;
});

export const TableBody = React.forwardRef<
  HTMLTableSectionElement,
  React.ComponentPropsWithoutRef<"tbody">
>(function TableBody(props, ref) {
  return <tbody ref={ref} data-slot="table-body" {...props} />;
});

export interface TableRowProps extends React.ComponentPropsWithoutRef<"tr"> {
  /**
   * The row is one of the chosen ones. It takes the surface-2 fill; the row's
   * own checked `TableSelectCell` is what says so to everyone.
   */
  selected?: boolean;
}

export const TableRow = React.forwardRef<HTMLTableRowElement, TableRowProps>(function TableRow(
  { className, selected = false, ...props },
  ref,
) {
  return (
    <tr
      ref={ref}
      data-slot="table-row"
      data-state={selected ? "selected" : undefined}
      className={cn("border-b border-border data-[state=selected]:bg-surface-2", className)}
      {...props}
    />
  );
});

export type TableSort = "ascending" | "descending" | "none";

export interface TableHeadProps extends React.ComponentPropsWithoutRef<"th"> {
  /** A column of figures: the heading lines up with them on the right. */
  numeric?: boolean;
  /** Which way this column orders the rows now. Used with `onSort`. */
  sort?: TableSort;
  /**
   * Makes the heading a button that asks for this column's order to change; the
   * caller decides the next order and re-reads the rows. The `th` carries
   * `aria-sort` and an arrow shows the direction.
   */
  onSort?: () => void;
}

const sortIcons = { ascending: ArrowUp, descending: ArrowDown, none: ChevronsUpDown } as const;

/** A column heading: xs/500 on text-2, 40px tall. */
export const TableHead = React.forwardRef<HTMLTableCellElement, TableHeadProps>(function TableHead(
  { className, numeric = false, sort = "none", onSort, scope = "col", children, ...props },
  ref,
) {
  const SortIcon = sortIcons[sort];
  return (
    <th
      ref={ref}
      scope={scope}
      data-slot="table-head"
      aria-sort={onSort ? sort : undefined}
      className={cn(
        "h-10 whitespace-nowrap px-3 py-0 align-middle text-xs font-medium text-text-2",
        numeric ? "text-right" : "text-left",
        className,
      )}
      {...props}
    >
      {onSort ? (
        <button
          type="button"
          data-slot="table-sort"
          onClick={onSort}
          className={cn(
            "inline-flex h-10 items-center gap-1 rounded-md border-0 bg-transparent p-0 text-xs font-medium",
            "hover:text-text pointer-coarse:h-11",
            sort === "none" ? "text-text-2" : "text-text",
            // The arrow leads a right-aligned heading, so the label stays on the
            // figures' edge.
            numeric && "flex-row-reverse",
          )}
        >
          {children}
          <SortIcon aria-hidden="true" className="size-4 shrink-0 stroke-icon" />
        </button>
      ) : (
        children
      )}
    </th>
  );
});

export interface TableCellProps extends React.ComponentPropsWithoutRef<"td"> {
  /**
   * A figure (money, a quantity, a rate): right aligned, tabular numerals, never
   * wrapped. Pass text that is already formatted; a figure is never animated.
   */
  numeric?: boolean;
}

/** A body cell: sm text, at least 44px tall. */
export const TableCell = React.forwardRef<HTMLTableCellElement, TableCellProps>(function TableCell(
  { className, numeric = false, ...props },
  ref,
) {
  return (
    <td
      ref={ref}
      data-slot="table-cell"
      data-numeric={numeric || undefined}
      className={cn(
        "h-11 px-3 py-2 align-middle",
        numeric ? "whitespace-nowrap text-right tabular-nums" : "text-left",
        className,
      )}
      {...props}
    />
  );
});

export interface TableSelectHeadProps
  extends Omit<React.ComponentPropsWithoutRef<"th">, "children"> {
  /** `true` when every listed row is chosen, `"indeterminate"` when some are. */
  checked: boolean | "indeterminate";
  /** `true` asks for every listed row, `false` for none of them. */
  onCheckedChange: (checked: boolean) => void;
  /** The checkbox's name. */
  label?: string;
  disabled?: boolean;
}

/** The first heading of a selectable table: one checkbox for all listed rows. */
export const TableSelectHead = React.forwardRef<HTMLTableCellElement, TableSelectHeadProps>(
  function TableSelectHead(
    { checked, onCheckedChange, label = "Select all rows", disabled, className, ...props },
    ref,
  ) {
    return (
      <th
        ref={ref}
        scope="col"
        data-slot="table-select-head"
        className={cn("w-10 px-1 py-0 align-middle pointer-coarse:w-11", className)}
        {...props}
      >
        <Checkbox
          aria-label={label}
          checked={checked}
          disabled={disabled}
          onCheckedChange={(next) => onCheckedChange(next === true)}
        />
      </th>
    );
  },
);

export interface TableSelectCellProps
  extends Omit<React.ComponentPropsWithoutRef<"td">, "children"> {
  checked: boolean;
  onCheckedChange: (checked: boolean) => void;
  /** The checkbox's name: say which row, for example "Select invoice INV-0042". */
  label: string;
  disabled?: boolean;
}

/** The first cell of a selectable row: the row's own checkbox. */
export const TableSelectCell = React.forwardRef<HTMLTableCellElement, TableSelectCellProps>(
  function TableSelectCell(
    { checked, onCheckedChange, label, disabled, className, ...props },
    ref,
  ) {
    return (
      <td
        ref={ref}
        data-slot="table-select-cell"
        className={cn("w-10 px-1 py-0 align-middle pointer-coarse:w-11", className)}
        {...props}
      >
        <Checkbox
          aria-label={label}
          checked={checked}
          disabled={disabled}
          onCheckedChange={(next) => onCheckedChange(next === true)}
        />
      </td>
    );
  },
);

export interface RowSelectionOptions<Id extends string> {
  /** The chosen ids, when the caller holds them. */
  selected?: ReadonlySet<Id>;
  /** The ids chosen at first, when the hook holds them. */
  defaultSelected?: Iterable<Id>;
  onSelectedChange?: (selected: ReadonlySet<Id>) => void;
}

export interface RowSelection<Id extends string> {
  selected: ReadonlySet<Id>;
  isSelected: (id: Id) => boolean;
  /** Choose or drop one row. */
  toggle: (id: Id, checked: boolean) => void;
  /** For `TableSelectHead`: all, some or none of the listed rows are chosen. */
  headChecked: boolean | "indeterminate";
  /** Choose or drop every listed row. Rows chosen on another page are kept. */
  toggleAll: (checked: boolean) => void;
  clear: () => void;
}

/**
 * The state behind a selectable table. `ids` are the rows on screen now (one
 * page, or everything loaded so far); the header box answers for those only, so
 * it stays truthful when the list pages by cursor.
 */
export function useRowSelection<Id extends string>(
  ids: readonly Id[],
  options: RowSelectionOptions<Id> = {},
): RowSelection<Id> {
  const [initial] = React.useState<ReadonlySet<Id>>(() => new Set(options.defaultSelected ?? []));
  const [selected, setSelected] = useControllable<ReadonlySet<Id>>(
    options.selected,
    initial,
    options.onSelectedChange,
  );
  const chosenHere = ids.reduce((count, id) => (selected.has(id) ? count + 1 : count), 0);
  const headChecked =
    ids.length > 0 && chosenHere === ids.length ? true : chosenHere > 0 ? "indeterminate" : false;
  return {
    selected,
    isSelected: (id) => selected.has(id),
    toggle: (id, checked) => {
      if (selected.has(id) === checked) return;
      const next = new Set(selected);
      if (checked) next.add(id);
      else next.delete(id);
      setSelected(next);
    },
    headChecked,
    toggleAll: (checked) => {
      const next = new Set(selected);
      for (const id of ids) {
        if (checked) next.add(id);
        else next.delete(id);
      }
      setSelected(next);
    },
    clear: () => {
      if (selected.size > 0) setSelected(new Set());
    },
  };
}
