import { describe, expect, it } from "vitest";

import { parseReportView } from "./report-view";

const goodView = {
  source: "reporting.income_statement",
  title: "Revenue by month",
  row_count: 2,
  chart: {
    kind: "bar",
    labels: ["Jan", "Feb"],
    series: [{ name: "Revenue", values: ["1200.0000", "900.5000"] }],
    currency: "INR",
  },
  table: {
    columns: ["Month", "Revenue"],
    rows: [
      ["Jan", "1200.0000"],
      ["Feb", "900.5000"],
    ],
  },
};

describe("parseReportView", () => {
  it("reads a well-formed view", () => {
    expect(parseReportView(goodView)).toMatchObject({
      title: "Revenue by month",
      rowCount: 2,
      chart: { kind: "bar", currency: "INR" },
      table: { columns: ["Month", "Revenue"] },
    });
  });

  it("reads a JSON string as its object", () => {
    expect(parseReportView(JSON.stringify(goodView))?.title).toBe("Revenue by month");
    expect(parseReportView("{not json")).toBeNull();
  });

  it("returns null for anything that is not a drawable view", () => {
    for (const bad of [
      null,
      undefined,
      42,
      "text",
      [],
      {},
      { chart: "bar", table: 3 },
      { chart: { kind: "donut", labels: [], series: [] } },
      { table: { columns: ["A"], rows: [["x", 1]] } },
    ]) {
      expect(parseReportView(bad)).toBeNull();
    }
  });

  it("rejects a chart whose values are not decimal strings or do not line up", () => {
    const wrongLength = {
      ...goodView,
      table: undefined,
      chart: { ...goodView.chart, labels: ["Jan"] },
    };
    expect(parseReportView(wrongLength)).toBeNull();
    const floats = {
      ...goodView,
      table: undefined,
      chart: { ...goodView.chart, series: [{ name: "R", values: [1200, 900.5] }] },
    };
    expect(parseReportView(floats)).toBeNull();
  });

  it("still shows a good table when the chart beside it is bad", () => {
    const view = parseReportView({ ...goodView, chart: { kind: "bar", labels: "x" } });
    expect(view?.chart).toBeUndefined();
    expect(view?.table?.rows).toHaveLength(2);
  });

  it("caps labels, series and rows", () => {
    const labels = Array.from({ length: 80 }, (_, i) => `L${i}`);
    const values = labels.map(() => "1.0000");
    const view = parseReportView({
      title: "Big",
      chart: {
        kind: "line",
        labels,
        series: Array.from({ length: 6 }, (_, i) => ({ name: `S${i}`, values })),
        currency: null,
      },
      table: { columns: ["A"], rows: Array.from({ length: 90 }, (_, i) => [String(i)]) },
    });
    expect(view?.chart?.labels).toHaveLength(60);
    expect(view?.chart?.series).toHaveLength(4);
    expect(view?.chart?.series[0]?.values).toHaveLength(60);
    expect(view?.table?.rows).toHaveLength(50);
  });
});
