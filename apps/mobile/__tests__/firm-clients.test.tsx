import React from "react";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";

import {
  firmApi,
  type Firm,
  type FirmClient,
  type FirmClientSummary,
} from "@finops/api-client";

import {
  asOf,
  clientMatches,
  clientStatus,
  closeWords,
  overdueFigures,
} from "../src/lib/firm";
import { selectWorkspace } from "../src/lib/workspace";
import { ClientsScreen } from "../src/screens/firm/ClientsScreen";
import { FirmInboxScreen } from "../src/screens/firm/FirmInboxScreen";
import { mountScreen, stopQueries } from "../test-support/mount";
import { needItem } from "../test-support/surface-fixtures";

const mockReplace = jest.fn();
const mockPush = jest.fn();
jest.mock("expo-router", () => ({
  useLocalSearchParams: () => ({}),
  useRouter: () => ({
    push: mockPush,
    replace: mockReplace,
    canGoBack: () => true,
  }),
}));
jest.mock("@react-native-async-storage/async-storage", () => {
  const store = new Map<string, string>();
  return {
    getItem: jest.fn(async (key: string) => store.get(key) ?? null),
    setItem: jest.fn(async (key: string, value: string) => {
      store.set(key, value);
    }),
    removeItem: jest.fn(async (key: string) => {
      store.delete(key);
    }),
  };
});
jest.mock("../src/components/shell", () => {
  const { Pressable, Text, View } = jest.requireActual("react-native");
  return {
    ScreenShell: ({
      children,
      headerActions = [],
    }: {
      children: React.ReactNode;
      headerActions?: Array<{ label: string; onPress: () => void }>;
    }) => (
      <View>
        {headerActions.map((action) => (
          <Pressable
            key={action.label}
            accessibilityRole="button"
            accessibilityLabel={action.label}
            onPress={action.onPress}
          >
            <Text>{action.label}</Text>
          </Pressable>
        ))}
        {children}
      </View>
    ),
  };
});
jest.mock("../src/lib/auth", () => ({ readAccessToken: () => "session" }));
jest.mock("../src/lib/workspace", () => ({
  ...jest.requireActual("../src/lib/workspace"),
  selectWorkspace: jest.fn(),
}));

const summary = (
  patch: Partial<FirmClientSummary> = {},
): FirmClientSummary => ({
  needs_you: 0,
  bank_lines_to_review: 0,
  receivables_overdue_count: 0,
  receivables_overdue_total: "0.0000",
  payables_overdue_count: 0,
  payables_overdue_total: "0.0000",
  currency: "INR",
  close_state: null,
  refreshed_at: "2026-12-24T09:30:00Z",
  ...patch,
});

const client = (
  tenant_id: string,
  name: string,
  patch: Partial<FirmClient> = {},
): FirmClient => ({
  tenant_id,
  name,
  highest_role: "FINANCE_MANAGER",
  attached_at: "2026-12-01T00:00:00Z",
  your_role: "FINANCE_MANAGER",
  people: 2,
  summary: summary(),
  ...patch,
});

const CLIENTS: FirmClient[] = [
  client("c1", "Arora Foods", {
    summary: summary({ needs_you: 3, bank_lines_to_review: 12 }),
  }),
  client("c2", "Blue Kite Studio", {
    your_role: "DATA_ENTRY",
    summary: summary({
      receivables_overdue_count: 4,
      receivables_overdue_total: "120000.5000",
      payables_overdue_count: 2,
      payables_overdue_total: "45000.0000",
      close_state: "CLOSED_TO:2026-11-30",
    }),
  }),
  client("c3", "Mehta Steel"),
  client("c4", "Zenith Traders", { your_role: null, summary: null }),
];

const SHAH: Firm = {
  id: "f1",
  name: "Shah & Co",
  firm_role: "PARTNER",
  clients: 4,
};

/** The firm routes, answered from these two tables. */
let firms: Firm[] = [];
let clientsOf: Record<string, FirmClient[] | Error> = {};

beforeEach(() => {
  firms = [SHAH];
  clientsOf = { f1: CLIENTS };
  jest.spyOn(firmApi, "firms").mockImplementation(async () => firms);
  jest.spyOn(firmApi, "clients").mockImplementation(async (firm) => {
    const answer = clientsOf[firm] ?? new Error(`unexpected firm ${firm}`);
    if (answer instanceof Error) throw answer;
    return answer;
  });
});
afterEach(() => {
  stopQueries();
  jest.clearAllMocks();
});

