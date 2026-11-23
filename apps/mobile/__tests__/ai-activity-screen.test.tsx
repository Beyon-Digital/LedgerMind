import React from "react";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";
import {
  financeV2Api,
  type AiActivityEntry,
  type AiActivityParams,
  type ExecutionResult,
} from "@finops/api-client";

import { AiActivityScreen } from "../src/screens/copilot/AiActivityScreen";
import { mountScreen, stopQueries } from "../test-support/mount";
import { activityEntry } from "../test-support/surface-fixtures";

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
      placeholder,
      onChange,
    }: {
      value: string;
      placeholder: string;
      onChange: (iso: string) => void;
    }) => (
      <>
        <Text>{`${placeholder}: ${value || "none"}`}</Text>
        <Pressable
          accessibilityLabel={`Set ${placeholder} to 20 November`}
          onPress={() => onChange("2026-11-20")}
        />
        <Pressable
          accessibilityLabel={`Set ${placeholder} to 10 November`}
          onPress={() => onChange("2026-11-10")}
        />
      </>
    ),
  };
});
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "fixture-tenant",
  queryError: (e: Error) => e.message,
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

/** The server's read over a list: the filters, a cursor that is an offset, and an
 * optional scan limit that makes a rare filter answer a short page with a
 * cursor, as the server does. */
function log(entries: AiActivityEntry[], scan: number | null = null) {
  const reads: AiActivityParams[] = [];
  const spy = jest
    .spyOn(financeV2Api.reads, "aiActivity")
    .mockImplementation(async (params = {}) => {
      reads.push(params);
      const day = (entry: AiActivityEntry) => entry.at.slice(0, 10);
      const matches = (entry: AiActivityEntry) =>
        (!params.outcome || entry.outcome === params.outcome) &&
        (!params.channel || entry.channel === params.channel) &&
        (!params.from || day(entry) >= params.from) &&
        (!params.to || day(entry) <= params.to);
      const limit = params.limit ?? 25;
      const start = params.cursor ? Number(params.cursor) : 0;
      const items: AiActivityEntry[] = [];
      let at = start;
      while (
        at < entries.length &&
        at - start < (scan ?? entries.length) &&
        items.length < limit
      ) {
        const entry = entries[at] as AiActivityEntry;
        if (matches(entry)) items.push(entry);
        at += 1;
      }
      return {
        items,
        next_cursor: at < entries.length ? String(at) : null,
      };
    });
  jest.spyOn(financeV2Api.reads, "fiscalPeriods").mockResolvedValue({
    items: [],
  } as never);
  return { reads, spy };
}

const mount = () => mountScreen(<AiActivityScreen />);
const receipt = (over: Record<string, unknown> = {}) =>
  ({ receipt: { state: "SUCCEEDED", result: {}, ...over } }) as ExecutionResult;

const held = (id: string) =>
  activityEntry({
    key: `approval:${id}`,
    approval_id: id,
    headline: `Held ${id}`,
    outcome: "held",
    outcome_words: "Held and waiting",
    rule: null,
    record: null,
    ran_at: null,
    undo: null,
    channel: "MCP",
    channel_words: "an MCP tool",
  });

