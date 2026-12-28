//! Bank or card payments beside the documents of a GST return: the statement,
//! what it does not say about itself, the payments found in it, then a file to
//! share. Nothing here posts anything or changes the return.

import React, { useEffect, useMemo, useRef, useState } from "react";
import { View } from "react-native";
import * as FileSystem from "expo-file-system/legacy";
import * as Sharing from "expo-sharing";
import {
  Button,
  Card,
  Checkbox,
  FormField,
  ListRow,
  NText,
  Notice,
  TextField,
  haptic,
} from "@finops/ui-native";
import {
  parseStatement,
  reconcileStatement,
  requestJson,
  xlsxStatementTables,
  type GstRecord,
  type StatementImport,
  type StatementImportOptions,
  type StatementMatch,
  formatMoney,
} from "@finops/api-client";

import { Disclosure } from "../../components/disclosure";
import { everyCurrency } from "../../components/business-pickers";
import { SearchPicker } from "../../components/search-picker";
import { Sheet } from "../../components/sheet";
import {
  Choices,
  Wizard,
  WizardReview,
  type WizardStep,
} from "../../components/wizard";
import { pickDocument, uploadDocument } from "../../lib/documents";
import { queryError, shortDate } from "../../lib/ui-hooks";
import { confirmFirst } from "../sales/parts";

const SHOWN_ROWS = 25;
/** A few to see at once; more are searched. */
const A_FEW = 7;

type StepKey = "file" | "layout" | "values" | "payments" | "share";
type DateOrder = NonNullable<StatementImportOptions["date_order"]>;
type AmountSign = NonNullable<StatementImportOptions["amount_sign"]>;
type Delimiter = NonNullable<StatementImportOptions["delimiter"]>;
type Purpose = "UNCONFIRMED" | "BUSINESS" | "PERSONAL";

/** What a choice holds when nothing has to be said to the reader. */
const PLAIN = "PLAIN";

const DATES: {
  value: DateOrder | typeof PLAIN;
  label: string;
  detail: string;
}[] = [
  {
    value: PLAIN,
    label: "Year first, or a named month",
    detail: "2026-03-31 or 31 Mar 2026",
  },
  { value: "DMY", label: "Day / month / year", detail: "31/03/2026" },
  { value: "MDY", label: "Month / day / year", detail: "03/31/2026" },
];
const EXCEL_DATES: typeof DATES = [
  {
    value: "EXCEL_1900",
    label: "Excel day number",
    detail: "Counted from 1900, the usual way",
  },
  {
    value: "EXCEL_1904",
    label: "Excel day number, 1904",
    detail: "Counted from 1904, in older Mac files",
  },
];
const SIGNS: {
  value: AmountSign | typeof PLAIN;
  label: string;
  detail?: string;
}[] = [
  {
    value: PLAIN,
    label: "Debit and credit are marked",
    detail: "In two columns, or by Dr and Cr",
  },
  { value: "DEBITS_NEGATIVE", label: "Minus means money out" },
  { value: "CREDITS_NEGATIVE", label: "Minus means money in" },
];
const DELIMITERS: { value: Delimiter; label: string }[] = [
  { value: ",", label: "Comma" },
  { value: ";", label: "Semicolon" },
  { value: "\t", label: "Tab" },
  { value: "|", label: "Vertical bar" },
];
const PURPOSES: { value: Purpose; label: string }[] = [
  { value: "UNCONFIRMED", label: "Needs checking" },
  { value: "BUSINESS", label: "I checked: business use" },
  { value: "PERSONAL", label: "Personal use" },
];
const MATCH_WORDS: Record<
  StatementMatch["status"],
  { label: string; tone: "success" | "warning" | "neutral" }
> = {
  CANDIDATE: { label: "Possible match", tone: "success" },
  AMBIGUOUS: { label: "Several matches", tone: "warning" },
  UNMATCHED: { label: "Not matched", tone: "neutral" },
};

const payments = (n: number) => `${n} ${n === 1 ? "payment" : "payments"}`;