describe("a client's status, in words", () => {
  it("puts work for a person before late money, and both before nothing to do", () => {
    expect(CLIENTS.map(clientStatus)).toEqual([
      "NEEDS_YOU",
      "OVERDUE",
      "UP_TO_DATE",
      "WAITING",
    ]);
    const both = client("c9", "Both", {
      summary: summary({ needs_you: 1, payables_overdue_count: 1 }),
    });
    expect(clientStatus(both)).toBe("NEEDS_YOU");
    expect(clientMatches(both, "NEEDS_YOU")).toBe(true);
    expect(clientMatches(both, "OVERDUE")).toBe(true);
    expect(clientMatches(both, "UP_TO_DATE")).toBe(false);
    // A client not summarised yet is in no status filter.
    expect(clientMatches(CLIENTS[3]!, "UP_TO_DATE")).toBe(false);
    expect(clientMatches(CLIENTS[3]!, "ALL")).toBe(true);
  });

  it("words the close state and the summary's age", () => {
    // The date is written the way the phone writes dates.
    const closed = /^Closed to (30 Nov|Nov 30,) 2026$/;
    expect(closeWords("CLOSED_TO:2026-11-30")).toMatch(closed);
    expect(closeWords("OPEN")).toBe("Books open");
    expect(closeWords(null)).toBeNull();
    // Nothing is claimed from a state this app does not know.
    for (const odd of ["CLOSED", "2026-11-30", "CLOSED_TO:", "SOON"])
      expect(closeWords(odd)).toBeNull();
    expect(
      asOf("2026-12-24T09:30:00Z", new Date("2026-12-26T10:00:00Z")),
    ).toMatch(/^As of (24 Dec|Dec 24)$/);
    expect(asOf("not a date")).toBe("");
  });
});

describe("overdue money", () => {
  it("is one figure for each currency, never added together", () => {
    const rupees = {
      currency: "INR",
      receivables_overdue_count: 1,
      receivables_overdue_total: "500.0000",
      payables_overdue_count: 0,
      payables_overdue_total: "0.0000",
    };
    const figures = overdueFigures(
      summary({
        receivables_overdue_count: 3,
        receivables_overdue_total: "500.0000",
        by_currency: [
          rupees,
          {
            ...rupees,
            currency: "USD",
            receivables_overdue_count: 2,
            receivables_overdue_total: "70.0000",
            payables_overdue_count: 1,
            payables_overdue_total: "9.0000",
          },
        ],
      }),
    );
    expect(figures.map((f) => [f.label, f.total, f.currency])).toEqual([
      ["Receivables overdue (1)", "500.0000", "INR"],
      ["Receivables overdue (2)", "70.0000", "USD"],
      ["Payables overdue (1)", "9.0000", "USD"],
    ]);
  });
});

describe("the firm inbox", () => {
  const waiting = (tenant_id: string, name: string, patch = {}) => ({
    ...needItem({ key: "approval:a1", title: "Approve a bill", ...patch }),
    workspace: { tenant_id, name },
  });
  it("names each row's client, and opens the record in that client's books", async () => {
    jest.spyOn(firmApi, "inbox").mockResolvedValue({
      items: [
        waiting("c1", "Arora Foods", {
          open: { href_kind: "bill", id: "b1" },
        }),
        // The same key in another workspace is another thing.
        waiting("c2", "Blue Kite Studio", { open: null }),
      ],
      next_cursor: null,
      count: 2,
    });
    mountScreen(<FirmInboxScreen />);
    fireEvent.press(
      await screen.findByLabelText("Approve a bill, Arora Foods"),
    );
    expect(selectWorkspace).toHaveBeenLastCalledWith("c1");
    expect(mockPush).toHaveBeenLastCalledWith("/money/bills/b1");
    fireEvent.press(screen.getByLabelText("Approve a bill, Blue Kite Studio"));
    expect(selectWorkspace).toHaveBeenLastCalledWith("c2");
    // With no record of its own it is decided in that workspace's Inbox.
    expect(mockPush).toHaveBeenLastCalledWith("/tasks");
    expect(screen.getByText("2 waiting")).toBeTruthy();
  });

  it("says when nothing waits", async () => {
    jest
      .spyOn(firmApi, "inbox")
      .mockResolvedValue({ items: [], next_cursor: null, count: 0 });
    mountScreen(<FirmInboxScreen />);
    expect(
      await screen.findByText("Nothing waiting in any client"),
    ).toBeTruthy();
  });
});

