import { useEffect, useMemo, useRef, useState } from "react";
import {
  parseStatement,
  reconcileStatement,
  requestJson,
  xlsxStatementTables,
  type GstRecord,
  type StatementFormat,
  type StatementImport,
  type StatementImportOptions,
} from "@finops/api-client";
import { Button } from "@finops/ui";
import { accountingApi } from "../../lib/accounting-api";
import { queryError } from "../../lib/ui-hooks";

/** Supporting payment review, deliberately separate from invoices and GST totals. */
export function StatementReview({
  records,
  onBusyChange,
}: {
  records: GstRecord[];
  onBusyChange?: (busy: boolean) => void;
}): React.JSX.Element {
  const [text, setText] = useState("");
  const [source, setSource] = useState("");
  const [name, setName] = useState("");
  const [format, setFormat] = useState<StatementFormat>("CSV");
  const [currency, setCurrency] = useState("INR");
  const [dateOrder, setDateOrder] = useState<
    NonNullable<StatementImportOptions["date_order"]> | ""
  >("");
  const [amountSign, setAmountSign] = useState<"" | "DEBITS_NEGATIVE" | "CREDITS_NEGATIVE">("");
  const [delimiter, setDelimiter] = useState<"," | ";" | "\t" | "|">(",");
  const [textTable, setTextTable] = useState(false);
  const [spreadsheet, setSpreadsheet] = useState(false);
  const [sheetNames, setSheetNames] = useState<string[]>([]);
  const [sheetName, setSheetName] = useState("");
  const [headingRow, setHeadingRow] = useState(1);
  const [result, setResult] = useState<StatementImport | null>(null);
  const [decisions, setDecisions] = useState<Record<string, { purpose: string; invoice: string }>>(
    {},
  );
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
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
  function resetReview() {
    setResult(null);
    setDecisions({});
    setError("");
  }
  async function load(file?: File) {
    if (!file) return;
    setBusy(true);
    resetReview();
    setText("");
    setSource("");
    setName("");
    setSheetNames([]);
    setSheetName("");
    setHeadingRow(1);
    setSpreadsheet(false);
    try {
      if (file.size > 10 * 1024 * 1024)
        throw new Error("Choose a statement up to 10 MB for this review.");
      const supported = /\.(csv|ofx|qfx|txt|pdf|xlsx)$/i.test(file.name);
      if (!supported) throw new Error("Choose CSV, OFX/QFX, text, PDF or XLSX.");
      const object = await accountingApi.uploadMedia(file);
      if (!live.current) return;
      const selectedFormat = /\.(ofx|qfx)$/i.test(file.name)
        ? "OFX"
        : /\.csv$/i.test(file.name)
          ? "CSV"
          : "TEXT";
      const extracted = /\.(pdf|xlsx)$/i.test(file.name)
        ? (
            await requestJson<{ extraction: { text: string } }>(
              `/api/v1/media/${encodeURIComponent(object.id)}/extract`,
              { method: "POST" },
            )
          ).extraction.text
        : await file.text();
      if (!live.current) return;
      setText(extracted);
      setSource(`media:${object.id}`);
      setName(file.name);
      const isSpreadsheet = /\.xlsx$/i.test(file.name);
      setFormat(isSpreadsheet ? "CSV" : selectedFormat);
      setSpreadsheet(isSpreadsheet);
      if (isSpreadsheet) {
        const tables = xlsxStatementTables(extracted);
        setSheetNames(tables.map((table) => table.name));
        setSheetName(tables[0]!.name);
      }
      setTextTable(false);
      setDelimiter(",");
    } catch (reason) {
      if (live.current) setError(queryError(reason));
    } finally {
      if (live.current) setBusy(false);
    }
  }
  function options(): StatementImportOptions {
    return {
      format,
      source_ref: source,
      currency: currency || undefined,
      date_order: dateOrder || undefined,
      amount_sign: amountSign || undefined,
      delimiter: format === "CSV" || (format === "TEXT" && textTable) ? delimiter : undefined,
    };
  }
  function parse() {
    resetReview();
    try {
      if (spreadsheet) {
        const table = xlsxStatementTables(text, headingRow).find((item) => item.name === sheetName);
        if (!table?.csv)
          throw new Error(table?.issues.join(" ") || "Choose a sheet and its heading row.");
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
  function exportReview() {
    if (!result) return;
    const content = JSON.stringify(
      {
        format: "ledgermind-payment-review-v1",
        notice:
          "Supporting evidence only. No ledger posting, confirmed settlement, GST eligibility or complete statement coverage is established by these proposals.",
        parser: options(),
        spreadsheet: spreadsheet ? { sheet: sheetName, heading_row: headingRow } : undefined,
        source_name: name,
        statement: result,
        matches,
        decisions,
      },
      null,
      2,
    );
    const url = URL.createObjectURL(new Blob([content], { type: "application/json" }));
    const anchor = document.createElement("a");
    anchor.href = url;
    anchor.download = "payment-evidence-review.json";
    anchor.click();
    URL.revokeObjectURL(url);
  }
  return (
    <details className="lm-gst-record">
      <summary>Check bank or card payments</summary>
      <section aria-label="Payment evidence review">
        <h4>Match payments to your documents</h4>
        <p>
          Add a statement to find possible invoice matches. Your original stays in Documents.
          Payments stay separate from GST totals.
        </p>
        <label>
          Bank or card statement
          <input
            type="file"
            accept=".csv,.ofx,.qfx,.txt,.pdf,.xlsx"
            disabled={busy}
            onChange={(event) => {
              void load(event.target.files?.[0]);
              event.target.value = "";
            }}
          />
        </label>
        {busy && <p role="status">Saving the original and reading its text…</p>}
        {source && (
          <>
            <p>{name} · original saved</p>
            <div className="lm-gst-fields">
              <label>
                Statement format
                <select
                  value={format}
                  disabled={busy || spreadsheet}
                  onChange={(event) => {
                    setFormat(event.target.value as StatementFormat);
                    resetReview();
                  }}
                >
                  <option value="CSV">CSV table</option>
                  <option value="OFX">OFX or QFX</option>
                  <option value="TEXT">Extracted text or card alert</option>
                </select>
              </label>
              <label>
                Currency
                <select
                  value={currency}
                  disabled={busy}
                  onChange={(event) => {
                    setCurrency(event.target.value);
                    resetReview();
                  }}
                >
                  <option value="">Use currency printed in source</option>
                  {["INR", "USD", "EUR", "GBP", "AUD", "CAD", "JPY"].map((value) => (
                    <option key={value}>{value}</option>
                  ))}
                </select>
              </label>
              <label>
                Numeric dates
                <select
                  value={dateOrder}
                  disabled={busy}
                  onChange={(event) => {
                    setDateOrder(event.target.value as typeof dateOrder);
                    resetReview();
                  }}
                >
                  <option value="">Choose if dates use slashes</option>
                  <option value="DMY">Day / month / year</option>
                  <option value="MDY">Month / day / year</option>
                  <option value="EXCEL_1900">Excel date serial · 1900 system</option>
                  <option value="EXCEL_1904">Excel date serial · 1904 system</option>
                </select>
              </label>
              <label>
                Signed amount column
                <select
                  value={amountSign}
                  disabled={busy}
                  onChange={(event) => {
                    setAmountSign(event.target.value as typeof amountSign);
                    resetReview();
                  }}
                >
                  <option value="">Separate debit/credit columns or Dr/Cr</option>
                  <option value="DEBITS_NEGATIVE">Minus means money out</option>
                  <option value="CREDITS_NEGATIVE">Minus means money in</option>
                </select>
              </label>
              {spreadsheet && (
                <>
                  <label>
                    Workbook sheet
                    <select
                      value={sheetName}
                      disabled={busy}
                      onChange={(event) => {
                        setSheetName(event.target.value);
                        resetReview();
                      }}
                    >
                      {sheetNames.map((value) => (
                        <option key={value}>{value}</option>
                      ))}
                    </select>
                  </label>
                  <label>
                    Heading row
                    <input
                      type="number"
                      min="1"
                      max="1048576"
                      value={headingRow}
                      disabled={busy}
                      onChange={(event) => {
                        setHeadingRow(Number(event.target.value));
                        resetReview();
                      }}
                    />
                  </label>
                </>
              )}
              {format === "TEXT" && (
                <label>
                  <input
                    type="checkbox"
                    checked={textTable}
                    disabled={busy}
                    onChange={(event) => {
                      setTextTable(event.target.checked);
                      resetReview();
                    }}
                  />
                  Text contains a table with a heading row
                </label>
              )}
              {!spreadsheet && (format === "CSV" || (format === "TEXT" && textTable)) && (
                <label>
                  Columns separated by
                  <select
                    value={delimiter}
                    disabled={busy}
                    onChange={(event) => {
                      setDelimiter(event.target.value as typeof delimiter);
                      resetReview();
                    }}
                  >
                    <option value=",">Comma</option>
                    <option value=";">Semicolon</option>
                    <option value={"\t"}>Tab</option>
                    <option value="|">Vertical bar</option>
                  </select>
                </label>
              )}
            </div>
            <details>
              <summary>Read extracted text</summary>
              <pre className="lm-gst-source-text">{text}</pre>
            </details>
            <p>
              Tables need headings such as Date, Description, Debit, Credit, Currency and Reference.
              A single Amount column needs its sign convention. PDF layouts without clear columns
              need a CSV export from your bank.
            </p>
            <Button variant="secondary" disabled={busy} onClick={parse}>
              Find payment matches
            </Button>
          </>
        )}
        {error && <p role="alert">{error}</p>}
        {result && (
          <>
            <p role="status">
              {result.lines.length} payment rows read ·{" "}
              {matches.filter((match) => match.status === "CANDIDATE").length} possible invoice
              matches · {result.partial ? "Partial evidence" : "Coverage needs checking"}
            </p>
            <ul>
              {result.issues.map((issue, index) => (
                <li key={index}>{issue}</li>
              ))}
            </ul>
            {result.lines.slice(0, 100).map((line, index) => {
              const match = matches[index]!;
              const decision = decisions[line.id] ?? { purpose: "UNCONFIRMED", invoice: "" };
              return (
                <section
                  className="lm-gst-record"
                  key={line.id}
                  aria-label={`Payment ${index + 1}`}
                >
                  <strong>
                    {line.date} · {line.currency} {line.amount} ·{" "}
                    {line.direction === "DEBIT" ? "Money out" : "Money in"}
                  </strong>
                  <p style={{ overflowWrap: "anywhere" }}>{line.description}</p>
                  <p>
                    {match.status === "CANDIDATE"
                      ? "Possible invoice match"
                      : match.status === "AMBIGUOUS"
                        ? "Several possible matches"
                        : "Invoice not matched"}
                  </p>
                  <div className="lm-gst-fields">
                    <label>
                      Business purpose
                      <select
                        value={decision.purpose}
                        onChange={(event) =>
                          setDecisions((old) => ({
                            ...old,
                            [line.id]: { ...decision, purpose: event.target.value },
                          }))
                        }
                      >
                        <option value="UNCONFIRMED">Needs checking</option>
                        <option value="BUSINESS">I checked: business use</option>
                        <option value="PERSONAL">Personal use</option>
                      </select>
                    </label>
                    {!!match.candidates.length && (
                      <label>
                        Invoice checked against original
                        <select
                          value={decision.invoice}
                          onChange={(event) =>
                            setDecisions((old) => ({
                              ...old,
                              [line.id]: { ...decision, invoice: event.target.value },
                            }))
                          }
                        >
                          <option value="">Choose after checking</option>
                          {match.candidates.map((candidate) => (
                            <option key={candidate.source_ref} value={candidate.source_ref}>
                              {candidate.invoice_number || candidate.source_ref}
                            </option>
                          ))}
                        </select>
                      </label>
                    )}
                  </div>
                  <ul>
                    {match.issues.map((issue, issueIndex) => (
                      <li key={issueIndex}>{issue}</li>
                    ))}
                  </ul>
                </section>
              );
            })}
            {result.lines.length > 100 && (
              <p>The first 100 rows are shown. Export includes every parsed row and proposal.</p>
            )}
            <Button variant="secondary" onClick={exportReview}>
              Export payment review
            </Button>
            <p>
              Review choices are included in this export. They are separate from your saved GST
              draft and do not post transactions.
            </p>
          </>
        )}
      </section>
    </details>
  );
}