describe("AI activity on the phone", () => {
  it("lists every attempt with its outcome in words, amount, channel and when", async () => {
    log([
      activityEntry({ headline: "Post a journal of 1200.0000 INR" }),
      held("h1"),
      activityEntry({
        key: "tool:t1",
        kind: "tool",
        approval_id: null,
        audit_id: "t1",
        headline: "Enable a tax pack",
        amount: null,
        currency: null,
        channel: null,
        channel_words: "a tool call",
        outcome: "changed_without_review",
        outcome_words: "Changed without review",
        note: "Outcome not recorded",
        rule: null,
        record: null,
        undo: {
          available: false,
          reason: "no_compensator",
          words: "Undo is not available for this change.",
        },
      }),
    ]);
    mount();
    await screen.findByText("Post a journal of 1200.0000 INR");
    expect(screen.getAllByText("INR 1200.0000").length).toBe(2);
    expect(screen.getByText("Done on its own")).toBeTruthy();
    expect(screen.getByText("Held and waiting")).toBeTruthy();
    expect(screen.getByText("Changed without review")).toBeTruthy();
    expect(screen.getByText("Outcome not recorded")).toBeTruthy();
    expect(
      screen.getByText("Undo is not available for this change."),
    ).toBeTruthy();
    expect(screen.getByText("No amount")).toBeTruthy();
    expect(screen.getAllByText(/ · Tool call$/).length).toBe(1);
    expect(screen.getAllByText(/ · MCP$/).length).toBe(1);
  });

  it("offers Undo, Correct and Looks right only on a write that ran on its own", async () => {
    log([activityEntry({ headline: "Ran on its own" }), held("h1")]);
    mount();
    await screen.findByText("Ran on its own");
    expect(screen.queryAllByLabelText(/^Undo:/).length).toBe(1);
    expect(screen.queryAllByLabelText(/^Correct:/).length).toBe(1);
    expect(screen.queryAllByLabelText(/^Looks right:/).length).toBe(1);
    expect(screen.queryAllByLabelText("Undo: Held h1").length).toBe(0);
  });

  it("undoes from the log with the same confirmation as Done for you", async () => {
    const undo = jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValue(
        receipt({
          result: { approval_id: "a1", already: false, state: "undone" },
        }),
      );
    log([activityEntry({ approval_id: "a1", headline: "Ran on its own" })]);
    mount();
    fireEvent.press(await screen.findByLabelText("Undo: Ran on its own"));
    await screen.findByText("Undo this change?");
    fireEvent.press(screen.getByText("Undo this change"));
    await waitFor(() => expect(undo).toHaveBeenCalledTimes(1));
    expect(undo.mock.calls[0]?.[0]).toBe("agent.activity.undo");
    expect(undo.mock.calls[0]?.[1]).toEqual({ approval_id: "a1" });
  });

  it("filters by outcome and channel through the server, and clears the filters", async () => {
    const { reads } = log([
      activityEntry({ headline: "Ran on its own" }),
      held("h1"),
    ]);
    mount();
    await screen.findByText("Ran on its own");
    expect(reads[0]).toEqual({ limit: 25, cursor: undefined });

    fireEvent.press(screen.getByLabelText("Outcome: Any outcome"));
    fireEvent.press(
      await screen.findByRole("radio", { name: "Held and waiting" }),
    );
    await screen.findByText("Held h1");
    expect(screen.queryByText("Ran on its own")).toBeNull();
    expect(reads.at(-1)).toMatchObject({ outcome: "held" });

    fireEvent.press(screen.getByLabelText("Channel: Any channel"));
    fireEvent.press(await screen.findByRole("radio", { name: "Chat" }));
    await screen.findByText("Nothing matches these filters");
    expect(reads.at(-1)).toMatchObject({ outcome: "held", channel: "CHAT" });

    fireEvent.press(screen.getAllByText("Clear filters")[0] as never);
    await screen.findByText("Ran on its own");
  });

  it("filters by day, says when the first day is after the last, and sends nothing while it is", async () => {
    const { reads } = log([activityEntry({ headline: "Ran on its own" })]);
    mount();
    await screen.findByText("Ran on its own");
    fireEvent.press(screen.getByLabelText("Set From (UTC) to 20 November"));
    await waitFor(() =>
      expect(reads.at(-1)).toMatchObject({ from: "2026-11-20" }),
    );
    const sent = reads.length;
    fireEvent.press(screen.getByLabelText("Set To (UTC) to 10 November"));
    await screen.findByText("The first day is after the last day.");
    expect(reads.length).toBe(sent);
    expect(screen.getByText(/From and To are days in UTC/)).toBeTruthy();
  });

  it("keeps looking through older history when a rare filter answers an empty page with a cursor", async () => {
    const entries = [
      ...Array.from({ length: 6 }, (_, i) => held(`h${i}`)),
      activityEntry({ headline: "The one match" }),
    ];
    const { reads } = log(entries, 3);
    mount();
    await screen.findByText("Held h0");
    fireEvent.press(screen.getByLabelText("Outcome: Any outcome"));
    fireEvent.press(
      await screen.findByRole("radio", { name: "Done on its own" }),
    );
    await screen.findByText("The one match");
    expect(
      reads.filter((r) => r.outcome === "done_on_its_own").length,
    ).toBeGreaterThan(1);
  });

  it("pages with Show more and keeps the entries it has when a later page fails", async () => {
    const entries = Array.from({ length: 30 }, (_, i) => held(`h${i}`));
    const { spy } = log(entries);
    mount();
    await screen.findByText("Held h0");
    const real = spy.getMockImplementation() as NonNullable<
      ReturnType<typeof spy.getMockImplementation>
    >;
    spy.mockImplementation(async (params, options) => {
      if (params?.cursor) throw new Error("later page down");
      return real(params, options);
    });
    fireEvent.press(screen.getByText("Show more"));
    await screen.findByText(/Some entries couldn’t load/);
    expect(screen.getByText("Held h0")).toBeTruthy();
    expect(screen.queryByText("Show more")).toBeNull();
  });

  it("explains a read that failed and retries it", async () => {
    const { spy } = log([activityEntry({ headline: "Ran on its own" })]);
    spy.mockRejectedValueOnce(new Error("down"));
    mount();
    await screen.findByText(/Couldn’t load the activity\. down/);
    fireEvent.press(screen.getByText("Try again"));
    await screen.findByText("Ran on its own");
  });

  it("says nothing happened yet, and points at the autonomy settings", async () => {
    log([]);
    mount();
    await screen.findByText("Nothing yet");
    fireEvent.press(screen.getByText("Review autonomy settings"));
    expect(mockPush).toHaveBeenLastCalledWith("/ask/settings");
  });

  it("shows what changed in words behind a disclosure, never raw JSON", async () => {
    log([
      activityEntry({
        headline: "Post a journal",
        readable: {
          version: 2,
          headline: "Post a journal",
          amount: "10.0000",
          currency: "INR",
          changes: [],
          accounts: { kind: "none", reason: "No ledger account is touched." },
          tax: { kind: "none", reason: "No tax is recorded on this journal." },
          lines: [],
          model_text: [],
          undo: "A person can undo it by posting a reversing journal.",
        },
      }),
    ]);
    mount();
    await screen.findAllByText("Post a journal");
    expect(
      screen.queryByText("No tax is recorded on this journal."),
    ).toBeNull();
    fireEvent.press(screen.getByLabelText("What changed"));
    expect(
      screen.getByText("No tax is recorded on this journal."),
    ).toBeTruthy();
    expect(screen.queryByText(/"version"/)).toBeNull();
  });
});
