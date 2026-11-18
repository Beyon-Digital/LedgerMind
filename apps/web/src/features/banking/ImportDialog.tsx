//! Statement import dialog: choose the account and file, map CSV columns,
//! check what the parse produced, then commit. Nothing reaches the ledger
//! until the person presses "Commit N lines".

import { useMemo, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  InlineError,
  Select,
  Skeleton,
  type SelectOption,
} from "@finops/ui/primitives";

import { displayMoney, usePrimaryBook } from "../../lib/finance";
import { workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { suiteKeys, type BankAccount } from "../suite/api";
import {
  DATE_FORMAT_OPTIONS,
  DELIMITER_OPTIONS,
  FORMAT_OPTIONS,
  commitImport,
  csvSetupProblem,
  defaultCsvSetup,
  detectDelimiter,
  firstLine,
  formatFromName,
  guessColumns,
  guessOfxVersion,
  MAX_COLUMN_CHANGES,
  loadStagedRows,
  parseHeaders,
  readHead,
  reviewCounts,
  rowStateText,
  stageAndParse,
  stagePath,
  type AmountStyle,
  type CommitSummary,
  type CsvColumns,
  type CsvSetup,
  type Delimiter,
  type ImportFormat,
  type StagedImport,
  type StagedRow,
} from "./bankingImport";

const NONE = "__none";
const SHOWN_ROWS = 25;

const AMOUNT_STYLE_OPTIONS: readonly SelectOption[] = [
  { value: "SIGNED", label: "One amount column, negative means money out" },
  { value: "SPLIT", label: "Separate debit and credit columns" },
];

const OFX_VERSION_OPTIONS: readonly SelectOption[] = [
  { value: "1", label: "OFX 1.x (SGML)" },
  { value: "2", label: "OFX 2.x (XML)" },
];

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} bytes`;
  if (bytes < 1024 * 1024) return `${Math.max(1, Math.round(bytes / 1024))} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function plural(n: number, one: string, many: string): string {
  return `${n.toLocaleString("en-US")} ${n === 1 ? one : many}`;
}

type Step = "setup" | "review" | "done";

