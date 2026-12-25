//! The two things every list offers in the header: how it is looked at (saved
//! views, order, columns) and the rows as a file.

import { useState } from "react";
import { Download, ListFilter, X } from "@finops/ui/icons";
import {
  Button,
  Checkbox,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  Input,
  Label,
  Select,
} from "@finops/ui/primitives";

import { HeaderOverflow } from "../../../app/HeaderAction";
import { useViewport } from "../../../app/viewport";
import { useOpener } from "../../../lib/opener";
import type { ListColumn } from "./columns";
import { downloadCsv, toCsv } from "./csv";
import type { ListViewState } from "./useListView";

const DEFAULT_ORDER = "default";

/** Today where the person is, for a file's name. */
function today(): string {
  const now = new Date();
  const two = (value: number) => String(value).padStart(2, "0");
  return `${now.getFullYear()}-${two(now.getMonth() + 1)}-${two(now.getDate())}`;
}

export function exportRows<Row>(
  name: string,
  columns: ReadonlyArray<ListColumn<Row>>,
  rows: readonly Row[],
): void {
  downloadCsv(`${name}-${today()}`, toCsv(columns, rows));
}

function ViewDialog<Row>({
  view,
  onClose,
}: {
  view: ListViewState<Row>;
  onClose: () => void;
}): React.JSX.Element {
  const { compact } = useViewport();
  const [name, setName] = useState("");
  const [missing, setMissing] = useState(false);
  const choosable = view.columns.filter((column) => !column.lead && !column.controls);
  const sortable = view.columns.filter((column) => column.sortBy);
  return (
    <div className="flex flex-col gap-6">
      {view.views.length > 0 ? (
        <ul aria-label="Saved views" className="m-0 flex list-none flex-col p-0">
          {view.views.map((saved) => (
            <li key={saved.name} className="flex items-center border-b border-border">
              <Button
                variant="ghost"
                className="min-w-0 flex-1 justify-start"
                aria-pressed={view.current === saved.name}
                onClick={() => {
                  view.apply(saved);
                  onClose();
                }}
              >
                <span className="min-w-0 truncate">{saved.name}</span>
                {view.current === saved.name ? (
                  <span className="text-xs text-text-2">On now</span>
                ) : null}
              </Button>
              <Button
                variant="ghost"
                size="icon"
                aria-label={`Remove view ${saved.name}`}
                title="Remove"
                onClick={() => view.remove(saved.name)}
              >
                <X aria-hidden="true" />
              </Button>
            </li>
          ))}
        </ul>
      ) : null}
      {/* A phone folds the columns away, and their headings with them. */}
      {compact && sortable.length > 0 ? (
        <Field label="Order">
          {(control) => (
            <Select
              {...control}
              value={view.sort ? `${view.sort.column} ${view.sort.direction}` : DEFAULT_ORDER}
              onValueChange={(value) => {
                const [column, direction] = value.split(" ");
                view.setSort(
                  column && (direction === "ascending" || direction === "descending")
                    ? { column, direction }
                    : null,
                );
              }}
              options={[
                { value: DEFAULT_ORDER, label: "As listed" },
                ...sortable.flatMap((column) => [
                  { value: `${column.id} ascending`, label: `${column.label}, ascending` },
                  { value: `${column.id} descending`, label: `${column.label}, descending` },
                ]),
              ]}
            />
          )}
        </Field>
      ) : null}
      <fieldset className="m-0 flex min-w-0 flex-col border-0 p-0">
        <legend className="p-0 text-sm font-medium text-text">Columns</legend>
        <div className="grid grid-cols-1 sm:grid-cols-2">
          {choosable.map((column) => {
            const id = `list-column-${column.id}`;
            return (
              <div key={column.id} className="flex items-center gap-1">
                <Checkbox
                  id={id}
                  checked={!view.hidden.includes(column.id)}
                  onCheckedChange={(checked) =>
                    view.setHidden(
                      checked === true
                        ? view.hidden.filter((other) => other !== column.id)
                        : [...view.hidden, column.id],
                    )
                  }
                />
                <Label htmlFor={id}>{column.label}</Label>
              </div>
            );
          })}
        </div>
      </fieldset>
      <form
        noValidate
        className="flex items-end gap-2"
        onSubmit={(event) => {
          event.preventDefault();
          const trimmed = name.trim();
          setMissing(!trimmed);
          if (!trimmed) return;
          view.save(trimmed);
          setName("");
        }}
      >
        <Field
          label="Save this view as"
          error={missing ? "Enter a name." : null}
          className="min-w-0 flex-1"
        >
          {(control) => (
            <Input
              {...control}
              value={name}
              maxLength={40}
              autoComplete="off"
              onChange={(event) => setName(event.target.value)}
            />
          )}
        </Field>
        <Button type="submit">Save</Button>
      </form>
      <div className="flex justify-end">
        <DialogClose asChild>
          <Button variant="primary">Done</Button>
        </DialogClose>
      </div>
    </div>
  );
}

export function ListTools<Row>({
  view,
  rows,
  file,
}: {
  view: ListViewState<Row>;
  /** The rows on screen, in their order. */
  rows: readonly Row[];
  /** The exported file's name, without the date. */
  file: string;
}): React.JSX.Element {
  const [open, setOpen] = useState(false);
  const opener = useOpener();
  return (
    <>
      <HeaderOverflow
        actions={[
          {
            icon: ListFilter,
            label: "View",
            onClick: () => {
              opener.remember();
              setOpen(true);
            },
          },
          {
            icon: Download,
            label: "Export",
            disabled: rows.length === 0,
            onClick: () => exportRows(file, view.visible, rows),
          },
        ]}
      />
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent title="View" onCloseAutoFocus={opener.restore}>
          <ViewDialog view={view} onClose={() => setOpen(false)} />
        </DialogContent>
      </Dialog>
    </>
  );
}

/** Said when a list is longer than an order reaches. */
export function SortReach({ count }: { count: number }): React.JSX.Element {
  return (
    <p role="status" className="m-0 text-center text-sm text-text-2">
      {`In order within the first ${count.toLocaleString()}.`}
    </p>
  );
}
