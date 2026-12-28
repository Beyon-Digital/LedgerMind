import React from "react";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";
import {
  copilotApi,
  financeV2Api,
  onboardingApi,
  type ExecutionResult,
  type InboxState,
  type NeedItem,
  type NeedsYouPage,
} from "@finops/api-client";

import { accountingApi } from "../src/lib/api";
import { TasksScreen } from "../src/screens/tasks/TasksScreen";
import { mountScreen, stopQueries } from "../test-support/mount";
import { hoursFromNow, needItem } from "../test-support/surface-fixtures";

const mockPush = jest.fn();
jest.mock("expo-router", () => {
  // eslint-disable-next-line @typescript-eslint/no-var-requires
  const { useEffect } = require("react");
  return {
    useRouter: () => ({ push: mockPush, canGoBack: () => false }),
    useLocalSearchParams: () => ({}),
    useFocusEffect: (effect: () => void | (() => void)) =>
      useEffect(effect, [effect]),
  };
});
jest.mock("../src/components/shell", () => ({
  ScreenShell: ({ children }: { children: React.ReactNode }) => children,
}));
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "fixture-tenant",
  queryError: (e: Error) => e.message,
}));
jest.mock("../src/lib/api", () => ({
  accountingApi: { pendingSuggestions: jest.fn() },
}));

afterEach(() => {
  stopQueries();
  jest.restoreAllMocks();
  jest.clearAllMocks();
});

const mount = () => mountScreen(<TasksScreen />);

const page = (items: NeedItem[], count = items.length): NeedsYouPage => ({
  items,
  next_cursor: null,
  count,
});
const quiet: InboxState = {
  seen_through: hoursFromNow(0),
  unseen_count: 0,
  count: 0,
  newest: [],
};

function server(opts: {
  needs?: NeedsYouPage | NeedsYouPage[];
  inbox?: InboxState;
}) {
  const sequence = Array.isArray(opts.needs)
    ? opts.needs
    : [opts.needs ?? page([])];
  let call = 0;
  const needs = jest
    .spyOn(financeV2Api.reads, "needsYou")
    .mockImplementation(async () => {
      const answer = sequence[
        Math.min(call, sequence.length - 1)
      ] as NeedsYouPage;
      call += 1;
      return answer;
    });
  jest
    .spyOn(financeV2Api.reads, "inboxState")
    .mockResolvedValue(opts.inbox ?? quiet);
  const markSeen = jest
    .spyOn(financeV2Api, "workflowInboxMarkSeen")
    .mockResolvedValue({ receipt: { state: "SUCCEEDED" } } as ExecutionResult);
  return { needs, markSeen };
}

const receipt = (over: Record<string, unknown> = {}) =>
  ({ receipt: { state: "SUCCEEDED", result: {}, ...over } }) as ExecutionResult;

describe("Inbox: what a new workspace still needs", () => {
  const need = (id: string, href_kind: string, title: string) => ({
    key: `setup:${id}`,
    kind: "setup",
    id,
    title,
    detail: "Nothing yet",
    open: { href_kind, id: null },
  });
  const checklist = (needs_you: unknown[]) =>
    jest.spyOn(onboardingApi, "checklist").mockResolvedValue({
      items: [],
      open_count: needs_you.length,
      complete: needs_you.length === 0,
      needs_you,
    } as never);

  it("opens the screen for each step, and says which are done on the web", async () => {
    server({});
    checklist([
      need("bank_account", "banking.accounts", "Add a bank account"),
      need("opening_balances", "setup.opening", "Opening balances"),
    ]);
    mount();
    fireEvent.press(await screen.findByLabelText("Start: Add a bank account"));
    expect(mockPush).toHaveBeenCalledWith("/banking");
    expect(screen.getByText("Finish setting up")).toBeTruthy();
    // A group with nothing in it is not there.
    expect(screen.queryByText("Waiting for your OK") === null).toBe(true);
    expect(screen.queryByText("Payments to record") === null).toBe(true);
    expect(screen.getByText("On the web")).toBeTruthy();
    expect(screen.queryByLabelText("Start: Opening balances") === null).toBe(
      true,
    );
    expect(screen.queryByText("You’re all caught up") === null).toBe(true);
  });

  it("adds nothing once setup is done, or when it cannot be read", async () => {
    server({});
    jest.spyOn(onboardingApi, "checklist").mockRejectedValue(new Error("no"));
    mount();
    expect(await screen.findByText("You’re all caught up")).toBeTruthy();
  });
});

