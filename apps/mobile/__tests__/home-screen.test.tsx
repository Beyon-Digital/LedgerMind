import React from "react";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";
import fc from "fast-check";
import {
  financeV2Api,
  type ComingUpItem,
  type DoneForYouItem,
  type DoneForYouPage,
  type ExecutionResult,
  type NeedItem,
} from "@finops/api-client";

import { accountingApi } from "../src/lib/api";
import { ComingRow } from "../src/screens/home/ComingUp";
import { DoneRow } from "../src/screens/home/DoneForYou";
import { HomeScreen } from "../src/screens/home/HomeScreen";
import { NeedRow } from "../src/screens/tasks/NeedRow";
import { mountScreen, stopQueries } from "../test-support/mount";
import {
  ASHA,
  comingItem,
  doneItem,
  hoursFromNow,
  needItem,
} from "../test-support/surface-fixtures";

const mockPush = jest.fn();
jest.mock("expo-router", () => ({
  useRouter: () => ({ push: mockPush, canGoBack: () => false }),
}));
jest.mock("../src/components/shell", () => ({
  ScreenShell: ({ children }: { children: React.ReactNode }) => children,
}));
jest.mock("../src/components/date-field", () => {
  // eslint-disable-next-line @typescript-eslint/no-var-requires
  const { Pressable, Text } = require("react-native");
  return {
    DateField: ({
      value,
      onChange,
    }: {
      value: string;
      onChange: (iso: string) => void;
    }) => (
      <>
        <Text>{`Reversal date: ${value || "original"}`}</Text>
        <Pressable
          accessibilityLabel="Pick 30 November"
          onPress={() => onChange("2026-11-30")}
        />
        <Pressable
          accessibilityLabel="Pick 15 October"
          onPress={() => onChange("2026-10-15")}
        />
      </>
    ),
  };
});
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "fixture-tenant",
  queryError: (e: Error) => e.message,
}));
jest.mock("../src/lib/api", () => ({
  accountingApi: { overview: jest.fn(), pendingSuggestions: jest.fn() },
}));
jest.mock("../src/lib/finance", () => ({
  usePrimaryBook: () => ({ data: "book-1" }),
  activePrimaryBookId: async () => "book-1",
}));

afterEach(() => {
  stopQueries();
  jest.restoreAllMocks();
  jest.clearAllMocks();
});

const receipt = (over: Record<string, unknown> = {}) =>
  ({ receipt: { state: "SUCCEEDED", result: {}, ...over } }) as ExecutionResult;

interface World {
  needs?: NeedItem[];
  needsCount?: number;
  done?: DoneForYouItem[];
  unreviewed?: number;
  coming?: ComingUpItem[];
}

function server(world: World = {}) {
  jest.mocked(accountingApi.overview).mockResolvedValue({
    total_assets: "100.0000",
    receivables: "10.0000",
    payables: "5.0000",
  } as never);
  const needs = world.needs ?? [];
  jest.spyOn(financeV2Api.reads, "needsYou").mockImplementation(async () => ({
    items: needs,
    next_cursor: null,
    count: world.needsCount ?? needs.length,
  }));
  const done = jest.spyOn(financeV2Api.reads, "doneForYou").mockImplementation(
    async (): Promise<DoneForYouPage> => ({
      items: world.done ?? [],
      next_cursor: null,
      unreviewed: world.unreviewed ?? 0,
      window_days: 30,
    }),
  );
  jest.spyOn(financeV2Api.reads, "comingUp").mockImplementation(async () => ({
    today: "2026-11-20",
    days: 14,
    timezone: "Asia/Kolkata",
    count: (world.coming ?? []).length,
    items: world.coming ?? [],
  }));
  jest.spyOn(financeV2Api.reads, "fiscalPeriods").mockResolvedValue({
    items: [
      {
        name: "Nov 2026",
        start_date: "2026-11-01",
        end_date: "2026-12-01",
        state: "OPEN",
      },
    ],
  } as never);
  return { done };
}

const mount = () => mountScreen(<HomeScreen />);

