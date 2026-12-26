//! Reading a report on the phone, for the days on screen, and handing the same
//! report to somebody else as a file.

import React from "react";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";
import type { BudgetCell, BudgetPeriod } from "@finops/api-client";

import { reportRefusal, shareReport } from "../src/lib/report-file";
import { presetRange } from "../src/lib/report-period";
import {
  periodsSoFar,
  usualBudget,
  varianceWords,
} from "../src/screens/reports/BudgetReport";
import { ReportsScreen } from "../src/screens/reports/ReportsScreen";
import { mountScreen, stopQueries } from "../test-support/mount";
import { StandIn } from "../test-support/stand-in";

jest.mock("expo-router", () => ({
  useRouter: () => ({ push: jest.fn(), canGoBack: () => true }),
}));
jest.mock("../src/components/shell", () => {
  const { Pressable } = jest.requireActual("react-native");
  return {
    ScreenShell: ({
      headerActions = [],
      children,
    }: {
      headerActions?: { label: string; onPress: () => void }[];
      children: React.ReactNode;
    }) => (
      <>
        {headerActions.map((action) => (
          <Pressable
            key={action.label}
            accessibilityLabel={action.label}
            onPress={action.onPress}
          />
        ))}
        {children}
      </>
    ),
  };
});
jest.mock("../src/components/command-sheet", () => ({
  ...jest.requireActual("../src/components/command-sheet"),
  today: () => "2026-12-25",
}));
jest.mock("../src/lib/ui-hooks", () => ({
  ...jest.requireActual("../src/lib/ui-hooks"),
  useActiveTenant: () => "t1",
}));
jest.mock("../src/lib/auth", () => ({
  freshAccessToken: async () => "session",
  readAccessToken: () => "session",
}));
jest.mock("../src/lib/preferences", () => ({
  getPreferences: async () => ({ country: "IN", fiscal_year_start_month: 4 }),
  getEntityProfile: async () => ({ functional_currency: "INR" }),
}));
const mockDownload = jest.fn();
const mockShareFile = jest.fn();
const mockMove = jest.fn();
let mockSaid = "";
jest.mock("expo-file-system/legacy", () => ({
  cacheDirectory: "file:///cache/",
  FileSystemSessionType: { BACKGROUND: 0, FOREGROUND: 1 },
  downloadAsync: (...args: unknown[]) => mockDownload(...args),
  readAsStringAsync: async () => mockSaid,
  deleteAsync: async () => undefined,
  moveAsync: async (moved: unknown) => mockMove(moved),
}));
jest.mock("expo-sharing", () => ({
  shareAsync: (...args: unknown[]) => mockShareFile(...args),
}));

const server = new StandIn();
const asked: string[] = [];
const cell = (over: Partial<BudgetCell> = {}): BudgetCell => ({
  budget: "100.0000",
  actual: "120.0000",
  variance: "20.0000",
  variance_percent: "20.00",
  outcome: "UNFAVOURABLE",
  ...over,
});
const cells = (over: Partial<BudgetCell> = {}) => ({
  periods: [],
  total: cell(over),
});
const PERIODS: BudgetPeriod[] = Array.from({ length: 12 }, (_, i) => {
  const month = `${i < 9 ? 2026 : 2027}-${String(((i + 3) % 12) + 1).padStart(2, "0")}`;
  return {
    period_id: `p${i}`,
    seq: 40 + i,
    name: month,
    start: `${month}-01`,
    end: `${month}-28`,
  };
});

