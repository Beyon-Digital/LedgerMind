//! CSV import for parties with a preview step. The file is read in the browser,
//! the server classifies every row without writing (create, update, needs a
//! decision, or invalid), and only the rows the person leaves ticked are
//! imported, all in one transaction.

import { useRef, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Download } from "@finops/ui/icons";
import type { IconName } from "@finops/icons";
import {
  Badge,
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  IconChip,
  InlineError,
  SuccessMark,
} from "@finops/ui/primitives";

import {
  importParties,
  newAttemptKey,
  previewPartyImport,
  type ImportCommitRow,
  type ImportPreview,
  type ImportPreviewItem,
  type ImportResult,
} from "../suite/api";
import { workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { parseCsv, templateCsv, toImportRows, type ImportRow } from "./csv";

type Step =
  | { name: "file" }
  | { name: "preview"; rows: ImportRow[]; preview: ImportPreview; ignored: string[] }
  | { name: "done"; result: ImportResult };

/** `File.text()` where it exists, a FileReader where it does not. */
function readText(file: File): Promise<string> {
  if (typeof file.text === "function") return file.text();
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result ?? ""));
    reader.onerror = () => reject(new Error("The file could not be read."));
    reader.readAsText(file);
  });
}

/** A row can be imported when it creates a party or changes one. */
export function importable(item: ImportPreviewItem): boolean {
  return item.action === "create" || (item.action === "update" && item.changes.length > 0);
}

const ACTION_LABEL: Record<ImportPreviewItem["action"], string> = {
  create: "New",
  update: "Update",
  duplicate: "Needs a decision",
  invalid: "Can't import",
};

const ACTION_ICON: Record<ImportPreviewItem["action"], IconName> = {
  create: "plus",
  update: "refresh",
  duplicate: "copy",
  invalid: "warning",
};

function describe(item: ImportPreviewItem): string {
  if (item.action === "update") {
    return item.changes.length === 0
      ? `Already up to date: ${item.matched_name ?? item.name}`
      : `Changes ${item.matched_name ?? item.name}: ${item.changes.join(", ")}`;
  }
  if (item.action === "create") return item.warnings.join(" ");
  return item.errors.join(" ");
}

function downloadTemplate() {
  const url = URL.createObjectURL(new Blob([templateCsv()], { type: "text/csv" }));
  const a = document.createElement("a");
  a.href = url;
  a.download = "parties-template.csv";
  a.click();
  URL.revokeObjectURL(url);
}

