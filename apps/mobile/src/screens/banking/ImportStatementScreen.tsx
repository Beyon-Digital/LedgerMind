//! A statement file from the phone: say which column is which, see the lines the
//! server read, then import them. Nothing is imported before that.

import React, { useEffect, useRef, useState } from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { formatAmount } from "@finops/api-client";
import {
  Button,
  CardShell,
  DataCard,
  FormField,
  Kv,
  Notice,
  RecordTable,
  type RecordColumn,
} from "@finops/ui-native";

import { SearchPicker } from "../../components/search-picker";
import { ScreenShell } from "../../components/shell";
import { pickDocument, type PickedDocument } from "../../lib/documents";
import { usePrimaryBook } from "../../lib/finance";
import { stale, workspaceKeys } from "../../lib/query";
import { useBankSummaries } from "../../lib/standard-hooks";
import {
  DATE_FORMAT_OPTIONS,
  DELIMITER_OPTIONS,
  FORMAT_OPTIONS,
  MAX_COLUMN_CHANGES,
  balanceNotes,
  checkStatement,
  commitStatement,
  csvSetupProblem,
  defaultCsvSetup,
  detectDelimiter,
  firstLine,
  formatFromHead,
  formatFromName,
  columnValues,
  provenDateFormat,
  readCsvSetup,
  guessOfxVersion,
  importNotes,
  loadStagedRows,
  parseHeaders,
  readStatement,
  reviewCounts,
  rowStateText,
  takeStatement,
  type AmountStyle,
  type CsvColumns,
  type CsvSetup,
  type Delimiter,
  type ImportFormat,
  type StagedImport,
  type StagedRow,
  type StatementFile,
} from "../../lib/statement-file";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";

const SHOWN_ROWS = 25;

const lines = (n: number) => `${n} ${n === 1 ? "line" : "lines"}`;

const COLUMNS: RecordColumn<StagedRow>[] = [
  {
    id: "what",
    label: "Description",
    flex: 2,
    cell: (row) => row.description || row.payee || row.reference || "—",
  },
  {
    id: "date",
    label: "Date",
    cell: (row) => (row.booking_date ? shortDate(row.booking_date) : "—"),
  },
  { id: "result", label: "Result", cell: rowStateText },
  {
    id: "amount",
    label: "Amount",
    numeric: true,
    cell: (row) =>
      row.amount
        ? `${formatAmount(row.amount, row.currency)} ${row.direction === "DEBIT" ? "out" : "in"}`
        : "—",
  },
];

function ColumnPickers({
  csv,
  headers,
  onChange,
}: {
  csv: CsvSetup;
  headers: readonly string[];
  onChange: (patch: Partial<CsvSetup>) => void;
}): React.JSX.Element {
  const names = headers.map((name) => ({ value: name, label: name }));
  const column = (key: keyof CsvColumns, label: string, needed = false) => (
    <FormField label={label}>
      <SearchPicker
        label={label}
        placeholder={needed ? "Choose a column" : "None"}
        clearLabel={needed ? undefined : "None"}
        value={csv.columns[key]}
        options={names}
        onChange={(value) =>
          onChange({ columns: { ...csv.columns, [key]: value } })
        }
      />
    </FormField>
  );
  return (
    <>
      {column("date", "Date column", true)}
      <FormField label="Dates look like">
        <SearchPicker
          label="Dates look like"
          placeholder="Choose"
          value={csv.dateFormat}
          options={[...DATE_FORMAT_OPTIONS]}
          onChange={(dateFormat) => onChange({ dateFormat })}
        />
      </FormField>
      <FormField label="Amounts are in">
        <SearchPicker
          label="Amounts are in"
          placeholder="Choose"
          value={csv.amountStyle}
          options={[
            {
              value: "SIGNED",
              label: "One column",
              subtitle: "Negative is money out",
            },
            { value: "SPLIT", label: "Debit and credit columns" },
          ]}
          onChange={(value) => onChange({ amountStyle: value as AmountStyle })}
        />
      </FormField>
      {csv.amountStyle === "SIGNED" ? (
        column("amount", "Amount column", true)
      ) : (
        <>
          {column("debit", "Debit column", true)}
          {column("credit", "Credit column", true)}
        </>
      )}
      {column("description", "Description column")}
      {column("reference", "Reference column")}
      {column("payee", "Payee column")}
      {column("currency", "Currency column")}
    </>
  );
}

