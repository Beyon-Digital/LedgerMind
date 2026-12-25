//! GST returns on the phone: read, never changed.

import React from "react";
import { fireEvent, screen } from "@testing-library/react-native";
import type { GstCalendarReturn } from "@finops/api-client";

import {
  headWords,
  inOrder,
  periodName,
  problemWords,
  waitingBills,
  whenWords,
} from "../src/lib/gst-filing";
import { GstReturnDetailScreen } from "../src/screens/tax/GstReturnDetailScreen";
import { GstReturnsScreen } from "../src/screens/tax/GstReturnsScreen";
import { mountScreen, stopQueries } from "../test-support/mount";
import { StandIn } from "../test-support/stand-in";

const mockPush = jest.fn();
let mockParams: Record<string, string> = {};
jest.mock("expo-router", () => ({
  useRouter: () => ({ push: mockPush, canGoBack: () => true }),
  useLocalSearchParams: () => mockParams,
}));
jest.mock("../src/components/shell", () => ({
  ScreenShell: ({ children }: { children: React.ReactNode }) => children,
}));
jest.mock("../src/lib/ui-hooks", () => ({
  ...jest.requireActual("../src/lib/ui-hooks"),
  useActiveTenant: () => "t1",
}));

const item = (over: Partial<GstCalendarReturn> = {}): GstCalendarReturn => ({
  form: "GSTR3B",
  period: "2026-11",
  period_start: "2026-11",
  period_months: 1,
  starts_on: "2026-11-01",
  ends_on: "2026-11-30",
  due_on: "2026-12-20",
  status: "OVERDUE",
  reason: null,
  latest_version: null,
  filing: null,
  settlement: null,
  ...over,
});
const filed = item({
  form: "GSTR1",
  status: "FILED",
  due_on: "2026-12-11",
  latest_version: {
    version: 1,
    prepared_at: "2026-12-05T00:00:00Z",
    blocking: 0,
    warnings: 1,
  },
  filing: {
    version: 1,
    arn: "AA2712260000001",
    filed_on: "2026-12-10",
    recorded_at: "2026-12-10T00:00:00Z",
  },
});
const own = (id: string, returns: GstCalendarReturn[]) => ({
  registration_id: id,
  gstin: `GSTIN-${id}`,
  preferences: {
    version: 0,
    frequency: "MONTHLY",
    effective_from: null,
    is_default: true,
  },
  returns,
});
const heads = (igst = "0.0000", cgst = "0.0000", sgst = "0.0000") => ({
  igst,
  cgst,
  sgst,
});
const row = (over = {}) => ({
  outcome: "WAITING_FOR_SUPPLIER",
  header_id: "h1",
  book_number: "BILL-1",
  supplier: "Acme Supplies",
  reference: { number: "AS-77", date: "2026-10-04" },
  kind: "INVOICE",
  books: heads("0.0000", "90.0000", "90.0000"),
  claim_by: "2027-11-30",
  claimed: heads(),
  ...over,
});
const statement = (rows: unknown[], waiting: number, all = rows.length) => ({
  counts: waiting ? { WAITING_FOR_SUPPLIER: waiting } : {},
  row_count: all,
  rows,
});

const server = new StandIn();
const asked: string[] = [];
beforeEach(() => {
  mockPush.mockClear();
  mockParams = {};
  asked.length = 0;
  server.sent = [];
  server.reads = { "tax/gstr2b": statement([], 0) };
  server.start(asked);
});
afterEach(() => {
  stopQueries();
  server.stop();
});

describe("in words", () => {
  it("names a month and a quarter, and when each is due", () => {
    expect(periodName(item())).toBe("Nov 2026");
    expect(periodName({ period_start: "2026-10", period_months: 3 })).toBe(
      "Oct to Dec 2026",
    );
    expect(whenWords(item())).toBe("Due Dec 20, 2026");
    expect(whenWords(filed)).toBe("Filed Dec 10, 2026");
    expect(whenWords(item({ due_on: null, reason: "due_rule_missing" }))).toBe(
      "No due date is known",
    );
    expect(problemWords({ blocking: 2, warnings: 1 })).toBe(
      "2 to fix · 1 to check",
    );
    expect(problemWords({ blocking: 0, warnings: 0 })).toBeNull();
  });

  it("keeps each head of tax apart", () => {
    expect(headWords(heads("0.0000", "90.0000", "90.5000"))).toBe(
      "CGST ₹90.00 · SGST ₹90.50",
    );
    expect(headWords(heads())).toBe("₹0.00");
  });

  it("puts what is due first at the top, and one without a day last", () => {
    const none = item({ due_on: null, period: "x" });
    const next = item({ due_on: "2027-01-20", status: "NOT_DUE" });
    const { open, filed: done } = inOrder([none, next, filed, item()]);
    expect(open.map((r) => r.due_on)).toEqual([
      "2026-12-20",
      "2027-01-20",
      null,
    ]);
    expect(done).toEqual([filed]);
  });
});