export function ImportDialog({
  open,
  onOpenChange,
  accounts,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  accounts: readonly BankAccount[];
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const queryClient = useQueryClient();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const inputRef = useRef<HTMLInputElement>(null);

  const [step, setStep] = useState<Step>("setup");
  const [accountId, setAccountId] = useState("");
  const [file, setFile] = useState<File | null>(null);
  const [format, setFormat] = useState<ImportFormat>("CSV");
  const [ofxVersion, setOfxVersion] = useState<1 | 2>(1);
  const [headText, setHeadText] = useState("");
  const [csv, setCsv] = useState<CsvSetup>(defaultCsvSetup);
  const [readError, setReadError] = useState<string | null>(null);
  const [staged, setStaged] = useState<StagedImport | null>(null);
  const [committed, setCommitted] = useState<CommitSummary | null>(null);
  const [onlyProblems, setOnlyProblems] = useState(false);
  // Successful checks of the current file. Each re-check after a column change
  // appends one more trailing newline so the server sees a new import.
  const [attempt, setAttempt] = useState(0);

  const account = accounts.find((a) => a.bank_account_id === accountId) ?? accounts[0] ?? null;
  const effectiveAccountId = account?.bank_account_id ?? "";
  const headers = useMemo(
    () => parseHeaders(firstLine(headText), csv.delimiter),
    [headText, csv.delimiter],
  );

  const reset = () => {
    setStep("setup");
    setAccountId("");
    setFile(null);
    setFormat("CSV");
    setOfxVersion(1);
    setHeadText("");
    setCsv(defaultCsvSetup());
    setReadError(null);
    setStaged(null);
    setCommitted(null);
    setOnlyProblems(false);
    setAttempt(0);
    check.reset();
    commit.reset();
  };

  const check = useMutation({
    mutationFn: () => {
      if (!file || !account) throw new Error("Choose a bank account and a file first.");
      return stageAndParse({
        file,
        bankAccountId: account.bank_account_id,
        currency: account.currency,
        format,
        ofxVersion,
        csv,
        bookId,
        extraNewlines: attempt,
      });
    },
    onSuccess: (result) => {
      setAttempt((n) => n + 1);
      setStaged(result);
      setOnlyProblems(false);
      setStep("review");
    },
  });

  const commit = useMutation({
    mutationFn: () => {
      if (!staged) throw new Error("Check the file first.");
      return commitImport(staged.importId);
    },
    onSuccess: async (summary) => {
      setCommitted(summary);
      setStep("done");
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: workspaceKeys.banking() }),
        queryClient.invalidateQueries({ queryKey: suiteKeys.bankAccounts() }),
        queryClient.invalidateQueries({ queryKey: workspaceKeys.mediaStats(tenant) }),
      ]);
    },
  });

  const review = useQuery({
    queryKey: [...workspaceKeys.banking(), "staged-rows", staged?.importId ?? ""],
    queryFn: ({ signal }) => loadStagedRows(staged?.importId ?? "", { signal }),
    enabled: step === "review" && !!staged,
    staleTime: 0,
  });

  const pickFile = async (picked: File | undefined) => {
    if (!picked) return;
    setReadError(null);
    check.reset();
    const same =
      file &&
      file.name === picked.name &&
      file.size === picked.size &&
      file.lastModified === picked.lastModified;
    if (!same) setAttempt(0);
    setFile(picked);
    try {
      const text = await readHead(picked);
      setHeadText(text);
      const fmt = formatFromName(picked.name) ?? format;
      setFormat(fmt);
      setOfxVersion(guessOfxVersion(text));
      const delimiter = detectDelimiter(firstLine(text));
      setCsv((prev) => ({
        ...prev,
        delimiter,
        ...guessColumns(parseHeaders(firstLine(text), delimiter)),
      }));
    } catch (reason) {
      setReadError(reason instanceof Error ? reason.message : "That file could not be read.");
    }
  };

  const changeDelimiter = (delimiter: Delimiter) => {
    setCsv((prev) => ({
      ...prev,
      delimiter,
      ...guessColumns(parseHeaders(firstLine(headText), delimiter)),
    }));
  };

  const setColumn = (key: keyof CsvColumns, value: string) =>
    setCsv((prev) => ({ ...prev, columns: { ...prev.columns, [key]: value } }));

  const busy = check.isPending || commit.isPending;
  const tooLarge = file ? stagePath(file.size) === "too_large" : false;
  const csvProblem = format === "CSV" ? csvSetupProblem(csv) : null;
  const canCheck = !!file && !!account && !tooLarge && !csvProblem && !busy;

  const columnChanges = Math.max(0, attempt - 1);
  const canChangeColumns = columnChanges < MAX_COLUMN_CHANGES;
  const counts = review.data ? reviewCounts(review.data, staged) : null;
  const toCommit = counts?.parsed ?? 0;

  const close = (next: boolean) => {
    if (busy) return;
    if (!next) reset();
    onOpenChange(next);
  };

  const accountOptions: SelectOption[] = accounts.map((a) => ({
    value: a.bank_account_id,
    label: `${a.display_name} · ${a.currency}`,
  }));
  const columnOptions: SelectOption[] = headers.map((h) => ({ value: h, label: h }));
  const optionalOptions: SelectOption[] = [{ value: NONE, label: "None" }, ...columnOptions];

  const title =
    step === "setup"
      ? "Import a statement"
      : step === "review"
        ? "Check the lines"
        : "Statement imported";
  const description =
    step === "setup"
      ? "Nothing reaches your books until you have checked the lines and committed them."
      : step === "review"
        ? file?.name
        : undefined;

  const footer =
    step === "setup" ? (
      <>
        <DialogClose asChild>
          <Button disabled={busy}>Cancel</Button>
        </DialogClose>
        <Button variant="primary" disabled={!canCheck} onClick={() => check.mutate()}>
          {check.isPending ? "Checking…" : "Check file"}
        </Button>
      </>
    ) : step === "review" ? (
      <>
        <Button
          disabled={busy}
          onClick={() => {
            commit.reset();
            check.reset();
            if (format === "CSV" && !canChangeColumns) {
              // Out of column changes for this file: pick a file again.
              setFile(null);
              setHeadText("");
              setAttempt(0);
            }
            setStep("setup");
          }}
        >
          {format !== "CSV"
            ? "Start over"
            : canChangeColumns
              ? "Change columns"
              : "Choose a different file"}
        </Button>
        <Button
          variant="primary"
          disabled={busy || review.isPending || toCommit === 0}
          onClick={() => commit.mutate()}
        >
          {commit.isPending ? "Committing…" : `Commit ${plural(toCommit, "line", "lines")}`}
        </Button>
      </>
    ) : (
      <DialogClose asChild>
        <Button variant="primary">Done</Button>
      </DialogClose>
    );

  return (
    <Dialog open={open} onOpenChange={close}>
      <DialogContent title={title} description={description} size="lg" footer={footer}>
        {step === "setup" ? (
          <div className="flex flex-col gap-4">
            <Field label="Bank account" required>
              {(c) => (
                <Select
                  {...c}
                  value={effectiveAccountId}
                  onValueChange={setAccountId}
                  options={accountOptions}
                  placeholder="Choose an account"
                />
              )}
            </Field>
            <Field label="Statement file" help="Files up to 4 MB" required>
              {(c) => (
                <div className="flex flex-wrap items-center gap-3">
                  <input
                    ref={inputRef}
                    id={c.id}
                    type="file"
                    hidden
                    accept=".csv,.tsv,.txt,.ofx,.qfx"
                    aria-describedby={c["aria-describedby"]}
                    onChange={(event) => void pickFile(event.target.files?.[0])}
                  />
                  <Button disabled={busy} onClick={() => inputRef.current?.click()}>
                    {file ? "Choose a different file" : "Choose file"}
                  </Button>
                  {file ? (
                    <span className="min-w-0 truncate text-sm text-text-2">
                      {file.name} · {formatBytes(file.size)}
                    </span>
                  ) : null}
                </div>
              )}
            </Field>
            {tooLarge ? (
              <InlineError message="That file is over 4 MB. Split it by date range and import each part." />
            ) : null}
            {readError ? <InlineError message={readError} /> : null}
            <Field label="Import format">
              {(c) => (
                <Select
                  {...c}
                  value={format}
                  onValueChange={(v) => setFormat(v as ImportFormat)}
                  options={FORMAT_OPTIONS}
                />
              )}
            </Field>
            {format !== "CSV" ? (
              <Field label="OFX version" help="Declared by you, never guessed from the file.">
                {(c) => (
                  <Select
                    {...c}
                    value={String(ofxVersion)}
                    onValueChange={(v) => setOfxVersion(v === "2" ? 2 : 1)}
                    options={OFX_VERSION_OPTIONS}
                  />
                )}
              </Field>
            ) : file && headers.length > 0 ? (
              <CsvMapping
                csv={csv}
                headers={columnOptions}
                optional={optionalOptions}
                onDelimiter={changeDelimiter}
                onDateFormat={(dateFormat) => setCsv((p) => ({ ...p, dateFormat }))}
                onAmountStyle={(amountStyle) => setCsv((p) => ({ ...p, amountStyle }))}
                onColumn={setColumn}
                problem={csvProblem}
              />
            ) : file && !readError ? (
              <InlineError message="No column names were found on the first line. Check the delimiter, or add a header row to the file." />
            ) : null}
            {check.isError ? (
              <InlineError
                message={
                  check.error instanceof Error
                    ? check.error.message
                    : "The file could not be checked. Nothing was imported."
                }
                action={
                  <Button size="compact" onClick={() => check.mutate()}>
                    Try again
                  </Button>
                }
              />
            ) : null}
          </div>
        ) : null}

        {step === "review" ? (
          <ReviewStep
            loading={review.isPending}
            error={review.isError ? review.error.message : null}
            onRetry={() => void review.refetch()}
            rows={review.data?.rows ?? []}
            truncated={review.data?.truncated ?? false}
            counts={counts}
            onlyProblems={onlyProblems}
            onToggleProblems={() => setOnlyProblems((v) => !v)}
            commitError={commit.isError ? commit.error.message : null}
            csv={format === "CSV"}
            discarded={format === "CSV" && columnChanges > 0}
            limitReached={format === "CSV" && !canChangeColumns}
          />
        ) : null}

        {step === "done" ? (
          <div className="flex flex-col gap-2 text-sm text-text">
            <p>
              {committed?.committed != null
                ? `${plural(committed.committed, "line was", "lines were")} committed from ${file?.name ?? "the file"}.`
                : `The lines from ${file?.name ?? "the file"} were committed.`}
            </p>
            {committed?.deduplicated ? (
              <p className="text-text-2">
                {plural(committed.deduplicated, "line was", "lines were")} already imported and
                skipped.
              </p>
            ) : null}
            {committed?.malformed ? (
              <p className="text-text-2">
                {plural(committed.malformed, "row was", "rows were")} unreadable and skipped.
              </p>
            ) : null}
            <p className="text-text-2">Open a matching session to reconcile them.</p>
          </div>
        ) : null}
      </DialogContent>
    </Dialog>
  );
}

