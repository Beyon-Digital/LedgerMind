//! Check how one file was read. No product publishes its column headings, so
//! which column is which is a suggestion: it is shown beside the file's first
//! rows, and the file does not count until a person has confirmed it. Tally's
//! own file has one question: whether an amount below zero is a debit.

import { useState } from "react";
import { useMutation } from "@tanstack/react-query";
import {
  IMPORT_FIELD_LABELS,
  IMPORT_ROLE_LABELS,
  confirmedSettings,
  migrationApi,
  type ClientImport,
  type ImportColumns,
  type ImportField,
  type ImportFile,
} from "@finops/api-client";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  InlineError,
  RadioGroup,
  RadioOption,
  Select,
} from "@finops/ui/primitives";

import { importMessage } from "./api";

const ABSENT = "none";
const DATES: readonly ImportField[] = ["date", "due_date"];

/** The columns two things were given to. */
export function usedTwice(columns: ImportColumns): ImportField[] {
  const seen = new Map<number, ImportField>();
  const twice: ImportField[] = [];
  for (const [field, column] of Object.entries(columns) as [ImportField, number][]) {
    if (seen.has(column)) twice.push(field);
    else seen.set(column, field);
  }
  return twice;
}

/** The first rows as they are in the file, each heading with what it is taken for. */
function Sample({
  file,
  columns,
}: {
  file: ImportFile;
  columns: ImportColumns;
}): React.JSX.Element | null {
  const headings = file.layout.headings ?? [];
  if (headings.length === 0) return null;
  const meaning = new Map(
    (Object.entries(columns) as [ImportField, number][]).map(([field, column]) => [column, field]),
  );
  return (
    <div
      role="region"
      aria-label="First rows of the file"
      tabIndex={0}
      className="w-full shrink-0 overflow-x-auto rounded-md border border-border"
    >
      <table className="w-full border-collapse text-sm">
        <thead>
          <tr className="border-b border-border-strong">
            {headings.map((heading, index) => {
              const field = meaning.get(index);
              return (
                <th
                  key={index}
                  scope="col"
                  className="px-3 py-2 text-left align-top font-medium whitespace-nowrap text-text"
                >
                  {heading || `Column ${index + 1}`}
                  <span className="block text-xs font-normal text-text-2">
                    {field ? `Read as ${IMPORT_FIELD_LABELS[field].toLowerCase()}` : "Not used"}
                  </span>
                </th>
              );
            })}
          </tr>
        </thead>
        <tbody>
          {(file.layout.sample ?? []).map((row, index) => (
            <tr key={index} className="border-b border-border last:border-b-0">
              {headings.map((_, cell) => (
                <td key={cell} className="px-3 py-2 whitespace-nowrap text-text-2">
                  {row[cell] ?? ""}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

export function FileDialog({
  importId,
  file,
  onSaved,
  onClose,
  onCloseFocus,
}: {
  importId: string;
  file: ImportFile;
  onSaved: (item: ClientImport) => void;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const start = confirmedSettings(file);
  const [columns, setColumns] = useState<ImportColumns>(start.columns ?? {});
  const [order, setOrder] = useState<"day" | "month" | null>(start.date_order ?? null);
  const [debit, setDebit] = useState(start.negative_is_debit ?? true);
  const [submitted, setSubmitted] = useState(false);
  const tally = file.role === "masters";
  const headings = file.layout.headings ?? [];
  const dated = DATES.some((field) => columns[field] !== undefined);
  const twice = usedTwice(columns);
  const save = useMutation({
    mutationFn: () =>
      migrationApi.setFile(
        importId,
        file.id,
        tally ? { negative_is_debit: debit } : { columns, date_order: dated ? order : null },
        true,
      ),
    onSuccess: (item) => {
      onSaved(item);
      onClose();
    },
  });
  const submit = () => {
    setSubmitted(true);
    if (twice.length === 0 && !(dated && order === null)) save.mutate();
  };
  const unreadable = !tally && headings.length === 0;
  return (
    <Dialog open onOpenChange={(open) => !open && !save.isPending && onClose()}>
      <DialogContent
        title={`Check ${file.name}`}
        description={
          tally
            ? "Tally does not say which sign is a debit. Compare a balance you know after this."
            : "We guessed what each column is. Compare with the rows below, and correct any that are wrong."
        }
        size="lg"
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={save.isPending}>Cancel</Button>
            </DialogClose>
            <Button
              variant="primary"
              pending={save.isPending}
              disabled={unreadable}
              onClick={submit}
            >
              Confirm
            </Button>
          </>
        }
      >
        {tally ? (
          <RadioGroup
            aria-label="An amount below zero is"
            value={debit ? "debit" : "credit"}
            onValueChange={(next) => setDebit(next === "debit")}
            disabled={save.isPending}
          >
            <RadioOption value="debit" title="Below zero is a debit" description="Tally’s usual" />
            <RadioOption value="credit" title="Below zero is a credit" />
          </RadioGroup>
        ) : unreadable ? (
          <InlineError
            message={`No column names were found in this file. Export the ${IMPORT_ROLE_LABELS[file.role].toLowerCase()} again with its heading row.`}
          />
        ) : (
          <>
            <Sample file={file} columns={columns} />
            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
              {file.fields.map((field) => (
                <Field
                  key={field}
                  label={IMPORT_FIELD_LABELS[field]}
                  error={
                    submitted && twice.includes(field) ? "Another field uses this column." : null
                  }
                >
                  {(control) => (
                    <Select
                      id={control.id}
                      aria-describedby={control["aria-describedby"]}
                      invalid={control.invalid}
                      value={columns[field] === undefined ? ABSENT : String(columns[field])}
                      disabled={save.isPending}
                      onValueChange={(next) =>
                        setColumns((held) => {
                          const rest = { ...held };
                          delete rest[field];
                          return next === ABSENT ? rest : { ...rest, [field]: Number(next) };
                        })
                      }
                      options={[
                        { value: ABSENT, label: "Not in this file" },
                        ...headings.map((heading, index) => ({
                          value: String(index),
                          label: heading || `Column ${index + 1}`,
                        })),
                      ]}
                    />
                  )}
                </Field>
              ))}
              {dated ? (
                <Field
                  label="Dates are written"
                  required
                  error={submitted && order === null ? "Choose how dates are written." : null}
                >
                  {(control) => (
                    <Select
                      id={control.id}
                      aria-describedby={control["aria-describedby"]}
                      invalid={control.invalid}
                      value={order}
                      placeholder="Choose"
                      disabled={save.isPending}
                      onValueChange={(next) => setOrder(next as "day" | "month")}
                      options={[
                        { value: "day", label: "Day first, 31/03/2026" },
                        { value: "month", label: "Month first, 03/31/2026" },
                      ]}
                    />
                  )}
                </Field>
              ) : null}
            </div>
          </>
        )}
        {save.error ? <InlineError message={importMessage(save.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}