export function StatementReviewNative({
  records,
  onBusyChange,
  onExit,
}: {
  records: GstRecord[];
  onBusyChange?: (busy: boolean) => void;
  onExit: () => void;
}): React.JSX.Element {
  const [step, setStep] = useState<StepKey>("file");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [source, setSource] = useState("");
  const [name, setName] = useState("");
  const [text, setText] = useState("");
  const [format, setFormat] = useState<StatementImportOptions["format"]>("CSV");
  const [currency, setCurrency] = useState("INR");
  const [dateOrder, setDateOrder] =
    useState<StatementImportOptions["date_order"]>();
  const [amountSign, setAmountSign] =
    useState<StatementImportOptions["amount_sign"]>();
  const [delimiter, setDelimiter] = useState<Delimiter>(",");
  const [textTable, setTextTable] = useState(false);
  const [spreadsheet, setSpreadsheet] = useState(false);
  const [sheetNames, setSheetNames] = useState<string[]>([]);
  const [sheetName, setSheetName] = useState("");
  const [headingRow, setHeadingRow] = useState("1");
  const [result, setResult] = useState<StatementImport | null>(null);
  const [decisions, setDecisions] = useState<
    Record<string, { purpose: string; invoice: string }>
  >({});
  /** The payment whose sheet is open, by its place in the list. It stays set
   * while the sheet slides away. */
  const [at, setAt] = useState(0);
  const [asking, setAsking] = useState(false);
  const live = useRef(true);
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);
  useEffect(() => onBusyChange?.(busy), [busy, onBusyChange]);
  const matches = useMemo(
    () => (result ? reconcileStatement(result.lines, records) : []),
    [result, records],
  );
  function reset() {
    setResult(null);
    setDecisions({});
    setError("");
  }
  function options(): StatementImportOptions {
    return {
      format,
      source_ref: source,
      currency: currency || undefined,
      date_order: dateOrder,
      amount_sign: amountSign,
      delimiter: format === "CSV" || textTable ? delimiter : undefined,
    };
  }
  async function load() {
    setBusy(true);
    setError("");
    try {
      const file = await pickDocument();
      if (!file || !live.current) return;
      reset();
      setSource("");
      setText("");
      setName("");
      setSheetNames([]);
      setSheetName("");
      setHeadingRow("1");
      setSpreadsheet(false);
      const info = await FileSystem.getInfoAsync(file.uri);
      if (!info.exists || (info.size ?? 0) > 10 * 1024 * 1024)
        throw new Error("Choose a statement up to 10 MB for this review.");
      if (!/\.(csv|ofx|qfx|txt|pdf|xlsx)$/i.test(file.name))
        throw new Error("Choose CSV, OFX/QFX, text, PDF or XLSX.");
      const object = await uploadDocument(file);
      if (!live.current) return;
      const extracted = /\.(pdf|xlsx)$/i.test(file.name)
        ? (
            await requestJson<{ extraction: { text: string } }>(
              `/api/v1/media/${encodeURIComponent(object.id)}/extract`,
              { method: "POST" },
            )
          ).extraction.text
        : await FileSystem.readAsStringAsync(file.uri);
      if (!live.current) return;
      const isSpreadsheet = /\.xlsx$/i.test(file.name);
      setText(extracted);
      setSource(`media:${object.id}`);
      setName(file.name);
      setSpreadsheet(isSpreadsheet);
      setTextTable(false);
      setDelimiter(",");
      setFormat(
        /\.(ofx|qfx)$/i.test(file.name)
          ? "OFX"
          : /\.csv$/i.test(file.name) || isSpreadsheet
            ? "CSV"
            : "TEXT",
      );
      if (isSpreadsheet) {
        const tables = xlsxStatementTables(extracted);
        setSheetNames(tables.map((table) => table.name));
        setSheetName(tables[0]!.name);
      }
    } catch (reason) {
      if (live.current) setError(queryError(reason));
    } finally {
      if (live.current) setBusy(false);
    }
  }
  /** Reads the payments. False when they cannot be read. */
  function parse(): boolean {
    reset();
    try {
      if (spreadsheet) {
        const table = xlsxStatementTables(text, Number(headingRow)).find(
          (item) => item.name === sheetName,
        );
        if (!table?.csv)
          throw new Error(
            table?.issues.join(" ") || "Choose a sheet and heading row.",
          );
        const parsed = parseStatement(table.csv, {
          ...options(),
          format: "CSV",
          delimiter: ",",
          source_ref: `${source}#sheet=${encodeURIComponent(table.name)}`,
        });
        parsed.issues.push(...table.issues);
        parsed.partial ||= !!table.issues.length;
        setResult(parsed);
      } else setResult(parseStatement(text, options()));
      return true;
    } catch (reason) {
      const words = queryError(reason);
      setError(words);
      // It could not find its way in the file: that is said on this step.
      if (/heading|column|table|currency|quote|sheet/i.test(words))
        setStep("layout");
      return false;
    }
  }
  async function share() {
    if (!result) return;
    setBusy(true);
    setError("");
    try {
      if (!(await Sharing.isAvailableAsync()))
        throw new Error("Sharing is unavailable on this device.");
      const path = `${FileSystem.cacheDirectory}payment-evidence-review.json`;
      await FileSystem.writeAsStringAsync(
        path,
        JSON.stringify(
          {
            format: "ledgermind-payment-review-v1",
            notice:
              "Supporting evidence only; no posting, GST eligibility or complete statement coverage is established.",
            parser: options(),
            spreadsheet: spreadsheet
              ? { sheet: sheetName, heading_row: headingRow }
              : undefined,
            source_name: name,
            statement: result,
            matches,
            decisions,
          },
          null,
          2,
        ),
      );
      if (live.current)
        await Sharing.shareAsync(path, { mimeType: "application/json" });
    } catch (reason) {
      if (live.current) setError(queryError(reason));
    } finally {
      if (live.current) setBusy(false);
    }
  }

  /** An answer about the file: what was read before it no longer holds. */
  const say =
    <T,>(set: (value: T) => void) =>
    (value: T) => {
      set(value);
      reset();
    };
  const table = !spreadsheet && (format === "CSV" || textTable);
  // An OFX file states its own dates and signs.
  const asksValues = format !== "OFX";
  const decided = (id: string) =>
    decisions[id] ?? { purpose: "UNCONFIRMED", invoice: "" };

  const file = source ? (
    <>
      <Card>
        <ListRow
          icon="file"
          title={name}
          subtitle="Original kept in Documents"
        />
      </Card>
      <Button variant="ghost" disabled={busy} onPress={() => void load()}>
        Choose another statement
      </Button>
    </>
  ) : (
    <NText variant="body" color="secondary">
      CSV, OFX, QFX, text, PDF or XLSX, up to 10 MB
    </NText>
  );

  const layout = (
    <View>
      {spreadsheet ? (
        <>
          <FormField label="Sheet">
            {sheetNames.length <= A_FEW ? (
              <Choices
                options={sheetNames.map((sheet) => ({
                  value: sheet,
                  label: sheet,
                }))}
                value={sheetName}
                disabled={busy}
                onChange={say(setSheetName)}
              />
            ) : (
              <SearchPicker
                label="Sheet"
                placeholder="Choose a sheet"
                value={sheetName}
                options={sheetNames.map((sheet) => ({
                  value: sheet,
                  label: sheet,
                }))}
                disabled={busy}
                onChange={say(setSheetName)}
              />
            )}
          </FormField>
          <FormField
            label="Heading row"
            hint="The one with Date, Description and the amounts"
          >
            <TextField
              accessibilityLabel="Statement heading row"
              value={headingRow}
              keyboardType="number-pad"
              editable={!busy}
              onChangeText={say(setHeadingRow)}
            />
          </FormField>
        </>
      ) : null}
      {format === "TEXT" ? (
        <Checkbox
          disabled={busy}
          checked={textTable}
          onCheckedChange={say(setTextTable)}
          label="It is a table with a heading row"
          style={{ marginBottom: 14 }}
        />
      ) : null}
      {table ? (
        <FormField label="Separator">
          <SearchPicker
            label="Separator"
            placeholder="Choose"
            value={delimiter}
            options={DELIMITERS}
            disabled={busy}
            onChange={(value) => say(setDelimiter)(value as Delimiter)}
          />
        </FormField>
      ) : null}
      <FormField label="Currency">
        <SearchPicker
          label="Statement currency"
          placeholder="As the file says"
          clearLabel="As the file says"
          value={currency}
          options={everyCurrency}
          disabled={busy}
          onChange={say(setCurrency)}
        />
      </FormField>
    </View>
  );

  const values = (
    <View>
      <FormField label="Dates">
        <Choices
          options={spreadsheet ? [...DATES, ...EXCEL_DATES] : DATES}
          value={dateOrder ?? PLAIN}
          disabled={busy}
          onChange={(value) =>
            say(setDateOrder)(value === PLAIN ? undefined : value)
          }
        />
      </FormField>
      {format === "CSV" || textTable ? (
        <FormField label="Amounts">
          <Choices
            options={SIGNS}
            value={amountSign ?? PLAIN}
            disabled={busy}
            onChange={(value) =>
              say(setAmountSign)(value === PLAIN ? undefined : value)
            }
          />
        </FormField>
      ) : null}
    </View>
  );

  // The first is about GST credit and always there; the rest are about rows.
  const [notice, ...issues] = result?.issues ?? [];
  const list = result ? (
    <>
      {notice ? <Notice tone="info">{notice}</Notice> : null}
      <NText variant="small" color="secondary">
        {payments(result.lines.length)} found.{" "}
        {result.partial
          ? "Some may be missing."
          : "Check that they cover the whole period."}
      </NText>
      {issues.length > 0 ? (
        <Disclosure
          label={`${issues.length} to check`}
          defaultOpen={issues.length <= 3}
        >
          <View style={{ gap: 8 }}>
            {issues.map((issue, index) => (
              <NText key={index} variant="small" color="secondary">
                {issue}
              </NText>
            ))}
          </View>
        </Disclosure>
      ) : null}
      {result.lines.length > 0 ? (
        <Card style={{ paddingVertical: 8 }}>
          {result.lines.slice(0, SHOWN_ROWS).map((line, index) => {
            const { purpose, invoice } = decided(line.id);
            return (
              <ListRow
                key={line.id}
                title={line.description}
                subtitle={[
                  shortDate(line.date),
                  line.direction === "DEBIT" ? "Money out" : "Money in",
                  purpose === "BUSINESS"
                    ? "Business"
                    : purpose === "PERSONAL"
                      ? "Personal"
                      : null,
                ]
                  .filter(Boolean)
                  .join(" · ")}
                amount={formatMoney(line.amount, line.currency)}
                status={
                  invoice
                    ? { label: "Original checked", tone: "success" }
                    : MATCH_WORDS[matches[index]!.status]
                }
                onPress={() => {
                  setAt(index);
                  setAsking(true);
                }}
              />
            );
          })}
        </Card>
      ) : null}
      {result.lines.length > SHOWN_ROWS ? (
        <NText variant="small" color="secondary">
          The first {SHOWN_ROWS} are shown. The shared file has all{" "}
          {result.lines.length}.
        </NText>
      ) : null}
    </>
  ) : null;

  const line = result?.lines[at];
  const match = matches[at];
  const decision = line ? decided(line.id) : null;
  const decide = (id: string, patch: { purpose?: string; invoice?: string }) =>
    setDecisions((old) => ({
      ...old,
      [id]: {
        ...(old[id] ?? { purpose: "UNCONFIRMED", invoice: "" }),
        ...patch,
      },
    }));

  const said = Object.values(decisions);
  const checked = said.filter(({ invoice }) => invoice).length;
  const count = (purpose: Purpose) =>
    said.filter((each) => each.purpose === purpose).length;

  const unread = result ? undefined : "Continue";
  const steps: WizardStep[] = [
    {
      key: "file",
      title: source
        ? "Is this the statement?"
        : "Which bank or card statement?",
      content: file,
      next: source ? unread : "Choose a file",
    },
    {
      key: "layout",
      title: "How is it laid out?",
      content: layout,
      next: unread,
    },
    ...(asksValues
      ? [
          {
            key: "values",
            title: "How are dates and amounts written?",
            content: values,
            next: unread,
          },
        ]
      : []),
    { key: "payments", title: "Which are business?", content: list },
    {
      key: "share",
      title: "Ready to share?",
      ready: result !== null,
      content: (
        <>
          <WizardReview
            disabled={busy}
            onEdit={(next) => {
              setError("");
              setStep(next as StepKey);
            }}
            groups={[
              {
                step: "file",
                title: "Statement",
                rows: [{ label: "File", value: name }],
              },
              {
                step: "payments",
                title: "Payments",
                rows: [
                  { label: "Found", value: String(result?.lines.length ?? 0) },
                  { label: "Business use", value: String(count("BUSINESS")) },
                  { label: "Personal use", value: String(count("PERSONAL")) },
                  { label: "Original checked", value: String(checked) },
                ],
              },
            ]}
          />
          <NText variant="small" color="secondary">
            Nothing is posted, and your GST draft stays as it is.
          </NText>
        </>
      ),
    },
  ];

  return (
    <>
      <Wizard
        title="Match payments"
        steps={steps}
        step={step}
        onStep={(next) => {
          setError("");
          setStep(next as StepKey);
        }}
        onNext={async (from) => {
          if (from === "file" && !source) {
            await load();
            // It is shown before anything is made of it.
            return false;
          }
          // Read once: what was said about its payments is kept.
          if (result !== null) return true;
          // Until it is read every step comes in turn, also when the file was
          // changed from the last one.
          const then: StepKey =
            from === "file"
              ? "layout"
              : from === "layout" && asksValues
                ? "values"
                : "payments";
          if (then !== "payments" || parse()) {
            if (then !== "payments") setError("");
            haptic.selection();
            setStep(then);
          }
          return false;
        }}
        finish={{
          label: "Share payment review",
          onPress: () => void share(),
        }}
        pending={busy}
        error={error}
        onExit={() => {
          // The file is on its way: leaving now would lose it.
          if (busy) return;
          if (!source) return onExit();
          confirmFirst("Leave without sharing?", "Leave", onExit, {
            keep: "Keep checking",
            destructive: true,
          });
        }}
      />
      <Sheet
        open={asking && !!line}
        title={line?.description ?? ""}
        subtitle={
          line &&
          `${shortDate(line.date)} · ${formatMoney(line.amount, line.currency)} · ${
            line.direction === "DEBIT" ? "Money out" : "Money in"
          }`
        }
        onClose={() => setAsking(false)}
      >
        {line && match && decision ? (
          <View>
            <FormField label="What was it for?">
              <Choices
                options={PURPOSES}
                value={decision.purpose as Purpose}
                onChange={(purpose) => decide(line.id, { purpose })}
              />
            </FormField>
            {match.candidates.length > 0 ? (
              <FormField label="Which original did you check?">
                <Choices
                  options={[
                    { value: "", label: "None yet" },
                    ...match.candidates.map((candidate) => ({
                      value: `${candidate.source_ref}#invoice=${candidate.invoice_number}`,
                      label: candidate.invoice_number,
                    })),
                  ]}
                  value={decision.invoice}
                  onChange={(invoice) => {
                    if (invoice !== decision.invoice)
                      decide(line.id, { invoice });
                  }}
                />
              </FormField>
            ) : null}
            {match.issues.map((issue, index) => (
              <NText
                key={index}
                variant="small"
                color="secondary"
                style={{ marginBottom: 10 }}
              >
                {issue}
              </NText>
            ))}
            <Button block onPress={() => setAsking(false)}>
              Done
            </Button>
          </View>
        ) : null}
      </Sheet>
    </>
  );
}