describe("Clients", () => {
  it("lists each client with the caller's role, its status and its figures", async () => {
    mountScreen(<ClientsScreen />);
    expect(await screen.findByText("Arora Foods")).toBeTruthy();
    expect(firmApi.clients).toHaveBeenCalledWith("f1", expect.anything());
    expect(screen.getByText("Shah & Co · Partner")).toBeTruthy();

    // Role in words, and a status in words on every row.
    expect(screen.getAllByText("Finance manager").length).toBe(2);
    expect(screen.getByText("Data entry")).toBeTruthy();
    expect(screen.getByText("No access")).toBeTruthy();
    expect(screen.getByText("No summary yet")).toBeTruthy();

    // Counts, and exact money through formatMoney.
    expect(screen.getByText("3")).toBeTruthy();
    expect(screen.getByText("12")).toBeTruthy();
    expect(screen.getByText("Receivables overdue (4)")).toBeTruthy();
    expect(screen.getByText("₹1,20,000.50")).toBeTruthy();
    expect(screen.getByText("Payables overdue (2)")).toBeTruthy();
    expect(screen.getByText("₹45,000.00")).toBeTruthy();
    expect(screen.getByText(/^Closed to .*2026 · As of /)).toBeTruthy();
  });

  it("filters by status with counts, and searches by name", async () => {
    mountScreen(<ClientsScreen />);
    await screen.findByText("Arora Foods");
    expect(screen.getByLabelText("All, 4")).toBeTruthy();
    expect(screen.getByLabelText("Up to date, 1")).toBeTruthy();
    expect(screen.getByLabelText("Overdue, 1")).toBeTruthy();

    fireEvent.press(screen.getByLabelText("Needs you, 1"));
    expect(screen.getByText("Arora Foods")).toBeTruthy();
    expect(screen.queryByText("Mehta Steel")).toBeNull();

    fireEvent.press(screen.getByLabelText("All, 4"));
    fireEvent.changeText(screen.getByLabelText("Search clients"), "kite blue");
    expect(screen.getByText("Blue Kite Studio")).toBeTruthy();
    expect(screen.queryByText("Arora Foods")).toBeNull();

    fireEvent.changeText(screen.getByLabelText("Search clients"), "zzz");
    expect(screen.getByText("No matches")).toBeTruthy();
  });

  it("opens a client the caller has a role in, and not one they have none in", async () => {
    mountScreen(<ClientsScreen />);
    await screen.findByText("Arora Foods");
    expect(
      screen.queryByRole("button", { name: /^Zenith Traders/ }),
    ).toBeNull();

    fireEvent.press(screen.getByRole("button", { name: /^Arora Foods/ }));
    expect(selectWorkspace).toHaveBeenCalledWith("c1");
    expect(mockReplace).toHaveBeenCalledWith("/home");
  });

  it("puts a pinned client first", async () => {
    mountScreen(<ClientsScreen />);
    await screen.findByText("Arora Foods");
    fireEvent.press(screen.getByLabelText("Pin Mehta Steel"));
    await screen.findByLabelText("Unpin Mehta Steel");
    const order = screen
      .getAllByTestId(/^client-/)
      .map((node) => node.props.testID);
    expect(order).toEqual(["client-c3", "client-c1", "client-c2", "client-c4"]);
  });

  it("lets a person in several firms switch firm from the header", async () => {
    firms = [
      SHAH,
      { id: "f2", name: "Rao LLP", firm_role: "STAFF", clients: 1 },
    ];
    clientsOf = { f1: CLIENTS, f2: [client("c7", "Lotus Clinics")] };
    mountScreen(<ClientsScreen />);
    await screen.findByText("Arora Foods");
    fireEvent.press(screen.getByLabelText("Switch firm"));
    fireEvent.press(await screen.findByText("Rao LLP"));
    expect(await screen.findByText("Lotus Clinics")).toBeTruthy();
    expect(screen.getByText("Rao LLP · Staff")).toBeTruthy();
    expect(screen.queryByText("Arora Foods")).toBeNull();
  });

  it("offers no firm switch to a person in one firm", async () => {
    mountScreen(<ClientsScreen />);
    await screen.findByText("Arora Foods");
    expect(screen.queryByLabelText("Switch firm")).toBeNull();
  });

  it("says so when the firm has no clients, in the caller's terms", async () => {
    firms = [{ ...SHAH, firm_role: "STAFF", clients: 0 }];
    clientsOf = { f1: [] };
    mountScreen(<ClientsScreen />);
    expect(await screen.findByText("No clients assigned to you")).toBeTruthy();
  });

  it("offers a retry when the list cannot be read", async () => {
    clientsOf = { f1: new Error("offline") };
    mountScreen(<ClientsScreen />);
    await screen.findByText("Couldn’t load clients");
    clientsOf = { f1: CLIENTS };
    fireEvent.press(screen.getByText("Try again"));
    await waitFor(() => expect(screen.getByText("Arora Foods")).toBeTruthy());
  });
});