beforeEach(() => {
  jest.clearAllMocks();
  mockSaid = "";
  mockDownload.mockResolvedValue({ status: 200, headers: {} });
  asked.length = 0;
  server.reads = {
    "reporting/income_statement": {
      revenue: {
        name: "Revenue",
        rows: [
          {
            account_number: "4000",
            account_name: "Sales",
            net_balance: "9.0000",
          },
        ],
        total: "9.0000",
      },
      expenses: { name: "Expenses", rows: [], total: "0.0000" },
      net_income: "9.0000",
    },
    "reporting/cash_flow": {
      start: "2026-12-01",
      end: "2026-12-31",
      currency: "INR",
      net_profit: "9.0000",
      operating: {
        lines: [
          {
            account_id: "a1",
            account_number: "1100",
            account_name: "Trade debtors",
            source: "OTHER_BALANCE",
            amount: "-4.0000",
          },
        ],
        total: "5.0000",
      },
      investing: { lines: [], total: "0.0000" },
      financing: { lines: [], total: "0.0000" },
      net_change: "5.0000",
      cash_at_start: "20.0000",
      cash_at_end: "25.0000",
      reconciles: true,
      cash_accounts: [],
      defaulted_accounts: [],
    },
    "reporting/list_budgets": {
      items: [
        {
          budget_id: "bud-1",
          name: "Plan 2026",
          fiscal_year: "2026-27",
          start_date: "2026-04-01",
          end_date: "2027-03-31",
          status: "ACTIVE",
          revision: 2,
        },
      ],
    },
    "reporting/budget_vs_actual": {
      budget_id: "bud-1",
      name: "Plan 2026",
      currency: "INR",
      periods: PERIODS,
      accounts: [
        {
          account_id: "a5",
          account_number: "5100",
          account_name: "Travel",
          account_type: "EXPENSE",
          ...cells(),
        },
      ],
      totals: {
        revenue: cells({ variance: "0.0000", outcome: "ON_BUDGET" }),
        expense: cells(),
        net: cells(),
      },
    },
  };
  server.start(asked);
});
afterEach(() => {
  stopQueries();
  server.stop();
});

describe("the days a report covers", () => {
  it("follow the calendar, and the fiscal year where it starts", () => {
    expect(presetRange("this-month", "2026-12-25", 4)).toEqual({
      start: "2026-12-01",
      end: "2026-12-31",
    });
    expect(presetRange("last-month", "2027-01-05", 4).start).toBe("2026-12-01");
    expect(presetRange("this-quarter", "2027-02-10", 4)).toEqual({
      start: "2027-01-01",
      end: "2027-03-31",
    });
    expect(presetRange("this-fiscal-year", "2027-02-10", 4)).toEqual({
      start: "2026-04-01",
      end: "2027-03-31",
    });
    expect(presetRange("last-fiscal-year", "2026-12-25", 4)).toEqual({
      start: "2025-04-01",
      end: "2026-03-31",
    });
    // February of a leap year, and a year that starts in January.
    expect(presetRange("last-month", "2028-03-31", 1).end).toBe("2028-02-29");
    expect(presetRange("this-fiscal-year", "2026-12-25", 1).start).toBe(
      "2026-01-01",
    );
  });
});

describe("a report as a file", () => {
  it("covers exactly the days on screen", async () => {
    mountScreen(<ReportsScreen />);
    fireEvent.press(await screen.findByLabelText("Share this report"));
    fireEvent.press(screen.getByText("CSV"));
    await waitFor(() => expect(mockShareFile).toHaveBeenCalled());
    const read = asked.find((url) => url.includes("income_statement"))!;
    expect(read).toContain("start=2026-12-01&end=2026-12-31");
    expect(mockDownload.mock.calls[0]![0]).toMatch(
      /\/reporting\/export\?report=income_statement&start=2026-12-01&end=2026-12-31&format=csv$/,
    );
    expect(mockShareFile.mock.calls[0]![1]).toMatchObject({
      mimeType: "text/csv",
    });
  });

  it("keeps the name the server gave it, made safe", async () => {
    mockDownload.mockResolvedValue({
      status: 200,
      headers: {
        "Content-Disposition": 'attachment; filename="../Cash flow 2026.pdf"',
      },
    });
    await shareReport(
      { report: "cash_flow", start: "2026-12-01", end: "2026-12-31" },
      "pdf",
    );
    const uri = "file:///cache/Cash-flow-2026.pdf";
    expect(mockMove).toHaveBeenCalledWith({
      from: "file:///cache/cash_flow.pdf",
      to: uri,
    });
    expect(mockShareFile).toHaveBeenCalledWith(uri, {
      mimeType: "application/pdf",
      UTI: "com.adobe.pdf",
    });
  });

  it("is still offered when a report is opened again", async () => {
    const { client } = mountScreen(<ReportsScreen />);
    // As the app does: what was read is kept for a while.
    client.setDefaultOptions({
      queries: { retry: false, gcTime: Infinity, staleTime: 30_000 },
      mutations: { gcTime: 0 },
    });
    fireEvent.press(await screen.findByLabelText("Cash flow"));
    await screen.findByLabelText("Cash at the end, ₹25.00");
    fireEvent.press(screen.getByLabelText("P&L"));
    await screen.findByLabelText("Net income, ₹9.00");
    // Read before, so on screen at once.
    fireEvent.press(screen.getByLabelText("Cash flow"));
    await screen.findByLabelText("Cash at the end, ₹25.00");
    fireEvent.press(screen.getByLabelText("Share this report"));
    fireEvent.press(screen.getByText("PDF"));
    await waitFor(() =>
      expect(mockDownload.mock.calls[0]![0]).toContain("report=cash_flow&"),
    );
  });

  it("says why there is none, and shares nothing", async () => {
    const request = { report: "trial_balance", start: "a", end: "b" } as const;
    for (const [said, words] of [
      ["export_too_large:max:10000", /shorter period/],
      ["unsupported_glyphs:U+0905", /as CSV/],
      ["nothing_to_export", /nothing in this report/],
    ] as const) {
      mockSaid = JSON.stringify({ error: { message: said } });
      mockDownload.mockResolvedValue({ status: 403, headers: {} });
      const refused = await shareReport(request, "pdf").catch((e) => e);
      expect(reportRefusal(refused)).toMatch(words);
    }
    mockDownload.mockRejectedValue(new Error("offline"));
    const lost = await shareReport(request, "pdf").catch((e) => e);
    expect(reportRefusal(lost)).toBe("Can’t reach the server.");
    expect(mockShareFile).not.toHaveBeenCalled();
  });

  it("is not offered while there is nothing on screen", async () => {
    server.reads["reporting/income_statement"] = {
      revenue: { name: "Revenue", rows: [], total: "0.0000" },
      expenses: { name: "Expenses", rows: [], total: "0.0000" },
      net_income: "0.0000",
    };
    mountScreen(<ReportsScreen />);
    await screen.findByText("Profit & loss");
    expect(screen.queryByLabelText("Share this report") === null).toBe(true);
  });
});

