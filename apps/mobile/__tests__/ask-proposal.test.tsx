import React from "react";
import { render, screen } from "@testing-library/react-native";
import { ThemeProvider } from "@finops/ui-native";

import { AskProposalScreen } from "../src/screens/copilot/AskProposalScreens";

const mockEvents: { list: unknown[] } = { list: [] };

jest.mock("expo-router", () => ({
  useRouter: () => ({ back: jest.fn(), push: jest.fn() }),
  useLocalSearchParams: () => ({ run: "run-1" }),
}));
jest.mock("../src/components/shell", () => ({
  ScreenShell: ({ children }: { children: React.ReactNode }) => children,
}));
jest.mock("../src/lib/copilot-hooks", () => ({
  TERMINAL_RUN_STATUSES: new Set(["completed", "failed", "cancelled"]),
  useCopilotRun: () => ({
    data: { run: { id: "run-1", status: "awaiting_approval" } },
    isLoading: false,
  }),
  useRunEvents: () => ({ events: mockEvents.list }),
  useResolveProposal: () => ({
    approve: { mutate: jest.fn(), isPending: false },
    reject: { mutate: jest.fn(), isPending: false },
  }),
}));

const proposal = (preview: unknown) => [
  {
    sequence: 3,
    event_type: "tool.approval_required",
    data: {
      proposal_id: "p-1",
      tool: "submit_journal_entry",
      tool_call_id: "tc-1",
      preview,
    },
  },
];

const mount = () =>
  render(
    <ThemeProvider>
      <AskProposalScreen />
    </ThemeProvider>,
  );

describe("AskProposalScreen", () => {
  it("shows the readable change, never the raw JSON", () => {
    mockEvents.list = proposal({
      version: 2,
      headline: "Post a journal of 25.0000 USD",
      amount: "25.0000",
      currency: "USD",
      changes: [],
      accounts: {
        kind: "touched",
        lines: [
          {
            number: "1000",
            name: "Cash",
            debit: "25.0000",
            credit: "0.0000",
            tax_role: null,
          },
        ],
        total_debit: "25.0000",
        total_credit: "25.0000",
        more: null,
      },
      tax: { kind: "none", reason: "No tax is recorded on this journal." },
      lines: [],
      model_text: [{ label: "Description", text: "copilot gate journal" }],
      undo: "A person can undo it by posting a reversing journal.",
    });
    mount();
    expect(screen.getByText("Post a journal of 25.0000 USD")).toBeTruthy();
    expect(screen.getByText("Ledger accounts")).toBeTruthy();
    // The total and the account lines, all in the same currency.
    expect(screen.getAllByText("$25.00")).toHaveLength(4);
    expect(screen.getByText("“copilot gate journal”")).toBeTruthy();
    expect(screen.queryByText(/"headline"/)).toBeNull();
    expect(screen.getByText("Technical details")).toBeTruthy();
    expect(screen.getByText("Approve & run")).toBeTruthy();
  });

  it("says the change cannot be shown in words when the preview is unusable", () => {
    mockEvents.list = proposal({ account_ids: ["a-1"], total: "5.0000" });
    mount();
    expect(
      screen.getByText("This change cannot be shown in words."),
    ).toBeTruthy();
    expect(screen.queryByText(/account_ids/)).toBeNull();
    expect(screen.getByText("submit_journal_entry")).toBeTruthy();
  });

  it("shows no disclosure when the proposal carries no preview", () => {
    mockEvents.list = proposal(null);
    mount();
    expect(
      screen.getByText("This change cannot be shown in words."),
    ).toBeTruthy();
    expect(screen.queryByText("Technical details")).toBeNull();
  });
});
