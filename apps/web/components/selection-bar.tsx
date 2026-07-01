"use client";

/**
 * Selection_Bar + Row_Actions — inline per-row actions and the bottom-center
 * bulk action bar layered over the reused `@finops/ui` `DataTable`
 * (Requirement 10).
 *
 * - {@link RowActions} renders the per-row Edit / Approve / Reject controls,
 *   revealed on row hover (or keyboard focus) at the far right of the row
 *   (Requirement 10.1). Edit opens the corresponding edit form in a right-side
 *   `Slideover` via {@link useOverlays} (Requirement 10.6).
 * - {@link SelectionBar} renders the bottom-center bulk bar showing the
 *   selected-row count plus Approve All and Export CSV, visible **iff** at
 *   least one row is selected and hidden at zero (Requirements 10.2, 10.3).
 *   Export CSV serializes the selected rows via {@link toCsv}, preserving each
 *   monetary column as its exact `MonetaryString` (Requirement 10.4).
 *
 * `selectionBarVisible` lives here (rather than in `lib/csv/export.ts`) because
 * it is the `Selection_Bar`'s own visibility predicate; it is a plain pure
 * function so the visibility property (task 11.2) can exercise it without a DOM.
 */

import { useOverlays } from "./overlay-provider";
import { toCsv, type CsvColumn } from "../lib/csv/export";

/**
 * The `Selection_Bar` is visible iff at least one row is selected
 * (Requirements 10.2, 10.3). Pure predicate over the selected-row count.
 */
export function selectionBarVisible(selectedCount: number): boolean {
  return selectedCount > 0;
}

/**
 * Triggers a client-side download of `csv` as a file named `fileName`. Guarded
 * for non-browser (test/SSR) environments where the DOM download APIs are
 * absent — in that case it is a no-op, and callers relying on the produced CSV
 * string should use {@link toCsv} directly.
 */
function downloadCsv(csv: string, fileName: string): void {
  if (
    typeof document === "undefined" ||
    typeof URL === "undefined" ||
    typeof URL.createObjectURL !== "function"
  ) {
    return;
  }
  const blob = new Blob([csv], { type: "text/csv;charset=utf-8;" });
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement("a");
  anchor.href = url;
  anchor.download = fileName;
  document.body.appendChild(anchor);
  anchor.click();
  document.body.removeChild(anchor);
  URL.revokeObjectURL(url);
}

/** Labels for the per-row actions; overridable for i18n/testing. */
export interface RowActionLabels {
  edit: string;
  approve: string;
  reject: string;
}

const DEFAULT_ROW_ACTION_LABELS: RowActionLabels = {
  edit: "Edit",
  approve: "Approve",
  reject: "Reject",
};

export interface RowActionsProps {
  /**
   * The edit form to present in a `Slideover` when Edit is activated
   * (Requirement 10.6). When omitted, the Edit control is not rendered.
   */
  editForm?: React.ReactNode;
  /** Invoked when Approve is activated for this row. */
  onApprove?: () => void;
  /** Invoked when Reject is activated for this row. */
  onReject?: () => void;
  /** Overridable action labels. */
  labels?: Partial<RowActionLabels>;
}

/**
 * Per-row actions revealed on hover/focus at the far right of a table row
 * (Requirement 10.1). The parent row must carry the `group` class so the
 * `group-hover`/`focus-within` reveal applies; the actions are anchored to the
 * row's right edge.
 *
 * Edit opens `editForm` in a right-side `Slideover` (Requirement 10.6),
 * capturing the Edit control as the focus-restore opener. Approve and Reject
 * invoke their callbacks.
 */
export function RowActions({
  editForm,
  onApprove,
  onReject,
  labels,
}: RowActionsProps): React.JSX.Element {
  const { openSlideover } = useOverlays();
  const resolved = { ...DEFAULT_ROW_ACTION_LABELS, ...labels };

  return (
    <div
      data-row-actions=""
      className="absolute right-0 top-1/2 flex -translate-y-1/2 items-center gap-1 pr-2 opacity-0 transition-opacity duration-150 group-hover:opacity-100 focus-within:opacity-100"
    >
      {editForm !== undefined ? (
        <button
          type="button"
          data-row-action="edit"
          className="rounded px-2 py-1 text-sm text-fg hover:bg-muted"
          onClick={(event) => openSlideover(editForm, event.currentTarget)}
        >
          {resolved.edit}
        </button>
      ) : null}
      <button
        type="button"
        data-row-action="approve"
        className="rounded px-2 py-1 text-sm text-accent hover:bg-muted"
        onClick={onApprove}
      >
        {resolved.approve}
      </button>
      <button
        type="button"
        data-row-action="reject"
        className="rounded px-2 py-1 text-sm text-danger hover:bg-muted"
        onClick={onReject}
      >
        {resolved.reject}
      </button>
    </div>
  );
}

export interface SelectionBarProps<T> {
  /** The currently selected rows. The bar is visible iff this is non-empty. */
  selectedRows: readonly T[];
  /** CSV column definitions; monetary columns return exact `MonetaryString`s. */
  columns: readonly CsvColumn<T>[];
  /** Invoked with the selected rows when Approve All is activated. */
  onApproveAll?: (rows: readonly T[]) => void;
  /** File name for the exported CSV. Defaults to `export.csv`. */
  csvFileName?: string;
}

/**
 * The bottom-center bulk action bar. Visible iff at least one row is selected
 * (Requirements 10.2, 10.3); renders the selected-row count, an Approve All
 * control, and an Export CSV control. Export CSV serializes the selected rows
 * via {@link toCsv}, preserving each monetary column as its exact
 * `MonetaryString` (Requirement 10.4).
 */
export function SelectionBar<T>({
  selectedRows,
  columns,
  onApproveAll,
  csvFileName = "export.csv",
}: SelectionBarProps<T>): React.JSX.Element | null {
  const count = selectedRows.length;

  if (!selectionBarVisible(count)) {
    return null;
  }

  const handleExport = (): void => {
    downloadCsv(toCsv(selectedRows, columns), csvFileName);
  };

  return (
    <div
      role="region"
      aria-label="Bulk actions"
      data-selection-bar=""
      className="fixed bottom-6 left-1/2 z-40 flex -translate-x-1/2 items-center gap-4 rounded-lg border border-border bg-surface px-4 py-2 shadow-lg"
    >
      <span data-selection-count aria-live="polite" className="text-sm font-medium text-fg">
        {count} selected
      </span>
      <button
        type="button"
        data-bulk-action="approve-all"
        className="rounded bg-accent px-3 py-1 text-sm font-medium text-accent-fg hover:opacity-90"
        onClick={() => onApproveAll?.(selectedRows)}
      >
        Approve All
      </button>
      <button
        type="button"
        data-bulk-action="export-csv"
        className="rounded border border-border px-3 py-1 text-sm font-medium text-fg hover:bg-muted"
        onClick={handleExport}
      >
        Export CSV
      </button>
    </div>
  );
}