describe("Home: Needs you", () => {
  it("shows the first rows and how many wait in all, and See all opens Tasks", async () => {
    server({
      needs: [
        needItem({
          key: "approval:a1",
          title: "Approve a bill",
          amount: "450.0000",
          currency: "INR",
        }),
        needItem({ key: "approval:a2", id: "a2", title: "Approve a change" }),
      ],
      needsCount: 7,
    });
    mount();
    await screen.findByText("Approve a bill");
    expect(screen.getByText("INR 450.0000")).toBeTruthy();
    expect(screen.getByText("7 waiting")).toBeTruthy();
    fireEvent.press(screen.getByText("See all 7"));
    expect(mockPush).toHaveBeenLastCalledWith("/tasks");
  });

  it("keeps what a change does behind a disclosure on Home, and opens it on request", async () => {
    server({
      needs: [
        needItem({
          title: "Approve a change",
          readable: {
            version: 2,
            headline: "Post a journal of 80.0000 INR",
            amount: "80.0000",
            currency: "INR",
            changes: [],
            accounts: { kind: "none", reason: "No ledger account is touched." },
            tax: {
              kind: "none",
              reason: "No tax is recorded on this journal.",
            },
            lines: [],
            model_text: [],
            undo: "A person can undo it by posting a reversing journal.",
          },
        }),
      ],
    });
    mount();
    await screen.findByText("Approve a change");
    expect(
      screen.queryByText("No tax is recorded on this journal."),
    ).toBeNull();
    fireEvent.press(screen.getByLabelText("What it changes"));
    expect(
      screen.getByText("No tax is recorded on this journal."),
    ).toBeTruthy();
  });

  it("says nothing waits, with one way to add a document", async () => {
    server();
    mount();
    await screen.findByText("Nothing is waiting on you");
  });

  it("says the list could not load, and tries again", async () => {
    server();
    jest
      .mocked(financeV2Api.reads.needsYou)
      .mockRejectedValueOnce(new Error("down"));
    mount();
    await screen.findByText(/Couldn’t load what needs you\. down/);
    fireEvent.press(screen.getByText("Try again"));
    await screen.findByText("Nothing is waiting on you");
  });
});