function CsvMapping({
  csv,
  headers,
  optional,
  onDelimiter,
  onDateFormat,
  onAmountStyle,
  onColumn,
  problem,
}: {
  csv: CsvSetup;
  headers: SelectOption[];
  optional: SelectOption[];
  onDelimiter: (d: Delimiter) => void;
  onDateFormat: (f: string) => void;
  onAmountStyle: (s: AmountStyle) => void;
  onColumn: (key: keyof CsvColumns, value: string) => void;
  problem: string | null;
}) {
  const required = (key: keyof CsvColumns) => ({
    value: csv.columns[key],
    onValueChange: (v: string) => onColumn(key, v),
    options: headers,
    placeholder: "Choose a column",
  });
  const optionalCol = (key: keyof CsvColumns) => ({
    value: csv.columns[key] || NONE,
    onValueChange: (v: string) => onColumn(key, v === NONE ? "" : v),
    options: optional,
  });
  return (
    <fieldset className="flex flex-col gap-4 border-t border-border pt-4">
      <legend className="sr-only">CSV columns</legend>
      <p className="text-sm text-text-2">Tell us which column holds what.</p>
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
        <Field label="Delimiter">
          {(c) => (
            <Select
              {...c}
              value={csv.delimiter}
              onValueChange={(v) => onDelimiter(v as Delimiter)}
              options={DELIMITER_OPTIONS.map((o) => ({
                value: o.value,
                label: o.label,
              }))}
            />
          )}
        </Field>
        <Field label="Date format">
          {(c) => (
            <Select
              {...c}
              value={csv.dateFormat}
              onValueChange={onDateFormat}
              options={DATE_FORMAT_OPTIONS}
            />
          )}
        </Field>
        <Field label="Which column is the date?" required>
          {(c) => <Select {...c} {...required("date")} />}
        </Field>
        <Field label="How are amounts shown?">
          {(c) => (
            <Select
              {...c}
              value={csv.amountStyle}
              onValueChange={(v) => onAmountStyle(v as AmountStyle)}
              options={AMOUNT_STYLE_OPTIONS}
            />
          )}
        </Field>
        {csv.amountStyle === "SIGNED" ? (
          <Field label="Which column is the amount?" required>
            {(c) => <Select {...c} {...required("amount")} />}
          </Field>
        ) : (
          <>
            <Field label="Which column is the debit?" required>
              {(c) => <Select {...c} {...required("debit")} />}
            </Field>
            <Field label="Which column is the credit?" required>
              {(c) => <Select {...c} {...required("credit")} />}
            </Field>
          </>
        )}
        <Field label="Which column is the description?">
          {(c) => <Select {...c} {...optionalCol("description")} />}
        </Field>
        <Field label="Which column is the reference?">
          {(c) => <Select {...c} {...optionalCol("reference")} />}
        </Field>
        <Field label="Which column is the payee?">
          {(c) => <Select {...c} {...optionalCol("payee")} />}
        </Field>
        <Field
          label="Which column is the currency?"
          help="Optional. Otherwise the account currency."
        >
          {(c) => <Select {...c} {...optionalCol("currency")} />}
        </Field>
      </div>
      {problem ? <p className="text-sm text-text-2">{problem}</p> : null}
    </fieldset>
  );
}

