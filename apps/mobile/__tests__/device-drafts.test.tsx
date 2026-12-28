//! Expenses and invoices kept on the phone while the server is out of reach:
//! nothing goes out by itself, and a try whose answer was lost is never sent as
//! a second one.

import React from "react";
import { Alert, type AlertButton } from "react-native";
import { act, fireEvent, screen, waitFor } from "@testing-library/react-native";
import { ApiError } from "@finops/api-client";

import {
  countDeviceDrafts,
  forgetDeviceDrafts,
  keepDeviceDraft,
  listDeviceDrafts,
  removeDeviceDraft,
  unreachable,
  type ExpenseDraft,
} from "../src/lib/device-drafts";
import { CommandRefused, recordExpense } from "../src/lib/standard";
import { QuickExpenseScreen } from "../src/screens/expenses/QuickExpenseScreen";
import { InvoiceNewScreen } from "../src/screens/money/InvoiceNewScreen";
import { listCommercialContacts } from "../src/screens/money/api";
import { mountScreen, stopQueries } from "../test-support/mount";

const mockFiles = new Set<string>();
let mockHome = "file:///documents/";
jest.mock("expo-file-system/legacy", () => ({
  get documentDirectory() {
    return mockHome;
  },
  makeDirectoryAsync: jest.fn(async () => undefined),
  copyAsync: jest.fn(async ({ to }: { to: string }) => {
    mockFiles.add(to);
  }),
  deleteAsync: jest.fn(async (uri: string) => {
    mockFiles.delete(uri);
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
const token = (sub: string) =>
  `h.${Buffer.from(JSON.stringify({ sub })).toString("base64url")}.s`;
let mockToken = "";
jest.mock("../src/lib/auth", () => ({
  readAccessToken: () => mockToken,
  freshAccessToken: async () => mockToken,
}));
const mockBack = jest.fn();
const mockReplace = jest.fn();
jest.mock("expo-router", () => ({
  useRouter: () => ({
    back: mockBack,
    push: jest.fn(),
    replace: mockReplace,
    canGoBack: () => true,
  }),
  useLocalSearchParams: () => ({}),
}));
jest.mock("../src/components/shell", () => ({
  ScreenShell: ({ children }: { children: React.ReactNode }) => children,
}));
jest.mock("../src/lib/ui-hooks", () => ({
  ...jest.requireActual("../src/lib/ui-hooks"),
  useActiveTenant: () => "t1",
}));
jest.mock("../src/lib/finance", () => ({
  usePrimaryBook: () => ({ data: "book-1" }),
}));
jest.mock("../src/lib/standard-hooks", () => ({
  useTaxName: () => "GST",
  useBankSummaries: () => ({
    data: [
      {
        bank_account_id: "b1",
        display_name: "Current",
        currency: "INR",
        status: "ACTIVE",
        book_balance: "1.0000",
        funding_account_id: null,
      },
    ],
  }),
}));
jest.mock("../src/lib/pickers", () => ({
  useChart: () => ({ data: [] }),
  accountOptions: () => [{ value: "a1", label: "Travel" }],
  usePartyOptions: () => [],
}));
jest.mock("../src/screens/money/api", () => ({
  ...jest.requireActual("../src/screens/money/api"),
  listCommercialContacts: jest.fn(),
  getEntityProfile: jest.fn(async () => null),
}));
jest.mock("../src/lib/standard", () => ({
  ...jest.requireActual("../src/lib/standard"),
  recordExpense: jest.fn(),
}));
const record = jest.mocked(recordExpense);

const taxi = (patch: Partial<ExpenseDraft> = {}): ExpenseDraft => ({
  kind: "expense",
  amount: "250",
  date: "2026-12-20",
  bankId: "b1",
  accountId: "a1",
  vendorId: "",
  memo: "Taxi",
  receipt: null,
  attempt: null,
  ...patch,
});
const lost = new ApiError(0, "network", "Can't reach the server.");

beforeEach(async () => {
  mockToken = token("asha");
  await forgetDeviceDrafts();
  mockToken = token("ben");
  await forgetDeviceDrafts();
  mockToken = token("asha");
  mockFiles.clear();
  mockHome = "file:///documents/";
});
afterEach(() => {
  stopQueries();
  jest.clearAllMocks();
  jest.restoreAllMocks();
});

describe("a draft on this phone", () => {
  it("belongs to one workspace and one person", async () => {
    await keepDeviceDraft("t1", taxi());
    expect(await listDeviceDrafts("t1")).toHaveLength(1);
    expect(await listDeviceDrafts("t2")).toEqual([]);
    mockToken = token("ben");
    expect(await listDeviceDrafts("t1")).toEqual([]);
    await forgetDeviceDrafts();
    mockToken = token("asha");
    expect(await countDeviceDrafts()).toBe(1);
  });

  it("moves its photo out of the cache, and deletes it with the draft", async () => {
    const id = await keepDeviceDraft(
      "t1",
      taxi({
        receipt: { file: { uri: "file:///cache/x.jpg", name: "x.jpg" } },
      }),
    );
    const [draft] = await listDeviceDrafts("t1");
    const kept = (draft!.values as ExpenseDraft).receipt!.file.uri;
    expect(kept).toBe(`file:///documents/drafts/${id}.jpg`);
    expect(mockFiles.has(kept)).toBe(true);
    await removeDeviceDraft(id);
    expect(mockFiles.size).toBe(0);
    expect(await listDeviceDrafts("t1")).toEqual([]);
  });

  it("still finds its photo after an update moves the app's folder", async () => {
    const id = await keepDeviceDraft(
      "t1",
      taxi({
        receipt: { file: { uri: "file:///cache/x.jpg", name: "x.jpg" } },
      }),
    );
    mockHome = "file:///moved/";
    const [draft] = await listDeviceDrafts("t1");
    expect((draft!.values as ExpenseDraft).receipt!.file.uri).toBe(
      `file:///moved/drafts/${id}.jpg`,
    );
  });

  it("is replaced, not repeated, when it is kept again", async () => {
    const id = await keepDeviceDraft("t1", taxi());
    await keepDeviceDraft("t1", taxi({ amount: "300" }), id);
    const all = await listDeviceDrafts("t1");
    expect(all.map((d) => (d.values as ExpenseDraft).amount)).toEqual(["300"]);
  });

  it("is not kept for nobody once the session has ended", async () => {
    mockToken = "";
    await expect(keepDeviceDraft("t1", taxi())).rejects.toThrow();
  });

  it("is offered for a lost connection, never for a refusal", () => {
    expect(unreachable(lost)).toBe(true);
    expect(unreachable(new ApiError(503, "server", "down"))).toBe(true);
    expect(unreachable(new ApiError(409, "conflict", "no"))).toBe(false);
    expect(unreachable(new CommandRefused("PERIOD_CLOSED"))).toBe(false);
    expect(unreachable(null)).toBe(false);
  });
});

describe("an expense with no connection", () => {
  it("is kept, sent only when the person saves it, and once", async () => {
    record.mockRejectedValueOnce(lost);
    const first = mountScreen(<QuickExpenseScreen />);
    fireEvent.changeText(screen.getByLabelText("Amount"), "250");
    fireEvent.press(screen.getByText("Continue"));
    fireEvent.changeText(screen.getByLabelText("Memo"), "Taxi");
    fireEvent.press(screen.getByLabelText(/^Category/));
    fireEvent.press(screen.getByText("Travel"));
    fireEvent.press(screen.getByText("Save expense"));
    fireEvent.press(await screen.findByText("Keep on this phone"));
    await waitFor(() => expect(mockBack).toHaveBeenCalled());
    const firstKey = record.mock.calls[0]![1];
    first.unmount();

    // Opening the form again sends nothing.
    record.mockResolvedValue({} as never);
    mountScreen(<QuickExpenseScreen />);
    const waiting = await screen.findByText("Taxi");
    expect(record).toHaveBeenCalledTimes(1);

    fireEvent.press(waiting);
    expect(screen.getByLabelText("Amount").props.value).toBe("250");
    expect(record).toHaveBeenCalledTimes(1);

    fireEvent.press(screen.getByText("Continue"));
    expect(screen.getByLabelText("Memo").props.value).toBe("Taxi");
    expect(record).toHaveBeenCalledTimes(1);
    fireEvent.press(screen.getByText("Save expense"));
    await waitFor(() => expect(record).toHaveBeenCalledTimes(2));
    // The first try may have been recorded: the same key finds it again.
    expect(record.mock.calls[1]![1]).toBe(firstKey);
    expect(record.mock.calls[1]![0]).toEqual(record.mock.calls[0]![0]);
    await waitFor(async () => expect(await countDeviceDrafts()).toBe(0));
  });

  it("offers nothing to keep when the server refused it", async () => {
    record.mockRejectedValueOnce(new CommandRefused("PERIOD_CLOSED"));
    mountScreen(<QuickExpenseScreen />);
    fireEvent.changeText(screen.getByLabelText("Amount"), "250");
    fireEvent.press(screen.getByText("Continue"));
    fireEvent.press(screen.getByLabelText(/^Category/));
    fireEvent.press(screen.getByText("Travel"));
    fireEvent.press(screen.getByText("Save expense"));
    await waitFor(() => expect(record).toHaveBeenCalledTimes(1));
    await act(async () => undefined);
    expect(screen.queryByText("Keep on this phone")).toBeNull();
  });

  it("is deleted from the phone only after a confirmation", async () => {
    await keepDeviceDraft("t1", taxi());
    const alert = jest.spyOn(Alert, "alert").mockImplementation(() => {});
    mountScreen(<QuickExpenseScreen />);
    fireEvent.press(await screen.findByLabelText("Delete Taxi"));
    expect(await countDeviceDrafts()).toBe(1);
    const buttons = alert.mock.calls[0]![2] as AlertButton[];
    act(() => buttons[1]!.onPress?.());
    await waitFor(async () => expect(await countDeviceDrafts()).toBe(0));
  });
});

describe("an invoice with no connection", () => {
  it("can be written down without the customers, kept, and opened later", async () => {
    jest.mocked(listCommercialContacts).mockRejectedValue(lost);
    const first = mountScreen(<InvoiceNewScreen />);
    // Every step can be left empty: it is only being written down.
    for (const question of [
      "Who is it for?",
      "What are the terms?",
      "What are you charging for?",
    ]) {
      await screen.findByText(question);
      fireEvent.press(await screen.findByText("Continue"));
    }
    const memo = await screen.findByPlaceholderText("March services, PO 4471…");
    expect(screen.queryByText("Keep on this phone") === null).toBe(true);
    fireEvent.changeText(memo, "January retainer");
    fireEvent.press(await screen.findByText("Keep on this phone"));
    await waitFor(() =>
      expect(mockReplace).toHaveBeenCalledWith("/money/incoming"),
    );
    expect(await listDeviceDrafts("t1")).toMatchObject([
      { values: { kind: "invoice", memo: "January retainer" } },
    ]);
    first.unmount();

    mountScreen(<InvoiceNewScreen />);
    fireEvent.press(await screen.findByText("January retainer"));
    fireEvent.press(
      await screen.findByLabelText("Memo. Memo: January retainer. Change"),
    );
    expect(
      screen.getByPlaceholderText("March services, PO 4471…").props.value,
    ).toBe("January retainer");
    // Opening it is not sending it: it is still on the phone.
    expect(await countDeviceDrafts()).toBe(1);
  });
});
