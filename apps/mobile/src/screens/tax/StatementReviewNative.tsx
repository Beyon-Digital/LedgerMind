import React, { useEffect, useMemo, useRef, useState } from "react";
import { View } from "react-native";
import * as FileSystem from "expo-file-system/legacy";
import * as Sharing from "expo-sharing";
import {
  Button,
  CardShell,
  FormField,
  NText,
  TextField,
} from "@finops/ui-native";
import {
  parseStatement,
  reconcileStatement,
  requestJson,
  xlsxStatementTables,
  type GstRecord,
  type StatementImport,
  type StatementImportOptions,
  formatMoney,
} from "@finops/api-client";
import { pickDocument, uploadDocument } from "../../lib/documents";
import { queryError } from "../../lib/ui-hooks";

export function StatementReviewNative({
  records,
  onBusyChange,
}: {
  records: GstRecord[];
  onBusyChange?: (busy: boolean) => void;
}): React.JSX.Element {
  const [open, setOpen] = useState(false);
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
  const [delimiter, setDelimiter] =
    useState<NonNullable<StatementImportOptions["delimiter"]>>(",");
  const [textTable, setTextTable] = useState(false);
  const [spreadsheet, setSpreadsheet] = useState(false);
  const [sheetNames, setSheetNames] = useState<string[]>([]);
  const [sheetName, setSheetName] = useState("");
  const [headingRow, setHeadingRow] = useState("1");
  const [result, setResult] = useState<StatementImport | null>(null);
  const [decisions, setDecisions] = useState<
    Record<string, { purpose: string; invoice: string }>
  >({});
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
  function parse() {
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
    } catch (reason) {
      setError(queryError(reason));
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
  return (
    <View style={{ gap: 12 }}>
      <Button
        variant="secondary"
        disabled={busy}
        onPress={() => setOpen(!open)}
      >
        {open ? "Hide payment review" : "Check bank or card payments"}
      </Button>
      {open && (
        <CardShell icon="link" title="Match payments to documents">
          <NText>
            Your original stays in Documents. Payments stay separate from GST
            totals.
          </NText>
          <Button
            variant="secondary"
            disabled={busy}
            onPress={() => void load()}
          >
            {busy ? "Reading…" : "Choose bank or card statement"}
          </Button>
          {!!source && (
            <>
              <NText>{name} · original saved</NText>
              <FormField label="Statement currency">
                <TextField
                  accessibilityLabel="Statement currency"
                  value={currency}
                  editable={!busy}
                  onChangeText={(value) => {
                    setCurrency(value.toUpperCase());
                    reset();
                  }}
                />
              </FormField>
              <NText>
                Dates: choose the convention printed on the statement.
              </NText>
              {(
                [
                  [undefined, "ISO dates or named month"],
                  ["DMY", "Day / month / year"],
                  ["MDY", "Month / day / year"],
                  ...(spreadsheet
                    ? [
                        ["EXCEL_1900", "Excel serial · 1900 system"],
                        ["EXCEL_1904", "Excel serial · 1904 system"],
                      ]
                    : []),
                ] as Array<[StatementImportOptions["date_order"], string]>
              ).map(([value, label]) => (
                <Button
                  key={label}
                  variant="secondary"
                  disabled={busy}
                  onPress={() => {
                    setDateOrder(value);
                    reset();
                  }}
                >
                  {dateOrder === value ? "✓ " : ""}
                  {label}
                </Button>
              ))}
              {format !== "OFX" && (
                <>
                  <NText>For one signed amount column</NText>
                  {(
                    [
                      [undefined, "Separate debit/credit columns or Dr/Cr"],
                      ["DEBITS_NEGATIVE", "Minus means money out"],
                      ["CREDITS_NEGATIVE", "Minus means money in"],
                    ] as Array<[StatementImportOptions["amount_sign"], string]>
                  ).map(([value, label]) => (
                    <Button
                      key={label}
                      variant="secondary"
                      disabled={busy}
                      onPress={() => {
                        setAmountSign(value);
                        reset();
                      }}
                    >
                      {amountSign === value ? "✓ " : ""}
                      {label}
                    </Button>
                  ))}
                </>
              )}
              {spreadsheet && (
                <>
                  <NText>Workbook sheet</NText>
                  {sheetNames.map((sheet) => (
                    <Button
                      key={sheet}
                      variant="secondary"
                      disabled={busy}
                      onPress={() => {
                        setSheetName(sheet);
                        reset();
                      }}
                    >
                      {sheetName === sheet ? "✓ " : ""}
                      {sheet}
                    </Button>
                  ))}
                  <FormField label="Heading row">
                    <TextField
                      accessibilityLabel="Statement heading row"
                      value={headingRow}
                      keyboardType="number-pad"
                      editable={!busy}
                      onChangeText={(value) => {
                        setHeadingRow(value);
                        reset();
                      }}
                    />
                  </FormField>
                </>
              )}
              {format === "TEXT" && (
                <Button
                  variant="secondary"
                  disabled={busy}
                  onPress={() => {
                    setTextTable(!textTable);
                    reset();
                  }}
                >
                  {textTable ? "✓ " : ""}Text has a table heading row
                </Button>
              )}
              {!spreadsheet && (format === "CSV" || textTable) && (
                <>
                  <NText>Column separator</NText>
                  {(
                    [
                      [",", "Comma"],
                      [";", "Semicolon"],
                      ["\t", "Tab"],
                      ["|", "Vertical bar"],
                    ] as const
                  ).map(([value, label]) => (
                    <Button
                      key={label}
                      variant="secondary"
                      disabled={busy}
                      onPress={() => {
                        setDelimiter(value);
                        reset();
                      }}
                    >
                      {delimiter === value ? "✓ " : ""}
                      {label}
                    </Button>
                  ))}
                </>
              )}
              <NText>
                Tables need Date, Description and Debit/Credit or Amount
                headings. Unclear PDF layouts need a CSV export from the bank.
              </NText>
              <Button disabled={busy} onPress={parse}>
                Find payment matches
              </Button>
            </>
          )}
          {!!error && <NText accessibilityRole="alert">{error}</NText>}
          {result && (
            <>
              <NText>
                {result.lines.length} payment rows read ·{" "}
                {result.partial ? "Partial records" : "Coverage needs checking"}
              </NText>
              {result.issues.map((issue, index) => (
                <NText key={index}>{issue}</NText>
              ))}
              {result.lines.slice(0, 25).map((line, index) => {
                const match = matches[index]!;
                const decision = decisions[line.id] ?? {
                  purpose: "UNCONFIRMED",
                  invoice: "",
                };
                return (
                  <CardShell
                    icon="bank"
                    key={line.id}
                    title={`${line.date} · ${formatMoney(line.amount, line.currency)}`}
                  >
                    <NText>
                      {line.direction === "DEBIT" ? "Money out" : "Money in"} ·{" "}
                      {line.description}
                    </NText>
                    <NText>
                      {match.status === "CANDIDATE"
                        ? "Possible invoice match"
                        : match.status === "AMBIGUOUS"
                          ? "Several possible matches"
                          : "Invoice not matched"}
                    </NText>
                    {(["UNCONFIRMED", "BUSINESS", "PERSONAL"] as const).map(
                      (purpose) => (
                        <Button
                          key={purpose}
                          variant="secondary"
                          onPress={() =>
                            setDecisions((old) => ({
                              ...old,
                              [line.id]: { ...decision, purpose },
                            }))
                          }
                        >
                          {decision.purpose === purpose ? "✓ " : ""}
                          {purpose === "UNCONFIRMED"
                            ? "Business use needs checking"
                            : purpose === "BUSINESS"
                              ? "I checked: business use"
                              : "Personal use"}
                        </Button>
                      ),
                    )}
                    {match.candidates.map((candidate) => {
                      const value = `${candidate.source_ref}#invoice=${candidate.invoice_number}`;
                      return (
                        <Button
                          key={value}
                          variant="secondary"
                          onPress={() =>
                            setDecisions((old) => ({
                              ...old,
                              [line.id]: {
                                ...decision,
                                invoice:
                                  decision.invoice === value ? "" : value,
                              },
                            }))
                          }
                        >
                          {decision.invoice === value ? "✓ " : ""}Original
                          checked: {candidate.invoice_number}
                        </Button>
                      );
                    })}
                    {match.issues.map((issue, issueIndex) => (
                      <NText key={issueIndex}>{issue}</NText>
                    ))}
                  </CardShell>
                );
              })}
              {result.lines.length > 25 && (
                <NText>
                  The first 25 rows are shown. The export includes all parsed
                  rows.
                </NText>
              )}
              <Button
                variant="secondary"
                disabled={busy}
                onPress={() => void share()}
              >
                Share payment review
              </Button>
              <NText>
                Review choices are shared in this package and stay separate from
                the saved GST draft. No transactions are posted.
              </NText>
            </>
          )}
        </CardShell>
      )}
    </View>
  );
}
