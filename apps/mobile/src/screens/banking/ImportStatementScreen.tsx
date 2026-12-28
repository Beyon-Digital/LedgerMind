//! A statement file from the phone: the account, the file, what the file does not
//! say about itself, the lines the server read, then the import. Nothing is
//! imported before those lines were seen.

import React, { useEffect, useRef, useState } from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { formatAmount } from "@finops/api-client";
import {
  Button,
  CardShell,
  DataCard,
  EmptyState,
  FormField,
  Kv,
  ListRow,
  NText,
  Notice,
  RecordTable,
  haptic,
  type RecordColumn,
} from "@finops/ui-native";

import { Disclosure } from "../../components/disclosure";
import { SearchPicker } from "../../components/search-picker";
import { ScreenShell } from "../../components/shell";
import { RowsSkeleton } from "../../components/skeletons";
import { Choices, Wizard, type WizardStep } from "../../components/wizard";
import { answered } from "../../lib/attempt-key";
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
  type ImportFormat,
  type StagedImport,
  type StagedRow,
  type StatementFile,
} from "../../lib/statement-file";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { OpenAccountSheet } from "./OpenAccountSheet";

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

type StepKey = "account" | "file" | "read" | "check";

/** A few to see at once; more are searched. */
const A_FEW = 7;

/** Everything that can be said about how a file is read. */
type Field =
  | "format"
  | "ofxVersion"
  | "delimiter"
  | "dateFormat"
  | "amountStyle"
  | keyof CsvColumns;

const COLUMN_WORDS: Record<keyof CsvColumns, string> = {
  date: "Date column",
  amount: "Amount column",
  debit: "Debit column",
  credit: "Credit column",
  description: "Description column",
  reference: "Reference column",
  payee: "Payee column",
  currency: "Currency column",
};
const isColumn = (field: Field): field is keyof CsvColumns =>
  field in COLUMN_WORDS;
const amountColumns = (style: AmountStyle): Field[] =>
  style === "SIGNED" ? ["amount"] : ["debit", "credit"];

/** The fields a file of this kind has, the most telling first. */
function fieldsOf(
  format: ImportFormat,
  csv: CsvSetup,
  headers: readonly string[],
): Field[] {
  if (format !== "CSV")
    return format === "OFX" || format === "QFX"
      ? ["format", "ofxVersion"]
      : ["format"];
  // No column has a name until the separator is right.
  if (headers.length === 0) return ["delimiter", "format"];
  return [
    "date",
    "dateFormat",
    "amountStyle",
    ...amountColumns(csv.amountStyle),
    "description",
    "reference",
    "payee",
    "currency",
    "delimiter",
    "format",
  ];
}