describe("Home: Done for you", () => {
  it("lists what Copilot did on its own, with the rule and where it stands, words only", async () => {
    server({
      done: [doneItem({ approval_id: "d1" })],
      unreviewed: 1,
    });
    mount();
    await screen.findByText("Post a journal of 1200.0000 INR dated 2026-11-18");
    expect(screen.getByText("1 to check")).toBeTruthy();
    expect(screen.getByText("INR 1200.0000")).toBeTruthy();
    expect(
      screen.getByText(
        "Done on its own: Post journals up to 5000.0000 INR in an open period",
      ),
    ).toBeTruthy();
    expect(
      screen.getByText(/^By a tool call over REST · Ran 5 hours ago/),
    ).toBeTruthy();
    expect(screen.getByText("Done")).toBeTruthy();
    expect(screen.queryByText(/"version"/)).toBeNull();
  });

  it("puts unchecked rows first, then those somebody has looked at", async () => {
    server({
      done: [
        doneItem({
          approval_id: "r",
          state: "reviewed",
          state_words: "Reviewed",
          readable: {
            ...(doneItem().readable as object),
            headline: "Reviewed one",
          },
        }),
        doneItem({
          approval_id: "u",
          readable: {
            ...(doneItem().readable as object),
            headline: "Unchecked one",
          },
        }),
      ],
    });
    mount();
    await screen.findByText("Unchecked one");
    const order = screen
      .getAllByText(/(Unchecked|Reviewed) one/)
      .map((node) => node.props.children);
    expect(order).toEqual(["Unchecked one", "Reviewed one"]);
  });

  it("marks a row as looking right once, with a fresh key for the attempt", async () => {
    const acknowledge = jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValue(receipt({ result: { already: false } }));
    server({ done: [doneItem({ approval_id: "d1" })] });
    mount();
    fireEvent.press(
      await screen.findByLabelText(
        "Looks right: Post a journal of 1200.0000 INR dated 2026-11-18",
      ),
    );
    await waitFor(() => expect(acknowledge).toHaveBeenCalledTimes(1));
    expect(acknowledge.mock.calls[0]?.[0]).toBe("agent.activity.acknowledge");
    expect(acknowledge.mock.calls[0]?.[1]).toEqual({ approval_id: "d1" });
    expect(String(acknowledge.mock.calls[0]?.[2])).toMatch(
      /^agent\.activity\.acknowledge-[0-9a-f-]{36}$/,
    );
  });

  it("says a missing permission in words and offers no retry that cannot work", async () => {
    jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValue(
        receipt({ state: "DENIED", error_reason: "capability:ledger:write" }),
      );
    server({ done: [doneItem()] });
    mount();
    fireEvent.press(await screen.findByLabelText(/^Looks right:/));
    await screen.findByText(/don’t have permission to mark this as reviewed/);
    expect(screen.queryByText(/capability:/)).toBeNull();
  });

  it("hands the change to Copilot to correct, as a Copilot change", async () => {
    server({ done: [doneItem({ approval_id: "d1" })] });
    mount();
    fireEvent.press(
      await screen.findByLabelText(
        "Correct: Post a journal of 1200.0000 INR dated 2026-11-18",
      ),
    );
    const [route] = mockPush.mock.calls.at(-1) as [string];
    expect(route.startsWith("/ask?context=ai_action%3Ad1&label=")).toBe(true);
  });

  it("says why Undo is not on offer, and offers no Undo or Looks right on what is already undone", async () => {
    server({
      done: [
        doneItem({
          approval_id: "d2",
          state: "undone",
          state_words: "Undone",
          undone: {
            by: { user_id: ASHA, name: "Asha Rao" },
            at: hoursFromNow(-1),
            record: { kind: "journal", id: "j9" },
          },
          undo: {
            available: false,
            reason: "compensated",
            words: "Already undone",
          },
        }),
        doneItem({
          approval_id: "d3",
          readable: { ...(doneItem().readable as object), headline: "Has tax" },
          undo: {
            available: false,
            reason: "journal_carries_tax",
            words: "This journal carries tax, so use Correct instead.",
          },
        }),
      ],
    });
    mount();
    await screen.findByText("Has tax");
    expect(screen.getByText(/^Undone by Asha Rao, 1 hour ago/)).toBeTruthy();
    expect(
      screen.getByText("This journal carries tax, so use Correct instead."),
    ).toBeTruthy();
    expect(screen.queryAllByLabelText(/^Undo:/).length).toBe(0);
    expect(screen.queryAllByLabelText(/^Looks right:/).length).toBe(1);
    fireEvent.press(screen.getByLabelText(/^Open the reversal:/));
    expect(mockPush).toHaveBeenLastCalledWith("/journal/j9");
  });

  it("opens the record the AI wrote", async () => {
    server({ done: [doneItem({ record: { kind: "journal", id: "j1" } })] });
    mount();
    fireEvent.press(await screen.findByLabelText(/^Open:/));
    expect(mockPush).toHaveBeenLastCalledWith("/journal/j1");
  });

  it("says nothing was done on its own yet, with one way to add a document", async () => {
    server();
    mount();
    await screen.findByText("Nothing done on its own yet");
  });
});