describe("cash flow", () => {
  it("names each total, and ends with the cash there is", async () => {
    mountScreen(<ReportsScreen />);
    fireEvent.press(await screen.findByLabelText("Cash flow"));
    expect(
      await screen.findByLabelText("Net cash from operating activities, ₹5.00"),
    ).toBeTruthy();
    expect(screen.getByLabelText("Net profit, ₹9.00")).toBeTruthy();
    expect(screen.getByLabelText("Cash at the end, ₹25.00")).toBeTruthy();
    expect(screen.getByText(/By accounting date/)).toBeTruthy();
  });
});

describe("a budget against the books", () => {
  it("compares the part of the year that has begun", async () => {
    mountScreen(<ReportsScreen />);
    fireEvent.press(await screen.findByLabelText("Budget"));
    expect((await screen.findAllByText("5100 · Travel")).length).toBe(1);
    // April to December: nine periods of twelve.
    await waitFor(() =>
      expect(asked.some((url) => /from_period=1&to_period=9/.test(url))).toBe(
        true,
      ),
    );
    expect(screen.getByLabelText("To: Dec 2026")).toBeTruthy();
    fireEvent.press(screen.getByLabelText("Share this report"));
    fireEvent.press(screen.getByText("PDF"));
    await waitFor(() =>
      expect(mockDownload.mock.calls[0]![0]).toMatch(
        /report=budget_vs_actual&budget_id=bud-1&from_period=1&to_period=9/,
      ),
    );
  });

  it("says over or under in words, with the server's judgement", () => {
    expect(varianceWords(cell(), "INR")).toBe(
      "Unfavourable: ₹20.00 over (20.00%)",
    );
    expect(
      varianceWords(
        cell({
          variance: "-20.0000",
          outcome: "FAVOURABLE",
          variance_percent: null,
        }),
        "INR",
      ),
    ).toBe("Favourable: ₹20.00 under");
    expect(
      varianceWords(cell({ variance: "0.0000", outcome: "ON_BUDGET" }), "INR"),
    ).toBe("On budget");
  });

  it("starts from the budget in use, over the periods so far", () => {
    const budget = (budget_id: string, status: string, start_date: string) =>
      ({ budget_id, status, start_date, end_date: "2027-03-31" }) as never;
    expect(
      usualBudget(
        [
          budget("old", "RETIRED", "2025-04-01"),
          budget("now", "ACTIVE", "2026-04-01"),
        ],
        "2026-12-25",
      ),
    ).toMatchObject({ budget_id: "now" });
    expect(usualBudget([], "2026-12-25")).toBeUndefined();
    expect(periodsSoFar(PERIODS, "2026-12-25")).toBe(9);
    // A year not begun, or long over, is shown whole.
    expect(periodsSoFar(PERIODS, "2026-01-01")).toBe(12);
    expect(periodsSoFar(PERIODS, "2030-01-01")).toBe(12);
  });
});