describe("Inbox: the full Needs you list", () => {
  it("lists what waits with who asked, when, how much and why, amounts as the server sent them", async () => {
    server({
      needs: page([
        needItem({
          key: "approval:a1",
          title: "Approve a bill",
          detail: "VB-9 from Acme Supplies",
          who: "Asha",
          amount: "12345678901234567890.1234",
          currency: "INR",
          waiting_reason: {
            code: "approval",
            words: "Waiting for your decision",
          },
        }),
        needItem({ key: "approval:a2", id: "a2", title: "Approve a change" }),
      ]),
    });
    mount();
    await screen.findByText("Approve a bill");
    expect(screen.getByText("VB-9 from Acme Supplies")).toBeTruthy();
    expect(
      screen.getByText("₹1,23,45,67,89,01,23,45,67,890.1234"),
    ).toBeTruthy();
    expect(screen.getAllByText("Waiting for your decision").length).toBe(2);
    expect(screen.getByText("Waiting for your OK")).toBeTruthy();
    expect(screen.queryByText("Finish setting up") === null).toBe(true);
    expect(screen.getByText("2 waiting")).toBeTruthy();
    expect(screen.getAllByText(/^Asha · Asked 3 hours ago/).length).toBe(2);
  });

  it("approves an approval inline through the generic command, and the decided row leaves", async () => {
    const decided = jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValue(receipt({ result: { state: "APPROVED" } }));
    server({
      needs: [
        page([needItem({ title: "Approve reopening a closed period" })]),
        page([]),
      ],
    });
    mount();
    fireEvent.press(
      await screen.findByLabelText(
        "Approve: Approve reopening a closed period",
      ),
    );
    await waitFor(() => expect(decided).toHaveBeenCalledTimes(1));
    expect(decided.mock.calls[0]?.[0]).toBe("workflow.approval.decide");
    expect(decided.mock.calls[0]?.[1]).toEqual({
      approval_id: "a1",
      decision: "APPROVE",
      reason: null,
    });
    await screen.findByText("You’re all caught up");
  });

  it("decides a bill through the bill's own command with the bill's id", async () => {
    const decided = jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValue(receipt());
    server({
      needs: page([
        needItem({
          title: "Approve a bill",
          decide: {
            kind: "inline",
            approve: { via: "payables.bill.decide", id: "bill-7" },
            reject: { via: "payables.bill.decide", id: "bill-7" },
          },
        }),
      ]),
    });
    mount();
    fireEvent.press(await screen.findByLabelText("Reject: Approve a bill"));
    await waitFor(() => expect(decided).toHaveBeenCalledTimes(1));
    expect(decided.mock.calls[0]?.[0]).toBe("payables.bill.decide");
    expect(decided.mock.calls[0]?.[1]).toEqual({
      bill_id: "bill-7",
      decision: "REJECT",
      reason: null,
    });
  });

  it("offers a held AI approval only Reject, says why, and hands the change to Copilot to do", async () => {
    const decided = jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValue(receipt());
    server({
      needs: page([
        needItem({
          key: "approval:ai1",
          id: "ai1",
          title: "Approve a change",
          who: "Copilot",
          decide: {
            kind: "reject_only",
            why: "Approving this here would not run it. Reject it, or ask Copilot to do it.",
            reject: { via: "workflow.approval.decide", id: "ai1" },
            ask_copilot: { kind: "ai_action", id: "ai1" },
          },
        }),
      ]),
    });
    mount();
    await screen.findByText(
      "Approving this here would not run it. Reject it, or ask Copilot to do it.",
    );
    expect(screen.queryByText("Approve")).toBeNull();
    expect(screen.queryByLabelText(/^Approve:/)).toBeNull();

    fireEvent.press(
      screen.getByLabelText("Ask Copilot to do it: Approve a change"),
    );
    expect(mockPush).toHaveBeenLastCalledWith(
      "/ask?context=ai_action%3Aai1&label=Approve+a+change",
    );

    fireEvent.press(screen.getByLabelText("Reject: Approve a change"));
    await waitFor(() => expect(decided).toHaveBeenCalledTimes(1));
    expect(decided.mock.calls[0]?.[1]).toEqual({
      approval_id: "ai1",
      decision: "REJECT",
      reason: null,
    });
  });

  it("shows a held AI approval's readable change in words, never JSON", async () => {
    server({
      needs: page([
        needItem({
          title: "Approve a change",
          readable: {
            version: 2,
            headline: "Post a journal of 80.0000 INR dated 2026-11-18",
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
          rule: {
            outcome_words: "Held for a person",
            rule_words: "Journals over 5000.0000 INR",
            text: "Held for a person: Journals over 5000.0000 INR",
          },
        }),
      ]),
    });
    mount();
    await screen.findByText("Approve a change");
    expect(
      screen.getByText("Held for a person: Journals over 5000.0000 INR"),
    ).toBeTruthy();
    expect(
      screen.getByText("No tax is recorded on this journal."),
    ).toBeTruthy();
    expect(screen.queryByText(/"version"/)).toBeNull();
  });

  it("approves and rejects a proposal through the Copilot routes", async () => {
    const approve = jest
      .spyOn(copilotApi, "approveProposal")
      .mockResolvedValue({ run_id: "r1" });
    const reject = jest
      .spyOn(copilotApi, "rejectProposal")
      .mockResolvedValue({ run_id: "r1" });
    server({
      needs: page([
        needItem({
          key: "proposal:p1",
          kind: "chat_proposal",
          id: "p1",
          title: "Review what Copilot proposed",
          decide: {
            kind: "inline",
            approve: { via: "copilot.proposal.approve", id: "p1" },
            reject: { via: "copilot.proposal.reject", id: "p1" },
          },
        }),
      ]),
    });
    mount();
    fireEvent.press(
      await screen.findByLabelText("Approve: Review what Copilot proposed"),
    );
    await waitFor(() => expect(approve).toHaveBeenCalledWith("p1", {}));
    expect(reject).not.toHaveBeenCalled();
  });

  it("shows what accepting a suggestion posts before it does, then accepts", async () => {
    const accept = jest
      .spyOn(copilotApi, "acceptSuggestion")
      .mockResolvedValue(undefined);
    jest.mocked(accountingApi.pendingSuggestions).mockResolvedValue([
      {
        id: "s1",
        suggestion_type: "JOURNAL_ENTRY",
        status: "PENDING",
        proposed_amount: "250.0000",
        payload: {
          memo: "Office rent",
          lines: [{ account_name: "Rent", debit_amount: "250.0000" }],
        },
      },
    ] as never);
    server({
      needs: page([
        needItem({
          key: "suggestion:s1",
          kind: "suggestion",
          id: "s1",
          title: "Post a suggested journal entry",
          amount: "250.0000",
          currency: "INR",
          decide: {
            kind: "inline",
            approve: { via: "copilot.suggestion.accept", id: "s1" },
            reject: { via: "agent.suggestion.reject", id: "s1" },
          },
        }),
      ]),
    });
    mount();
    fireEvent.press(
      await screen.findByLabelText("Accept: Post a suggested journal entry"),
    );
    await screen.findByText("Accept this suggestion?");
    await screen.findByText("Office rent");
    expect(accept).not.toHaveBeenCalled();
    fireEvent.press(screen.getAllByText("Accept").at(-1) as never);
    await waitFor(() => expect(accept).toHaveBeenCalledWith("s1", {}));
  });

  it("rejects a suggestion durably through the person-only command", async () => {
    const reject = jest
      .spyOn(financeV2Api, "agentSuggestionReject")
      .mockResolvedValue(receipt({ result: { status: "REJECTED" } }));
    server({
      needs: page([
        needItem({
          key: "suggestion:s2",
          kind: "suggestion",
          id: "s2",
          title: "Match a bank transaction",
          decide: {
            kind: "reject_only",
            why: "Review it on its own page. You can dismiss it here",
            reject: { via: "agent.suggestion.reject", id: "s2" },
            ask_copilot: null,
          },
        }),
      ]),
    });
    mount();
    fireEvent.press(
      await screen.findByLabelText("Reject: Match a bank transaction"),
    );
    await waitFor(() => expect(reject).toHaveBeenCalledTimes(1));
    expect(reject.mock.calls[0]?.[0]).toEqual({ suggestion_id: "s2" });
    expect(screen.queryByLabelText(/Ask Copilot to do it/)).toBeNull();
  });

  it("reads a refused decision from the receipt: a denial is words with no retry, other failures can be retried", async () => {
    const decided = jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValueOnce(
        receipt({
          state: "DENIED",
          error_reason: "capability:workflow:approve",
        }),
      )
      .mockResolvedValueOnce(
        receipt({ state: "FAILED", error_reason: "Period is closed" }),
      )
      .mockResolvedValueOnce(receipt());
    server({ needs: page([needItem({ title: "Approve a change" })]) });
    mount();
    fireEvent.press(await screen.findByLabelText("Approve: Approve a change"));
    await screen.findByText(/don’t have permission to decide this/);
    expect(screen.queryByText("Try again")).toBeNull();
    expect(screen.queryByText(/capability:/)).toBeNull();

    fireEvent.press(screen.getByLabelText("Approve: Approve a change"));
    await screen.findByText("Period is closed");
    fireEvent.press(screen.getByText("Try again"));
    await waitFor(() => expect(decided).toHaveBeenCalledTimes(3));
  });

  it("opens the record a row names, in the native screen for its kind", async () => {
    server({
      needs: page([
        needItem({
          key: "approval:b1",
          id: "b1",
          title: "Approve a bill",
          decide: { kind: "open_record", href_kind: "bill", id: "bill-3" },
          open: { href_kind: "bill", id: "bill-3" },
        }),
        needItem({
          key: "trigger:t1",
          kind: "trigger_run",
          id: "t1",
          title: "An automatic AI task failed",
          decide: { kind: "open_record", href_kind: "conversation", id: "c9" },
          open: { href_kind: "conversation", id: "c9" },
        }),
        needItem({
          key: "work_item:w1",
          kind: "work_item",
          id: "w1",
          title: "Check a bank difference",
          decide: { kind: "none", why: "A person needs to look at this" },
          open: null,
        }),
      ]),
    });
    mount();
    fireEvent.press(await screen.findByLabelText("Review: Approve a bill"));
    expect(mockPush).toHaveBeenLastCalledWith("/money/bills/bill-3");
    fireEvent.press(
      screen.getByLabelText("Review: An automatic AI task failed"),
    );
    expect(mockPush).toHaveBeenLastCalledWith("/ask?conversation=c9");
    expect(screen.getByText("A person needs to look at this")).toBeTruthy();
  });

  it("says all caught up only when nothing waits, and offers one way to add work", async () => {
    server({ needs: page([]) });
    mount();
    await screen.findByText("You’re all caught up");
    fireEvent.press(screen.getByText("Add a document"));
    expect(mockPush).toHaveBeenLastCalledWith("/money/documents/new");
  });

  it("explains a list that could not load and retries it", async () => {
    const reads = server({ needs: page([]) }).needs;
    reads.mockRejectedValueOnce(new Error("down"));
    mount();
    await screen.findByText(/Couldn’t load what needs you\. down/);
    fireEvent.press(screen.getByText("Try again"));
    await screen.findByText("You’re all caught up");
  });

  it("pages through the whole list, and keeps the rows it has when a later page fails", async () => {
    const first: NeedsYouPage = {
      items: [needItem({ key: "approval:a1", title: "First" })],
      next_cursor: "1",
      count: 2,
    };
    const reads = server({ needs: first }).needs;
    reads.mockImplementation(async (params) => {
      if (params?.cursor) throw new Error("later page down");
      return first;
    });
    mount();
    await screen.findByText("First");
    fireEvent.press(screen.getByText("Show more"));
    await screen.findByText(/Some rows couldn’t load/);
    expect(screen.getByText("First")).toBeTruthy();
    expect(screen.queryByText("Show more")).toBeNull();
  });
});

describe("Inbox: what is new", () => {
  it("moves the seen-through time to the newest listed item, and labels the rows that arrived since in words", async () => {
    const fresh = needItem({
      key: "approval:new",
      id: "new",
      title: "Brand new",
      created_at: hoursFromNow(-1),
    });
    const old = needItem({
      key: "approval:old",
      id: "old",
      title: "Old one",
      created_at: hoursFromNow(-30),
    });
    const { markSeen } = server({
      needs: page([fresh, old]),
      inbox: {
        seen_through: hoursFromNow(-10),
        unseen_count: 1,
        count: 2,
        newest: [fresh, old],
      },
    });
    mount();
    await screen.findByText("Brand new");
    await waitFor(() => expect(markSeen).toHaveBeenCalledTimes(1));
    expect(markSeen.mock.calls[0]?.[0]).toEqual({
      seen_through: fresh.created_at,
    });
    expect(String(markSeen.mock.calls[0]?.[1])).toMatch(
      /^workflow\.inbox\.mark_seen-/,
    );
    await waitFor(() => expect(screen.getAllByText("New").length).toBe(1));
  });

  it("writes nothing when nothing is new", async () => {
    const { markSeen } = server({
      needs: page([needItem({ title: "Seen already" })]),
    });
    mount();
    await screen.findByText("Seen already");
    await waitFor(() =>
      expect(financeV2Api.reads.inboxState).toHaveBeenCalled(),
    );
    expect(markSeen).not.toHaveBeenCalled();
    expect(screen.queryByText("New")).toBeNull();
  });
});