/** What the file did not say, so a person has to. */
function unsaid(
  format: ImportFormat,
  csv: CsvSetup,
  headers: readonly string[],
): Field[] {
  if (format !== "CSV") return [];
  if (headers.length === 0) return ["delimiter"];
  const { columns } = csv;
  const amounts = amountColumns(csv.amountStyle).filter(
    (field) => !columns[field as keyof CsvColumns],
  );
  return [
    ...(columns.date ? [] : (["date"] as const)),
    ...(csv.dateFormat ? [] : (["dateFormat"] as const)),
    // Without an amount it may be that there are two columns of them.
    ...(amounts.length > 0
      ? (["amountStyle", ...amountColumns(csv.amountStyle)] as const)
      : []),
  ];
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
  const [opening, setOpening] = useState(false);
  const [format, setFormat] = useState<ImportFormat>("CSV");
  const [ofxVersion, setOfxVersion] = useState<1 | 2>(1);
  const [csv, setCsv] = useState<CsvSetup>(defaultCsvSetup);
  /** The fields the file left open. They stay on the page once answered. */
  const [asks, setAsks] = useState<Field[]>([]);
  /** The person asked to see how the file is read. */
  const [reading, setReading] = useState(false);
  const [step, setStep] = useState<StepKey | undefined>();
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
      const known = formatFromHead(next.head) ?? formatFromName(next.name);
      setFormat(known ?? "CSV");
      setOfxVersion(guessOfxVersion(next.head));
      const delimiter = detectDelimiter(firstLine(next.head));
      const setup: CsvSetup = {
        ...defaultCsvSetup(),
        delimiter,
        ...readCsvSetup(next.head, delimiter),
      };
      setCsv(setup);
      setReading(false);
      setAsks([
        ...(known ? [] : (["format"] as const)),
        ...unsaid(
          known ?? "CSV",
          setup,
          parseHeaders(firstLine(next.head), delimiter),
        ),
      ]);
      // Another file starts again from the file.
      setStep((now) => (now === "read" || now === "check" ? "file" : now));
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
    onError: (error) => {
      const words = queryError(error);
      if (/import format/.test(words)) {
        ask(["format"]);
        setStep("read");
      } else if (/bank account is closed/.test(words)) setStep("account");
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
  // Once checked it may be changed so many times; after that only another file.
  const locked = staged !== null && checks - 1 >= MAX_COLUMN_CHANGES;

  /** Keeps these on the page of questions, whatever is answered. */
  const ask = (fields: readonly Field[]) =>
    setAsks((now) => [...now, ...fields.filter((each) => !now.includes(each))]);
  /** Read another way, it has to be checked again. */
  const changed = () => {
    check.reset();
    commit.reset();
    setStaged(null);
  };
  const setup = (next: CsvSetup) => {
    changed();
    setCsv(next);
    if (file)
      ask(
        unsaid(
          format,
          next,
          parseHeaders(firstLine(file.head), next.delimiter),
        ),
      );
  };

  const field = (key: Field, asked: boolean): React.JSX.Element => {
    /** A question is answered at sight; the rest are one line each. */
    const oneOf = <T extends string>(
      label: string,
      value: T,
      options: readonly { value: T; label: string; subtitle?: string }[],
      onChange: (value: T) => void,
      hint?: string,
    ) => (
      <FormField key={key} label={label} hint={hint}>
        {asked ? (
          <Choices
            options={options.map(({ subtitle, ...option }) => ({
              ...option,
              detail: subtitle,
            }))}
            value={value || null}
            disabled={locked}
            onChange={onChange}
          />
        ) : (
          <SearchPicker
            label={label}
            placeholder="Choose"
            value={value}
            options={[...options]}
            disabled={locked}
            onChange={(next) => onChange(next as T)}
          />
        )}
      </FormField>
    );
    if (isColumn(key)) {
      const label = COLUMN_WORDS[key];
      const needed =
        key === "date" || amountColumns(csv.amountStyle).includes(key);
      return (
        <FormField key={key} label={label}>
          <SearchPicker
            label={label}
            placeholder={needed ? "Choose a column" : "None"}
            clearLabel={needed ? undefined : "None"}
            value={csv.columns[key]}
            options={headers.map((name) => ({ value: name, label: name }))}
            disabled={locked}
            onChange={(name) =>
              setup({
                ...csv,
                columns: { ...csv.columns, [key]: name },
                // Another date column may be written another way.
                ...(key === "date" && name !== csv.columns.date && file
                  ? {
                      dateFormat: provenDateFormat(
                        columnValues(file.head, csv.delimiter, name),
                      ),
                    }
                  : {}),
              })
            }
          />
        </FormField>
      );
    }
    switch (key) {
      case "format":
        return oneOf("File type", format, FORMAT_OPTIONS, (next) => {
          changed();
          setFormat(next);
          ask(unsaid(next, csv, headers));
        });
      case "ofxVersion":
        return oneOf(
          "OFX version",
          ofxVersion === 2 ? "2" : "1",
          [
            { value: "1", label: "OFX 1 (SGML)" },
            { value: "2", label: "OFX 2 (XML)" },
          ],
          (next) => {
            changed();
            setOfxVersion(next === "2" ? 2 : 1);
          },
        );
      case "delimiter":
        return oneOf(
          "Separator",
          csv.delimiter,
          DELIMITER_OPTIONS,
          (delimiter) =>
            setup({
              ...csv,
              delimiter,
              ...readCsvSetup(file?.head ?? "", delimiter),
            }),
        );
      case "dateFormat": {
        const [sample] = columnValues(
          file?.head ?? "",
          csv.delimiter,
          csv.columns.date,
        );
        return oneOf(
          "Dates look like",
          csv.dateFormat,
          DATE_FORMAT_OPTIONS,
          (dateFormat) => setup({ ...csv, dateFormat }),
          sample ? `The first one is ${sample}` : undefined,
        );
      }
      case "amountStyle":
        return oneOf<AmountStyle>(
          "Amounts are in",
          csv.amountStyle,
          [
            {
              value: "SIGNED",
              label: "One column",
              subtitle: "Negative is money out",
            },
            { value: "SPLIT", label: "Debit and credit columns" },
          ],
          (amountStyle) => setup({ ...csv, amountStyle }),
        );
    }
  };

  if (commit.data)
    return (
      <ScreenShell title="Import statement">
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
      </ScreenShell>
    );

  const account = banks.isLoading ? (
    <RowsSkeleton label="Loading bank accounts" />
  ) : banks.error ? (
    <Notice
      tone="danger"
      action={
        <Button variant="ghost" size="sm" onPress={() => void banks.refetch()}>
          Try again
        </Button>
      }
    >
      {queryError(banks.error)}
    </Notice>
  ) : open.length === 0 ? (
    <EmptyState
      icon="bank"
      title="No bank account yet"
      action={<Button onPress={() => setOpening(true)}>Add your bank</Button>}
    />
  ) : open.length <= A_FEW ? (
    <Choices
      options={open.map((entry) => ({
        value: entry.bank_account_id,
        label: entry.display_name,
        detail: entry.currency,
        icon: "bank" as const,
      }))}
      value={bankId}
      disabled={locked}
      onChange={(next) => {
        changed();
        setBankId(next);
      }}
    />
  ) : (
    <SearchPicker
      label="Bank account"
      placeholder="Choose an account"
      value={bankId}
      options={open.map((entry) => ({
        value: entry.bank_account_id,
        label: entry.display_name,
        subtitle: entry.currency,
      }))}
      disabled={locked}
      onChange={(next) => {
        changed();
        setBankId(next);
      }}
    />
  );

  const questions = fieldsOf(format, csv, headers);
  // Opened to look, it starts with what matters most.
  const first: readonly Field[] = !reading
    ? asks
    : format === "CSV"
      ? [
          "date",
          "dateFormat",
          "amountStyle",
          "amount",
          "debit",
          "credit",
          ...asks,
        ]
      : questions;
  const shown = questions.filter((key) => first.includes(key));
  const rest = questions.filter((key) => !first.includes(key));
  const read = (
    <View>
      {shown.map((key) => field(key, asks.includes(key)))}
      {rest.length > 0 ? (
        <Disclosure label="Everything else">
          {rest.map((key) => field(key, false))}
        </Disclosure>
      ) : null}
      {problem || locked ? (
        <NText variant="small" color="secondary">
          {problem ?? "To change this, choose the file again."}
        </NText>
      ) : null}
    </View>
  );

  const chosen = file ? (
    <>
      <CardShell>
        <ListRow
          icon="file"
          title={file.name}
          subtitle={FORMAT_OPTIONS.find(({ value }) => value === format)?.label}
        />
        {open.length === 1 && bank ? (
          <Kv label="Bank account" value={bank.display_name} />
        ) : null}
      </CardShell>
      {asks.length === 0 && !reading ? (
        <Button
          variant="ghost"
          onPress={() => {
            setReading(true);
            setStep("read");
          }}
        >
          Change how it is read
        </Button>
      ) : null}
    </>
  ) : load.isPending ? (
    <RowsSkeleton label="Reading the file" rows={1} />
  ) : (
    <NText variant="body" color="secondary">
      CSV, OFX, QFX, MT940 or CAMT.053, up to 4 MB
    </NText>
  );

  const found = (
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
        title={file?.name ?? ""}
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
        <Button variant="ghost" onPress={() => setOnlySkipped((only) => !only)}>
          {onlySkipped ? "Show every line" : "Show only skipped lines"}
        </Button>
      ) : null}
    </>
  );

  const asksHow = file !== null && (asks.length > 0 || reading);
  const steps: WizardStep[] = [
    // With one account there is nothing to choose.
    ...(open.length === 1
      ? []
      : [
          {
            key: "account",
            title: "Which account is it for?",
            content: account,
            ready: !!bank,
          },
        ]),
    {
      key: "file",
      title: file ? "Is this the statement?" : "Which statement?",
      content: chosen,
      ready: !file || !!bank,
      next: !file ? "Choose a file" : asksHow ? "Continue" : "Check file",
    },
    ...(asksHow
      ? [
          {
            key: "read",
            title: "How is it written?",
            content: read,
            ready: !!bank && problem === null,
            next: "Check file",
          },
        ]
      : []),
    {
      key: "check",
      title: "Is this what it says?",
      content: found,
      ready: !!staged && !!counts && counts.parsed > 0,
    },
  ];
  const error = commit.error ?? check.error ?? load.error;

  return (
    <>
      <Wizard
        title="Import statement"
        steps={steps}
        step={step}
        onStep={(next) => {
          load.reset();
          check.reset();
          commit.reset();
          setStep(next as StepKey);
        }}
        onNext={async (from) => {
          if (from === "file" && !file) {
            await load.mutateAsync(null);
            // It is shown before anything is made of it.
            return false;
          }
          // Read the same way as before, it needs no second check.
          if (staged) return true;
          // Another file chosen from the last step still has its questions.
          if (from === "file" && asksHow) {
            haptic.selection();
            check.reset();
            setStep("read");
            return false;
          }
          if (from !== "account") await check.mutateAsync();
          return true;
        }}
        finish={{
          label: counts ? `Import ${lines(counts.parsed)}` : "Import",
          onPress: () => commit.mutate(),
        }}
        pending={load.isPending || commit.isPending}
        error={error ? queryError(error) : null}
        errorTone={
          error && error === commit.error && !answered(error)
            ? "warning"
            : "danger"
        }
        headerActions={
          file
            ? [
                {
                  icon: "file",
                  label: "Choose another file",
                  onPress: () => load.mutate(null),
                },
              ]
            : []
        }
      />
      <OpenAccountSheet open={opening} onClose={() => setOpening(false)} />
    </>
  );
}