describe("the calendar", () => {
  it("says what is due, what was filed, and opens one", async () => {
    server.reads["tax/calendar"] = {
      today: "2026-12-25",
      registrations: [
        own("r1", [
          filed,
          item({
            latest_version: {
              version: 2,
              prepared_at: "2026-12-15T00:00:00Z",
              blocking: 2,
              warnings: 0,
            },
          }),
        ]),
      ],
    };
    server.reads["tax/gstr2b"] = statement(
      [row(), row({ outcome: "MATCHED", supplier: "Matched Ltd" })],
      1,
    );
    mountScreen(<GstReturnsScreen />);
    expect(await screen.findByText("Overdue")).toBeTruthy();
    expect(screen.getByText("Due Dec 20, 2026 · 2 to fix")).toBeTruthy();
    // Settled now: what was found in it is not a thing to do.
    expect(screen.getByText("Filed Dec 10, 2026")).toBeTruthy();
    // One registration needs no name.
    expect(screen.queryByText("GSTIN-r1") === null).toBe(true);
    expect(await screen.findByText("Acme Supplies")).toBeTruthy();
    expect(screen.getByText("CGST ₹90.00 · SGST ₹90.00")).toBeTruthy();
    expect(screen.getByText("AS-77 · Claim by Nov 30, 2027")).toBeTruthy();
    expect(screen.queryByText("Matched Ltd") === null).toBe(true);
    expect(asked.find((url) => url.includes("gstr2b"))).toContain(
      "registration_id=r1&period=2026-12",
    );
    fireEvent.press(screen.getByText("GSTR-3B · Nov 2026"));
    expect(mockPush).toHaveBeenCalledWith({
      pathname: "/tax/return",
      params: {
        registration_id: "r1",
        form: "GSTR3B",
        period_start: "2026-11",
        period_months: "1",
      },
    });
    expect(server.sent).toHaveLength(0);
  });

  it("tells several GSTINs apart, and says when there is none", async () => {
    server.reads["tax/calendar"] = {
      today: "2026-12-25",
      registrations: [own("r1", [item()]), own("r2", [item()])],
    };
    const two = mountScreen(<GstReturnsScreen />);
    expect(await screen.findByText("GSTIN-r1")).toBeTruthy();
    expect(screen.getByText("GSTIN-r2")).toBeTruthy();
    two.unmount();
    stopQueries();
    server.reads["tax/calendar"] = { today: "2026-12-25", registrations: [] };
    mountScreen(<GstReturnsScreen />);
    expect(await screen.findByText("No GST registration")).toBeTruthy();
  });
});

describe("bills waiting for the supplier", () => {
  it("are found past the first page, soonest last day first", async () => {
    server.reads["tax/gstr2b"] = (_: unknown, url: URL) =>
      url.searchParams.get("offset") === "0"
        ? statement([row({ claim_by: "2027-11-30" })], 2, 501)
        : statement([row({ claim_by: "2026-12-31" })], 2, 501);
    const found = await waitingBills("r1", "2026-12");
    expect(found.total).toBe(2);
    expect(found.rows.map((r) => r.claim_by)).toEqual([
      "2026-12-31",
      "2027-11-30",
    ]);
    expect(asked).toHaveLength(2);
  });
});

describe("one return", () => {
  const prepared = (over = {}) => ({
    registration_id: "r1",
    gstin: "GSTIN-r1",
    form: "GSTR3B",
    period: "2026-11",
    period_start: "2026-11",
    period_months: 1,
    version: { version: 2 },
    nil: false,
    sections: [],
    exceptions: [
      {
        severity: "BLOCKING",
        code: "x",
        reference: "BILL-9",
        message: "This bill has no supplier invoice number.",
      },
    ],
    exception_counts: { blocking: 1, warnings: 3 },
    conditions: { due_on: "2026-12-20", stale: false },
    filing: null,
    settlement: null,
    liability: {
      output_tax: heads("0.0000", "900.0000", "900.0000"),
      reverse_charge: heads(),
      net_credit: heads("0.0000", "300.0000", "300.0000"),
      cash: heads("0.0000", "600.0000", "600.0000"),
      closing_credit: heads(),
    },
    not_ready: ["sales_not_confirmed", "blocking_exceptions"],
    ready_to_export: false,
    ...over,
  });
  beforeEach(() => {
    mockParams = {
      registration_id: "r1",
      form: "GSTR3B",
      period_start: "2026-11",
      period_months: "1",
    };
  });

  it("says what is left, what is wrong and what it comes to", async () => {
    server.reads["tax/return"] = prepared();
    mountScreen(<GstReturnDetailScreen />);
    expect(await screen.findByText("Nov 2026")).toBeTruthy();
    expect(screen.getByText("Prepared")).toBeTruthy();
    expect(
      screen.getByText("Confirm that every sale is recorded"),
    ).toBeTruthy();
    expect(screen.getByText("To fix · BILL-9")).toBeTruthy();
    expect(screen.getByText("3 more on the web")).toBeTruthy();
    expect(screen.getByText("CGST ₹600.00 · SGST ₹600.00")).toBeTruthy();
  });

  it("asks nothing more of a filed one, but says when the books moved", async () => {
    server.reads["tax/return"] = prepared({
      filing: { arn: "AA2712260000001", filed_on: "2026-12-18" },
      conditions: { due_on: "2026-12-20", stale: true },
      not_ready: ["stale"],
    });
    mountScreen(<GstReturnDetailScreen />);
    expect(await screen.findByText("AA2712260000001")).toBeTruthy();
    expect(screen.queryByText("Left to do") === null).toBe(true);
    expect(
      screen.getByText("The books changed after this was filed."),
    ).toBeTruthy();
  });

  it("says when nobody has prepared it", async () => {
    server.reads["tax/return"] = {
      ...prepared(),
      version: null,
      not_ready: ["not_prepared"],
    };
    mountScreen(<GstReturnDetailScreen />);
    expect(await screen.findByText("Not prepared yet")).toBeTruthy();
  });
});