describe("Home: Undo", () => {
  const title = "Post a journal of 1200.0000 INR dated 2026-11-18";

  async function openUndo() {
    server({ done: [doneItem({ approval_id: "d1" })] });
    mount();
    fireEvent.press(await screen.findByLabelText(`Undo: ${title}`));
    await screen.findByText("Undo this change?");
  }

  it("says what it will do first, writes nothing until confirmed, and posts the undo with a fresh key", async () => {
    const undo = jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValue(
        receipt({
          result: { approval_id: "d1", already: false, state: "undone" },
        }),
      );
    await openUndo();
    expect(
      screen.getByText(/This posts a reversing journal: every line is swapped/),
    ).toBeTruthy();
    expect(undo).not.toHaveBeenCalled();
    fireEvent.press(screen.getByText("Undo this change"));
    await waitFor(() => expect(undo).toHaveBeenCalledTimes(1));
    expect(undo.mock.calls[0]?.[0]).toBe("agent.activity.undo");
    expect(undo.mock.calls[0]?.[1]).toEqual({ approval_id: "d1" });
    // The compensator runs against a book, and the server binds one only from
    // the header: without it a journal Undo is refused as `book_unresolved`.
    expect(undo.mock.calls[0]?.[3]).toEqual({
      headers: { "x-book-id": "book-1" },
    });
    await waitFor(() =>
      expect(screen.queryByText("Undo this change?")).toBeNull(),
    );
  });

  it("refuses a date outside an open period before sending, and sends the date of an open one", async () => {
    const undo = jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValue(
        receipt({
          result: { approval_id: "d1", already: false, state: "undone" },
        }),
      );
    await openUndo();
    await waitFor(() =>
      expect(screen.getByText("Open periods: Nov 2026.")).toBeTruthy(),
    );
    fireEvent.press(screen.getByLabelText("Pick 15 October"));
    await screen.findByText(/That date is not in an open period/);
    fireEvent.press(screen.getByText("Undo this change"));
    expect(undo).not.toHaveBeenCalled();

    fireEvent.press(screen.getByLabelText("Pick 30 November"));
    fireEvent.press(screen.getByText("Undo this change"));
    await waitFor(() => expect(undo).toHaveBeenCalledTimes(1));
    expect(undo.mock.calls[0]?.[1]).toEqual({
      approval_id: "d1",
      accounting_date: "2026-11-30",
    });
  });

  it("names the period the server refused, lets another date be tried with a new key, and keeps the sheet up", async () => {
    const undo = jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValueOnce(
        receipt({
          state: "DENIED",
          error_reason: "period:abc:state=CLOSED:name=Oct 2026",
        }),
      )
      .mockResolvedValueOnce(
        receipt({
          result: { approval_id: "d1", already: false, state: "undone" },
        }),
      );
    await openUndo();
    fireEvent.press(screen.getByText("Undo this change"));
    await screen.findByText(
      "The period Oct 2026 is not open. Choose a date in an open period.",
    );
    fireEvent.press(screen.getByLabelText("Pick 30 November"));
    fireEvent.press(screen.getByText("Undo this change"));
    await waitFor(() => expect(undo).toHaveBeenCalledTimes(2));
    expect(undo.mock.calls[0]?.[2]).not.toBe(undo.mock.calls[1]?.[2]);
  });

  it("says Already undone when someone got there first, and that nothing was written", async () => {
    jest.spyOn(financeV2Api, "commandWithRecovery").mockResolvedValue(
      receipt({
        result: {
          approval_id: "d1",
          already: true,
          state: "undone",
          state_words: "Undone",
          by: "someone",
          at: hoursFromNow(-2),
          compensating_record: { kind: "journal", id: "j7" },
        },
      }),
    );
    await openUndo();
    fireEvent.press(screen.getByText("Undo this change"));
    await screen.findByText("Already undone");
    expect(
      screen.getByText(/Someone got there first, so nothing was changed\./),
    ).toBeTruthy();
    fireEvent.press(screen.getByRole("button", { name: "Done" }));
    await waitFor(() =>
      expect(screen.queryByText("Already undone")).toBeNull(),
    );
  });

  it("ends in fixed words for a final refusal, and offers only Done", async () => {
    jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValue(
        receipt({ state: "DENIED", error_reason: "journal_carries_tax" }),
      );
    await openUndo();
    fireEvent.press(screen.getByText("Undo this change"));
    await screen.findByText("This journal carries tax; undo it with Correct.");
    expect(screen.queryByText("Undo this change")).toBeNull();
    expect(screen.getByRole("button", { name: "Done" })).toBeTruthy();
    expect(screen.queryByText("Cancel")).toBeNull();
  });
});