export function PartyImportDialog({
  kind,
  open,
  onOpenChange,
}: {
  kind: "CUSTOMER" | "VENDOR";
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const client = useQueryClient();
  const tenant = useActiveTenant();
  const [step, setStep] = useState<Step>({ name: "file" });
  const [error, setError] = useState<string | null>(null);
  const [skipped, setSkipped] = useState<Set<number>>(new Set());
  const attempt = useRef(newAttemptKey("party-import"));

  const preview = useMutation({
    mutationFn: async (file: File) => {
      const parsed = toImportRows(parseCsv(await readText(file)), kind);
      if (parsed.fatal) throw new Error(parsed.fatal);
      const result = await previewPartyImport(parsed.rows);
      return { rows: parsed.rows, preview: result, ignored: parsed.ignoredColumns };
    },
    onSuccess: (data) => {
      attempt.current = newAttemptKey("party-import");
      setSkipped(new Set());
      setStep({ name: "preview", ...data });
    },
    onError: (reason) =>
      setError(reason instanceof Error ? reason.message : "The file could not be read."),
  });

  const commit = useMutation({
    mutationFn: ({ rows, preview: p }: { rows: ImportRow[]; preview: ImportPreview }) => {
      const byRow = new Map(rows.map((r) => [r.row, r]));
      const chosen: ImportCommitRow[] = p.items
        .filter((item) => importable(item) && !skipped.has(item.row))
        .map((item) => ({
          ...(byRow.get(item.row) as ImportRow),
          row: item.row,
          action: item.action as "create" | "update",
          ...(item.party_id ? { party_id: item.party_id } : {}),
          ...(item.row_version != null ? { expected_version: item.row_version } : {}),
        }));
      return importParties(chosen, attempt.current);
    },
    onSuccess: async (result) => {
      await client.invalidateQueries({ queryKey: workspaceKeys.contacts(tenant) });
      setStep({ name: "done", result });
    },
    onError: (reason) =>
      setError(reason instanceof Error ? reason.message : "The import did not complete."),
  });

  const busy = preview.isPending || commit.isPending;
  const close = (next: boolean) => {
    if (busy) return;
    if (!next) {
      setStep({ name: "file" });
      setError(null);
    }
    onOpenChange(next);
  };

  const chosenCount =
    step.name === "preview"
      ? step.preview.items.filter((i) => importable(i) && !skipped.has(i.row)).length
      : 0;

  return (
    <Dialog open={open} onOpenChange={close}>
      {open ? (
        <DialogContent
          size="lg"
          title="Import from a CSV file"
          footer={
            step.name === "done" ? (
              <Button variant="primary" onClick={() => close(false)}>
                Done
              </Button>
            ) : (
              <>
                {step.name === "preview" ? (
                  <Button
                    variant="secondary"
                    disabled={busy}
                    onClick={() => {
                      setError(null);
                      setStep({ name: "file" });
                    }}
                  >
                    Choose another file
                  </Button>
                ) : (
                  <DialogClose asChild>
                    <Button variant="secondary" disabled={busy}>
                      Cancel
                    </Button>
                  </DialogClose>
                )}
                {step.name === "preview" ? (
                  <Button
                    variant="primary"
                    disabled={busy || chosenCount === 0}
                    onClick={() => {
                      setError(null);
                      commit.mutate({ rows: step.rows, preview: step.preview });
                    }}
                  >
                    {commit.isPending
                      ? "Importing…"
                      : `Import ${chosenCount} ${chosenCount === 1 ? "record" : "records"}`}
                  </Button>
                ) : null}
              </>
            )
          }
        >
          {step.name === "file" ? (
            <div className="flex flex-col gap-4">
              <label className="flex flex-col gap-2 text-sm font-medium text-text">
                CSV file
                <input
                  type="file"
                  accept=".csv,text/csv"
                  disabled={busy}
                  className="text-base text-text"
                  onChange={(event) => {
                    const file = event.target.files?.[0];
                    if (!file) return;
                    setError(null);
                    preview.mutate(file);
                    event.target.value = "";
                  }}
                />
              </label>
              <div>
                <Button variant="ghost" size="compact" onClick={downloadTemplate}>
                  <Download aria-hidden="true" />
                  Download a template
                </Button>
              </div>
              {preview.isPending ? (
                <p role="status" className="m-0 text-sm text-text-2">
                  Checking…
                </p>
              ) : null}
            </div>
          ) : null}

          {step.name === "preview" ? (
            <div className="flex flex-col gap-3">
              <p role="status" className="m-0 text-sm text-text">
                <span className="tabular-nums">{step.preview.counts.create}</span> new,{" "}
                <span className="tabular-nums">{step.preview.counts.update}</span> to update,{" "}
                <span className="tabular-nums">{step.preview.counts.duplicate}</span> need a
                decision, <span className="tabular-nums">{step.preview.counts.invalid}</span> can't
                be imported.
              </p>
              {step.ignored.length > 0 ? (
                <p className="m-0 text-sm text-text-2">
                  Ignored columns: {step.ignored.join(", ")}.
                </p>
              ) : null}
              <ul
                aria-label="Rows in the file"
                className="m-0 flex max-h-dialog list-none flex-col overflow-y-auto p-0"
              >
                {step.preview.items.map((item) => {
                  const can = importable(item);
                  return (
                    <li
                      key={item.row}
                      className="flex min-h-11 items-start gap-3 border-b border-border py-3 last:border-b-0"
                    >
                      <input
                        type="checkbox"
                        className="mt-1 size-4 accent-accent"
                        aria-label={`Import row ${item.row}, ${item.name || "no name"}`}
                        disabled={!can || busy}
                        checked={can && !skipped.has(item.row)}
                        onChange={(e) =>
                          setSkipped((prev) => {
                            const next = new Set(prev);
                            if (e.target.checked) next.delete(item.row);
                            else next.add(item.row);
                            return next;
                          })
                        }
                      />
                      <IconChip
                        icon={ACTION_ICON[item.action]}
                        size="sm"
                        tone={item.action === "invalid" ? "danger" : "accent"}
                      />
                      <div className="flex min-w-0 flex-1 flex-col gap-1">
                        <div className="flex flex-wrap items-center gap-2">
                          <span className="text-sm font-medium text-text">
                            {item.name || "No name"}
                          </span>
                          <Badge tone={item.action === "invalid" ? "danger" : "neutral"}>
                            {ACTION_LABEL[item.action]}
                          </Badge>
                          <span className="text-xs text-text-3">Row {item.row}</span>
                        </div>
                        {describe(item) ? (
                          <span className="text-xs text-text-2">{describe(item)}</span>
                        ) : null}
                      </div>
                    </li>
                  );
                })}
              </ul>
            </div>
          ) : null}

          {step.name === "done" ? (
            <div className="flex items-start gap-3">
              <SuccessMark />
              <p role="status" className="m-0 text-base text-text">
                Imported <span className="tabular-nums">{step.result.created}</span> new and updated{" "}
                <span className="tabular-nums">{step.result.updated}</span>
                {step.result.unchanged > 0 ? (
                  <>
                    ; <span className="tabular-nums">{step.result.unchanged}</span> already up to
                    date
                  </>
                ) : null}
                .
              </p>
            </div>
          ) : null}
          {error ? <InlineError message={error} /> : null}
        </DialogContent>
      ) : null}
    </Dialog>
  );
}