function directionText(direction: string | null): string {
  if (direction === "DEBIT") return "Money out";
  if (direction === "CREDIT") return "Money in";
  return "";
}

function ReviewStep({
  loading,
  error,
  onRetry,
  rows,
  truncated,
  counts,
  onlyProblems,
  onToggleProblems,
  commitError,
  csv,
  discarded,
  limitReached,
}: {
  loading: boolean;
  error: string | null;
  onRetry: () => void;
  rows: StagedRow[];
  truncated: boolean;
  counts: { parsed: number; malformed: number; duplicate: number } | null;
  onlyProblems: boolean;
  onToggleProblems: () => void;
  commitError: string | null;
  csv: boolean;
  discarded: boolean;
  limitReached: boolean;
}) {
  if (loading) {
    return (
      <div className="flex flex-col gap-2" role="status" aria-label="Loading the lines">
        <Skeleton className="h-10" />
        <Skeleton className="h-10" />
        <Skeleton className="h-10" />
      </div>
    );
  }
  if (error) {
    return (
      <InlineError
        message={error}
        action={
          <Button size="compact" onClick={onRetry}>
            Try again
          </Button>
        }
      />
    );
  }
  const problems = (counts?.malformed ?? 0) + (counts?.duplicate ?? 0);
  const filtered = onlyProblems ? rows.filter((r) => r.status !== "PARSED") : rows;
  const shown = filtered.slice(0, SHOWN_ROWS);
  const hint = csv
    ? "Choose Change columns and check the column choices."
    : "Start over and check the file.";
  return (
    <div className="flex flex-col gap-4">
      {discarded ? (
        <p className="text-sm text-text-2">
          Your earlier check was discarded. Only these lines can be committed.
        </p>
      ) : null}
      {limitReached ? (
        <p className="text-sm text-text-2">
          You have changed the columns {MAX_COLUMN_CHANGES} times for this file. Choose a different
          file to keep going.
        </p>
      ) : null}
      <dl className="grid grid-cols-3 gap-3">
        <div>
          <dt className="text-xs text-text-3">Ready to commit</dt>
          <dd className="text-lg font-medium tabular-nums text-text">{counts?.parsed ?? 0}</dd>
        </div>
        <div>
          <dt className="text-xs text-text-3">Unreadable, skipped</dt>
          <dd className="text-lg font-medium tabular-nums text-text">{counts?.malformed ?? 0}</dd>
        </div>
        <div>
          <dt className="text-xs text-text-3">Already imported, skipped</dt>
          <dd className="text-lg font-medium tabular-nums text-text">{counts?.duplicate ?? 0}</dd>
        </div>
      </dl>
      {rows.length === 0 ? (
        <p className="text-sm text-text-2">The file produced no lines. {hint}</p>
      ) : (
        <>
          {counts && counts.parsed === 0 ? (
            <p className="text-sm text-text-2">Nothing is ready to commit. {hint}</p>
          ) : null}
          <div className="overflow-x-auto">
            <table className="w-full border-collapse text-sm">
              <caption className="sr-only">First lines of the statement</caption>
              <thead>
                <tr className="border-b border-border text-left text-xs font-medium text-text-3">
                  <th scope="col" className="py-2 pr-3 font-medium">
                    Row
                  </th>
                  <th scope="col" className="py-2 pr-3 font-medium">
                    Date
                  </th>
                  <th scope="col" className="py-2 pr-3 font-medium">
                    Description
                  </th>
                  <th scope="col" className="py-2 pr-3 text-right font-medium">
                    Amount
                  </th>
                  <th scope="col" className="py-2 font-medium">
                    Result
                  </th>
                </tr>
              </thead>
              <tbody>
                {shown.map((row) => (
                  <tr key={row.row_index} className="min-h-10 border-b border-border align-top">
                    <td className="py-2 pr-3 tabular-nums text-text-2">{row.row_index + 1}</td>
                    <td className="py-2 pr-3 tabular-nums text-text">{row.booking_date ?? "—"}</td>
                    <td className="break-words py-2 pr-3 text-text">
                      {row.description || row.payee || row.reference || "—"}
                    </td>
                    <td className="py-2 pr-3 text-right tabular-nums text-text">
                      {row.amount ? displayMoney(row.amount) : "—"}
                      {row.currency ? ` ${row.currency}` : ""}
                      {directionText(row.direction) ? (
                        <span className="block text-xs text-text-3">
                          {directionText(row.direction)}
                        </span>
                      ) : null}
                    </td>
                    <td
                      className={
                        row.status === "PARSED" ? "py-2 text-text-2" : "py-2 font-medium text-text"
                      }
                    >
                      {rowStateText(row)}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-text-3">
            <span>
              {filtered.length > SHOWN_ROWS
                ? `Showing the first ${SHOWN_ROWS} of ${filtered.length.toLocaleString("en-US")} rows.`
                : `Showing ${plural(shown.length, "row", "rows")}.`}
              {truncated
                ? " Counts cover the whole file; the list stops at the first 2,000 rows."
                : ""}
            </span>
            {problems > 0 ? (
              <Button size="compact" variant="ghost" onClick={onToggleProblems}>
                {onlyProblems ? "Show all rows" : "Show only skipped rows"}
              </Button>
            ) : null}
          </div>
        </>
      )}
      {commitError ? (
        <InlineError message={`${commitError} Nothing was committed, so you can try again.`} />
      ) : null}
    </div>
  );
}