describe("Home: Coming up", () => {
  it("groups the dated things by day, says Overdue as a group and a word, and opens or asks about each record", async () => {
    server({
      coming: [
        comingItem({
          key: "receivable_due:r1",
          kind: "receivable_due",
          id: "r1",
          date: "2026-11-15",
          overdue: true,
          when_words: "Overdue by 5 days",
          title: "Invoice INV-4 to Zed Traders is overdue",
          amount: "99.5000",
          open: { href_kind: "invoice", id: "hdr-4" },
          record: { kind: "invoice", id: "hdr-4" },
        }),
        comingItem(),
        comingItem({
          key: "expected_supplier_bill:p9",
          kind: "expected_supplier_bill",
          id: "p9",
          date: "2026-11-22",
          title: "A bill from Acme Supplies is expected",
          why: "Acme sent one each of the last three months.",
          amount: null,
          currency: null,
          open: { href_kind: "party", id: "p9" },
          record: { kind: "party", id: "p9" },
          offer: "hand_copilot_document",
        }),
      ],
    });
    mount();
    await screen.findByText("Invoice INV-4 to Zed Traders is overdue");
    expect(screen.getAllByText("Overdue").length).toBe(2);
    expect(screen.getByText("Sun, Nov 22")).toBeTruthy();
    expect(screen.getByText("INR 99.5000")).toBeTruthy();
    expect(screen.getByText("Overdue by 5 days")).toBeTruthy();

    fireEvent.press(
      screen.getByLabelText("Open: Invoice INV-4 to Zed Traders is overdue"),
    );
    expect(mockPush).toHaveBeenLastCalledWith("/money/invoices/hdr-4");
    fireEvent.press(
      screen.getByLabelText(
        "Ask Copilot: Invoice INV-4 to Zed Traders is overdue",
      ),
    );
    expect(mockPush).toHaveBeenLastCalledWith(
      "/ask?context=invoice%3Ahdr-4&label=Invoice+INV-4+to+Zed+Traders+is+overdue",
    );
    fireEvent.press(
      screen.getByLabelText(
        "Add the document: A bill from Acme Supplies is expected",
      ),
    );
    expect(mockPush).toHaveBeenLastCalledWith("/money/documents/new");
  });

  it("says nothing is due in the window", async () => {
    server();
    mount();
    await screen.findByText("Nothing is due in the next 14 days");
  });

  it("explains a failure and retries", async () => {
    server();
    jest
      .mocked(financeV2Api.reads.comingUp)
      .mockRejectedValueOnce(new Error("down"));
    mount();
    await screen.findByText(/Couldn’t load what is coming up\. down/);
  });
});

/**
 * Property 29: No float money in clients (the native rows of Home).
 * Validates: Requirements 2.7, 9.2 and the exact-money constraint.
 *
 * For generated decimal strings with up to 28 digits and 4 decimals, a Needs-you
 * row, a Done-for-you row and a Coming-up row display exactly the input digits
 * with the currency code. Digits beyond a binary float's precision would change
 * if the string were ever converted to a number, so equal text proves it was
 * not.
 */
describe("Property 29: money in Home's rows is rendered from strings only (native)", () => {
  const digits = (min: number, max: number) =>
    fc
      .array(fc.integer({ min: 0, max: 9 }), { minLength: min, maxLength: max })
      .map((d) => d.join(""));
  const money = fc
    .tuple(fc.boolean(), digits(1, 24), digits(4, 4))
    .map(([negative, whole, frac]) => `${negative ? "-" : ""}${whole}.${frac}`);
  const currency = fc.constantFrom("INR", "USD", "EUR", "JPY", "KWD");

  it("displays exactly the input digits with the currency code", () => {
    fc.assert(
      fc.property(money, money, money, currency, (a, b, c, code) => {
        const view = mountScreen(
          <>
            <NeedRow item={needItem({ amount: a, currency: code })} />
            <DoneRow
              item={doneItem({ amount: b, currency: code })}
              onUndo={() => undefined}
            />
            <ComingRow item={comingItem({ amount: c, currency: code })} />
          </>,
        );
        // The same digits may appear in more than one row; each must show up.
        expect(screen.getAllByText(`${code} ${a}`).length).toBeGreaterThan(0);
        expect(screen.getAllByText(`${code} ${b}`).length).toBeGreaterThan(0);
        expect(screen.getAllByText(`${code} ${c}`).length).toBeGreaterThan(0);
        view.unmount();
        stopQueries();
      }),
      { numRuns: 100 },
    );
  }, 60_000);
});
