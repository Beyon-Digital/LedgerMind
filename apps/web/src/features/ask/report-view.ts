//! The `view` a report tool sends: a chart and a table drawn from one result.
//! It arrives as unknown JSON (on the run event, or inside a stored tool
//! result), so it is checked here and anything off is dropped, never drawn.

import {
  REPORT_CHART_MAX_LABELS,
  REPORT_CHART_MAX_SERIES,
  REPORT_TABLE_MAX_ROWS,
  type ReportChartData,
  type ReportTableData,
} from "@finops/ui/ai-elements";

export interface ReportView {
  source: string;
  title: string;
  rowCount: number;
  chart?: ReportChartData;
  table?: ReportTableData;
}

const isRecord = (value: unknown): value is Record<string, unknown> =>
  !!value && typeof value === "object" && !Array.isArray(value);

const isStringArray = (value: unknown): value is string[] =>
  Array.isArray(value) && value.every((item) => typeof item === "string");

/** An exact decimal string, as money and counts arrive. */
const DECIMAL = /^-?\d+(\.\d+)?$/;

function parseChart(raw: unknown): ReportChartData | undefined {
  if (!isRecord(raw)) return undefined;
  const { kind, labels, series, currency } = raw;
  if (kind !== "bar" && kind !== "line" && kind !== "pie") return undefined;
  if (!isStringArray(labels) || !Array.isArray(series)) return undefined;
  const kept = labels.slice(0, REPORT_CHART_MAX_LABELS);
  const parsed: ReportChartData["series"][number][] = [];
  for (const entry of series.slice(0, REPORT_CHART_MAX_SERIES)) {
    if (!isRecord(entry) || typeof entry.name !== "string") return undefined;
    const values = entry.values;
    if (!isStringArray(values) || values.length !== labels.length) return undefined;
    if (!values.every((value) => DECIMAL.test(value))) return undefined;
    parsed.push({ name: entry.name, values: values.slice(0, kept.length) });
  }
  if (currency !== null && currency !== undefined && typeof currency !== "string") return undefined;
  return {
    kind,
    labels: kept,
    series: parsed,
    currency: typeof currency === "string" && currency !== "" ? currency : null,
  };
}

function parseTable(raw: unknown): ReportTableData | undefined {
  if (!isRecord(raw)) return undefined;
  const { columns, rows } = raw;
  if (!isStringArray(columns) || !Array.isArray(rows)) return undefined;
  const kept: string[][] = [];
  for (const row of rows.slice(0, REPORT_TABLE_MAX_ROWS)) {
    if (!isStringArray(row)) return undefined;
    kept.push(row);
  }
  return { columns, rows: kept };
}

/** The view a value carries, or null when it carries none that can be drawn.
 * The chart and the table are checked on their own: a good table still shows
 * when the chart beside it is off. A JSON string is read as its object. */
export function parseReportView(raw: unknown): ReportView | null {
  let value = raw;
  if (typeof value === "string") {
    try {
      value = JSON.parse(value) as unknown;
    } catch {
      return null;
    }
  }
  if (!isRecord(value)) return null;
  const chart = parseChart(value.chart);
  const table = parseTable(value.table);
  if (!chart && !table) return null;
  const title =
    typeof value.title === "string" && value.title.trim() !== "" ? value.title.trim() : "Report";
  const rowCount =
    typeof value.row_count === "number" && Number.isFinite(value.row_count)
      ? value.row_count
      : (table?.rows.length ?? 0);
  return {
    source: typeof value.source === "string" ? value.source : "",
    title,
    rowCount,
    ...(chart ? { chart } : {}),
    ...(table ? { table } : {}),
  };
}
