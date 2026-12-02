import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";

import { ReportBlock } from "./ReportBlock";
import { Thread } from "./Thread";
import { parseReportView, type ReportView } from "./report-view";
import { toSteps, toThread, type ThreadEntry } from "./thread-model";

const raw = {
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
const view = parseReportView(raw) as ReportView;

afterEach(() => vi.restoreAllMocks());

describe("ReportBlock", () => {
  it("draws the chart, with the table closed behind a disclosure", async () => {
    const user = userEvent.setup();
    render(<ReportBlock view={view} />);
    expect(screen.getByRole("img", { name: /Bar chart with 2 points/ })).toBeVisible();
    const toggle = screen.getByRole("button", { name: "Table, 2 rows" });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("region", { name: "Revenue by month, table" })).toBeNull();
    await user.click(toggle);
    const region = screen.getByRole("region", { name: "Revenue by month, table" });
    expect(within(region).getByRole("cell", { name: "₹1,200.00" })).toBeVisible();
  });

  it("opens the table when there is no chart", () => {
    const tableOnly: ReportView = {
      source: view.source,
      title: view.title,
      rowCount: view.rowCount,
      ...(view.table ? { table: view.table } : {}),
    };
    render(<ReportBlock view={tableOnly} />);
    expect(screen.queryByRole("img")).toBeNull();
    expect(screen.getByRole("region", { name: "Revenue by month, table" })).toBeVisible();
  });

  it("says how many rows were kept when the report has more", () => {
    render(<ReportBlock view={{ ...view, rowCount: 120 }} />);
    expect(screen.getByRole("button", { name: "Table, first 2 of 120 rows" })).toBeVisible();
  });

  it("downloads the table as a CSV file", async () => {
    const user = userEvent.setup();
    const created: Blob[] = [];
    Object.assign(URL, {
      createObjectURL: vi.fn((blob: Blob) => {
        created.push(blob);
        return "blob:report";
      }),
      revokeObjectURL: vi.fn(),
    });
    const click = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => {});
    render(<ReportBlock view={view} />);
    await user.click(screen.getByRole("button", { name: "Download CSV" }));
    expect(click).toHaveBeenCalledOnce();
    expect(created).toHaveLength(1);
    const text = await new Promise<string>((resolve) => {
      const reader = new FileReader();
      reader.onload = () => resolve(String(reader.result));
      reader.readAsText(created[0] as Blob);
    });
    expect(text).toBe("Month,Revenue\r\nJan,1200.0000\r\nFeb,900.5000\r\n");
  });
});

const answer = (steps: Extract<ThreadEntry, { kind: "assistant" }>["steps"]): ThreadEntry => ({
  kind: "assistant",
  id: "a-1",
  text: "Here is the report.",
  state: "complete",
  steps,
  sources: [],
});

const step = (over: Record<string, unknown> = {}) => ({
  id: "t-1",
  operation: "build_report",
  title: "Report",
  status: "done" as const,
  statusWords: "Completed",
  note: "",
  ...over,
});

describe("the report step in the thread", () => {
  it("renders a chart from a view on the step", () => {
    render(<Thread busy={false} entries={[answer([step({ view })])]} />);
    expect(screen.getByRole("button", { name: /Report Completed/ })).toBeVisible();
    expect(screen.getByRole("region", { name: "Revenue by month" })).toBeVisible();
    expect(screen.getByRole("img", { name: /Bar chart/ })).toBeVisible();
  });

  it("draws a chart from a tool.completed event's view", () => {
    const steps = toSteps(
      [
        {
          sequence: 1,
          event_type: "tool.completed",
          data: { tool_call_id: "c1", name: "build_report", status: "completed", view: raw },
        },
      ],
      "run-1",
      false,
    );
    render(<Thread busy={false} entries={[answer(steps)]} />);
    expect(screen.getByRole("img", { name: /Bar chart/ })).toBeVisible();
  });

  it("ignores a malformed view and shows the ordinary tool step", () => {
    const steps = toSteps(
      [
        {
          sequence: 1,
          event_type: "tool.completed",
          data: {
            tool_call_id: "c1",
            name: "build_report",
            status: "completed",
            view: { chart: { kind: "bar", labels: [1], series: "x" }, table: { columns: 3 } },
          },
        },
      ],
      "run-1",
      false,
    );
    expect(steps[0]?.view).toBeUndefined();
    render(<Thread busy={false} entries={[answer(steps)]} />);
    expect(screen.getByRole("button", { name: /Report Completed/ })).toBeVisible();
    expect(screen.queryByRole("img")).toBeNull();
    expect(document.querySelector("[data-slot=report-block]")).toBeNull();
  });

  it("brings the chart back from a stored tool result when the conversation reloads", () => {
    const entries = toThread({
      messages: [
        {
          id: "m-1",
          conversation_id: "c",
          run_id: "run-1",
          role: "tool",
          content: { type: "tool_result", tool_call_id: "c1", name: "build_report", result: raw },
          context_refs: [],
          attachment_ids: [],
          model_id: null,
          created_at: "2026-10-18T00:00:00+00:00",
        },
        {
          id: "m-2",
          conversation_id: "c",
          run_id: "run-1",
          role: "assistant",
          content: "Revenue fell in February.",
          context_refs: [],
          attachment_ids: [],
          model_id: null,
          created_at: "2026-10-18T00:00:01+00:00",
        },
      ],
      liveRunId: null,
      runStatus: undefined,
      runError: null,
      streamEvents: [],
      streamTerminal: true,
      running: false,
    });
    expect(entries).toHaveLength(1);
    const first = entries[0];
    expect(first?.kind === "assistant" && first.steps[0]?.view?.title).toBe("Revenue by month");
    render(<Thread busy={false} entries={entries} />);
    expect(screen.getByRole("img", { name: /Bar chart/ })).toBeVisible();
  });
});