export function ImportStatementScreen(): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const book = usePrimaryBook();
  const banks = useBankSummaries();
  const open = (banks.data ?? []).filter((bank) => bank.status === "ACTIVE");

  const [file, setFile] = useState<StatementFile | null>(null);
  const [bankId, setBankId] = useState("");
  const [format, setFormat] = useState<ImportFormat>("CSV");
  const [ofxVersion, setOfxVersion] = useState<1 | 2>(1);
  const [csv, setCsv] = useState<CsvSetup>(defaultCsvSetup);
  const [staged, setStaged] = useState<StagedImport | null>(null);
  const [onlySkipped, setOnlySkipped] = useState(false);
  // The server keeps a file it has seen as it first came in, so each check after
  // a change sends one more blank line at the end.
  const [checks, setChecks] = useState(0);
  const sentAs = useRef<string | null>(null);

  const bank =
    open.find((entry) => entry.bank_account_id === bankId) ??
    (open.length === 1 ? open[0] : undefined);
  const headers = file ? parseHeaders(firstLine(file.head), csv.delimiter) : [];

  const load = useMutation({
    mutationFn: async (picked: PickedDocument | null) => {
      const chosen = picked ?? (await pickDocument());
      return chosen ? readStatement(chosen) : null;
    },
    onSuccess: (next) => {
      if (!next) return;
      setFile(next);
      setStaged(null);
      setChecks(0);
      sentAs.current = null;
      check.reset();
      commit.reset();
      setFormat(
        formatFromHead(next.head) ?? formatFromName(next.name) ?? "CSV",
      );
      setOfxVersion(guessOfxVersion(next.head));
      const delimiter = detectDelimiter(firstLine(next.head));
      setCsv({
        ...defaultCsvSetup(),
        delimiter,
        ...readCsvSetup(next.head, delimiter),
      });
    },
  });
  // The file picked on the Banking screen, once.
  const started = useRef(false);
  const { mutate: start } = load;
  useEffect(() => {
    if (started.current) return;
    started.current = true;
    const picked = takeStatement();
    if (picked) start(picked);
  }, [start]);

  const check = useMutation({
    mutationFn: () => {
      const as = `${format}:${ofxVersion}`;
      const moved = sentAs.current !== null && sentAs.current !== as;
      sentAs.current = as;
      const extraNewlines = moved ? checks + 1 : checks;
      setChecks(extraNewlines);
      return checkStatement({
        file: file!,
        bankAccountId: bank!.bank_account_id,
        currency: bank!.currency,
        format,
        ofxVersion,
        csv,
        bookId: book.data ?? null,
        extraNewlines,
      });
    },
    onSuccess: (result) => {
      setChecks((n) => n + 1);
      sentAs.current = null;
      setOnlySkipped(false);
      setStaged(result);
    },
  });
  const commit = useMutation({
    meta: { success: "Statement imported" },
    mutationFn: () => commitStatement(staged!.importId),
    onSuccess: () =>
      client.invalidateQueries({ queryKey: workspaceKeys.banking(tenant) }),
  });

  const importId = staged?.importId ?? "";
  const review = useQuery({
    queryKey: [...workspaceKeys.banking(tenant), "staged-rows", importId],
    staleTime: stale.accounts,
    enabled: importId !== "",
    queryFn: ({ signal }) => loadStagedRows(importId, { signal }),
  });
  // These two carry the bank's own balances, which the server adds up against.
  const hasBalances = format === "MT940" || format === "CAMT053";
  const notes = useQuery({
    queryKey: [...workspaceKeys.banking(tenant), "import-notes", importId],
    staleTime: stale.accounts,
    enabled: importId !== "" && hasBalances,
    queryFn: ({ signal }) => importNotes(importId, { signal }),
  });

  const problem =
    format !== "CSV"
      ? null
      : headers.length === 0
        ? "No column names were found on the first line. Try another separator."
        : csvSetupProblem(csv);
  const counts = review.data ? reviewCounts(review.data, staged) : null;
  const skipped = (counts?.malformed ?? 0) + (counts?.duplicate ?? 0);
  const rows = (review.data?.rows ?? []).filter(
    (row) => !onlySkipped || row.status !== "PARSED",
  );
  const changesLeft = checks - 1 < MAX_COLUMN_CHANGES;

  return (
    <ScreenShell
      route="/banking"
      title="Import statement"
      headerActions={
        file && !commit.data
          ? [
              {
                icon: "file",
                label: "Choose another file",
                onPress: () => load.mutate(null),
              },
            ]
          : []
      }
    >
      {load.error ? (
        <Notice tone="danger">{queryError(load.error)}</Notice>
      ) : null}
      {commit.data ? (
        <CardShell
          icon="check"
          title={
            commit.data.committed === null
              ? "Statement imported"
              : `${lines(commit.data.committed)} imported`
          }
          subtitle={file?.name}
        >
          {commit.data.deduplicated ? (
            <Kv
              label="Already imported, skipped"
              value={String(commit.data.deduplicated)}
            />
          ) : null}
          {commit.data.malformed ? (
            <Kv
              label="Unreadable, skipped"
              value={String(commit.data.malformed)}
            />
          ) : null}
          <Button
            block
            onPress={() =>
              router.replace(
                `/banking/review?bank_account_id=${bank?.bank_account_id ?? ""}` as never,
              )
            }
          >
            Review the lines
          </Button>
        </CardShell>
      ) : !file ? (
        <Button
          block
          icon="file"
          loading={load.isPending}
          onPress={() => load.mutate(null)}
        >
          Choose a file
        </Button>
      ) : staged ? (
        <>
          {hasBalances
            ? (notes.isError
                ? [
                    {
                      tone: "neutral",
                      text: "The closing balance could not be checked.",
                    },
                  ]
                : balanceNotes(notes.data ?? [], bank?.currency ?? "")
              ).map((note) => (
                <Notice
                  key={note.text}
                  tone={note.tone === "warning" ? "warning" : "info"}
                >
                  {note.text}
                </Notice>
              ))
            : null}
          <DataCard
            icon="bank"
            title={file.name}
            loading={review.isPending}
            error={review.error ? { message: queryError(review.error) } : null}
            onRetry={() => void review.refetch()}
            empty={{ title: "No lines in this file" }}
          >
            {(review.data?.rows.length ?? 0) > 0 && counts
              ? [
                  <View key="counts">
                    <Kv label="Ready to import" value={String(counts.parsed)} />
                    {counts.malformed > 0 ? (
                      <Kv
                        label="Unreadable, skipped"
                        value={String(counts.malformed)}
                      />
                    ) : null}
                    {counts.duplicate > 0 ? (
                      <Kv
                        label="Already imported, skipped"
                        value={String(counts.duplicate)}
                      />
                    ) : null}
                  </View>,
                  <RecordTable
                    key="rows"
                    accessibilityLabel="Statement lines"
                    columns={COLUMNS}
                    rows={rows.slice(0, SHOWN_ROWS)}
                    rowId={(row) => String(row.row_index)}
                  />,
                ]
              : []}
          </DataCard>
          {skipped > 0 ? (
            <Button
              variant="ghost"
              onPress={() => setOnlySkipped((only) => !only)}
            >
              {onlySkipped ? "Show every line" : "Show only skipped lines"}
            </Button>
          ) : null}
          {commit.error ? (
            <Notice tone="danger">{queryError(commit.error)}</Notice>
          ) : null}
          <Button
            block
            loading={commit.isPending}
            disabled={!counts || counts.parsed === 0}
            onPress={() => commit.mutate()}
          >
            {counts ? `Import ${lines(counts.parsed)}` : "Import"}
          </Button>
          {changesLeft ? (
            <Button
              variant="secondary"
              block
              disabled={commit.isPending}
              onPress={() => {
                commit.reset();
                setStaged(null);
              }}
            >
              {format === "CSV" ? "Change columns" : "Back"}
            </Button>
          ) : null}
        </>
      ) : (
        <>
          <CardShell icon="bank" title={file.name}>
            {banks.error ? (
              <Notice tone="danger">{queryError(banks.error)}</Notice>
            ) : null}
            {open.length === 1 && bank ? (
              <Kv label="Bank account" value={bank.display_name} />
            ) : (
              <FormField label="Bank account">
                <SearchPicker
                  label="Bank account"
                  placeholder="Choose an account"
                  value={bankId}
                  options={open.map((entry) => ({
                    value: entry.bank_account_id,
                    label: entry.display_name,
                    subtitle: entry.currency,
                  }))}
                  onChange={setBankId}
                />
              </FormField>
            )}
            <FormField label="File type">
              <SearchPicker
                label="File type"
                placeholder="Choose"
                value={format}
                options={[...FORMAT_OPTIONS]}
                onChange={(value) => setFormat(value as ImportFormat)}
              />
            </FormField>
            {format === "OFX" || format === "QFX" ? (
              <FormField label="OFX version">
                <SearchPicker
                  label="OFX version"
                  placeholder="Choose"
                  value={String(ofxVersion)}
                  options={[
                    { value: "1", label: "OFX 1 (SGML)" },
                    { value: "2", label: "OFX 2 (XML)" },
                  ]}
                  onChange={(value) => setOfxVersion(value === "2" ? 2 : 1)}
                />
              </FormField>
            ) : null}
            {format === "CSV" ? (
              <FormField label="Separator">
                <SearchPicker
                  label="Separator"
                  placeholder="Choose"
                  value={csv.delimiter}
                  options={[...DELIMITER_OPTIONS]}
                  onChange={(value) => {
                    const delimiter = value as Delimiter;
                    setCsv((now) => ({
                      ...now,
                      delimiter,
                      ...readCsvSetup(file.head, delimiter),
                    }));
                  }}
                />
              </FormField>
            ) : null}
          </CardShell>
          {format === "CSV" && headers.length > 0 ? (
            <CardShell icon="filter" title="Columns">
              <ColumnPickers
                csv={csv}
                headers={headers}
                onChange={(patch) =>
                  setCsv((now) => ({
                    ...now,
                    // Another date column may be written another way.
                    ...(patch.columns && patch.columns.date !== now.columns.date
                      ? {
                          dateFormat: provenDateFormat(
                            columnValues(
                              file.head,
                              now.delimiter,
                              patch.columns.date,
                            ),
                          ),
                        }
                      : {}),
                    ...patch,
                  }))
                }
              />
            </CardShell>
          ) : null}
          {problem ? <Notice tone="warning">{problem}</Notice> : null}
          {check.error ? (
            <Notice tone="danger">{queryError(check.error)}</Notice>
          ) : null}
          <Button
            block
            loading={check.isPending}
            disabled={!bank || problem !== null}
            onPress={() => check.mutate()}
          >
            Check file
          </Button>
        </>
      )}
    </ScreenShell>
  );
}
