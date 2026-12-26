//! Two ways to fill a budget: last year's income and spending, raised or
//! lowered by a percentage, or a CSV with a column for each period. A file is
//! read and every row judged before anything reaches the grid.

import { useState } from "react";
import { useMutation } from "@tanstack/react-query";
import { FileUp } from "@finops/ui/icons";
import { budgets, type BudgetImportPreview } from "@finops/api-client";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  FilePicker,
  InlineError,
  Input,
} from "@finops/ui/primitives";

import { formatMonth } from "../period";
import { budgetRefusal } from "../words";
import { rowOf, type FiscalYear, type GridRow } from "./model";

const PERCENT = /^-?\d{1,4}(\.\d{1,4})?$/;
const MAX_BYTES = 1_000_000;

export function LastYearDialog({
  year,
  replaces,
  onRows,
  onClose,
  onCloseFocus,
}: {
  year: FiscalYear;
  /** The grid already holds something. */
  replaces: boolean;
  onRows: (rows: GridRow[]) => void;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const [uplift, setUplift] = useState("");
  const wrong = uplift.trim() !== "" && !PERCENT.test(uplift.trim());
  const [empty, setEmpty] = useState(false);
  const fill = useMutation({
    mutationFn: () =>
      budgets.prefill({
        fiscal_year_id: year.id,
        ...(uplift.trim() ? { uplift: uplift.trim() } : {}),
      }),
    onSuccess: (prefill) => {
      if (prefill.lines.length === 0) {
        setEmpty(true);
        return;
      }
      onRows(prefill.lines.map(rowOf));
      onClose();
    },
  });
  return (
    <Dialog open onOpenChange={(open) => !open && !fill.isPending && onClose()}>
      <DialogContent
        title="Start from last year"
        description={replaces ? "This replaces what is in the grid." : undefined}
        size="sm"
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={fill.isPending}>Cancel</Button>
            </DialogClose>
            <Button
              variant="primary"
              pending={fill.isPending}
              disabled={wrong}
              onClick={() => fill.mutate()}
            >
              Fill the grid
            </Button>
          </>
        }
      >
        <Field label="Change by (%)" error={wrong ? "Enter a percentage such as 5 or -2.5." : null}>
          {(control) => (
            <Input
              {...control}
              inputMode="decimal"
              autoComplete="off"
              className="tabular-nums"
              placeholder="0"
              value={uplift}
              disabled={fill.isPending}
              onChange={(event) => setUplift(event.target.value)}
            />
          )}
        </Field>
        {empty ? <InlineError message="Nothing was earned or spent in the year before." /> : null}
        {fill.error ? <InlineError message={budgetRefusal(fill.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}

/** The whole text of a file, or a reason it cannot be read here. */
async function textOf(file: File): Promise<string> {
  if (file.size > MAX_BYTES) throw new Error("too_large");
  return file.text();
}

export function CsvDialog({
  year,
  replaces,
  onRows,
  onClose,
  onCloseFocus,
}: {
  year: FiscalYear;
  replaces: boolean;
  onRows: (rows: GridRow[]) => void;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const [preview, setPreview] = useState<(BudgetImportPreview & { file: string }) | null>(null);
  const read = useMutation({
    mutationFn: async (file: File) => ({
      ...(await budgets.previewImport({ fiscal_year_id: year.id, csv: await textOf(file) })),
      file: file.name,
    }),
    onMutate: () => setPreview(null),
    onSuccess: setPreview,
  });
  // The checked lines carry ids only: the server's grid names the accounts.
  const use = useMutation({
    mutationFn: () => budgets.preview({ fiscal_year_id: year.id, lines: preview?.lines ?? [] }),
    onSuccess: (grid) => {
      onRows(grid.lines.map(rowOf));
      onClose();
    },
  });
  const busy = read.isPending || use.isPending;
  const bad = preview?.rows.filter((row) => row.action === "invalid") ?? [];
  const example = year.periods[0];
  return (
    <Dialog open onOpenChange={(open) => !open && !busy && onClose()}>
      <DialogContent
        title="Fill from a CSV"
        description={replaces ? "This replaces what is in the grid." : undefined}
        size="lg"
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={busy}>Cancel</Button>
            </DialogClose>
            <Button
              variant="primary"
              pending={use.isPending}
              disabled={!preview?.can_apply}
              onClick={() => use.mutate()}
            >
              Fill the grid
            </Button>
          </>
        }
      >
        <div className="flex flex-col gap-3">
          <p className="text-sm text-text-2">
            One row for each account: an “Account number” column, then a column for each period
            {example ? `, such as “${formatMonth(example.start, example.end)}”` : ""}.
          </p>
          <div className="flex flex-wrap items-center gap-3">
            <FilePicker
              label={preview ? "Choose another file" : "Choose a file"}
              icon={FileUp}
              accept=".csv,text/csv"
              disabled={busy}
              onFiles={(files) => files[0] && read.mutate(files[0])}
            />
            {read.isPending ? (
              <span role="status" className="text-sm text-text-2">
                Reading the file…
              </span>
            ) : preview ? (
              <span className="text-sm text-text-2">{preview.file}</span>
            ) : null}
          </div>
        </div>
        {read.error ? (
          <InlineError
            message={
              read.error.message === "too_large"
                ? "That file is over 1 MB. A budget holds at most 100 accounts."
                : budgetRefusal(read.error)
            }
          />
        ) : null}
        {preview ? (
          <div className="flex flex-col gap-3">
            <p role="status" className="text-sm font-medium text-text">
              {preview.counts.add} {preview.counts.add === 1 ? "account" : "accounts"} ready
              {preview.counts.invalid > 0 ? ` · ${preview.counts.invalid} to fix` : ""}
            </p>
            {preview.file_problems.map((problem) => (
              <InlineError key={problem} message={problem} />
            ))}
            {preview.ignored_columns.length > 0 ? (
              <p className="text-sm text-text-2">
                Columns not used: {preview.ignored_columns.join(", ")}
              </p>
            ) : null}
            {bad.length > 0 ? (
              <ul
                aria-label="Rows to fix"
                className="m-0 flex list-none flex-col divide-y divide-border border-y border-border p-0"
              >
                {bad.map((row) => (
                  <li key={row.row} className="py-2 text-sm text-text">
                    <span className="font-medium">
                      Row {row.row}
                      {row.account_number ? `, account ${row.account_number}` : ""}
                    </span>
                    : {row.problem}
                  </li>
                ))}
              </ul>
            ) : null}
          </div>
        ) : null}
        {use.error ? <InlineError message={budgetRefusal(use.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}
