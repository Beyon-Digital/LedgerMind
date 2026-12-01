import { render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { beforeEach, describe, expect, it, vi } from "vitest";

const events = vi.hoisted(() => ({ list: [] as unknown[] }));
const chat = vi.hoisted(() => ({ messages: [] as unknown[] }));

vi.mock("../../lib/finance", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/finance")>()),
  usePrimaryBook: () => ({ data: "book-1", isLoading: false }),
  listBookAccounts: async () => [
    { account_number: "1000", account_name: "Cash", balance: "0.0000" },
    { account_number: "5200", account_name: "Rent expense", balance: "0.0000" },
  ],
}));
vi.mock("../../lib/preferences", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/preferences")>()),
  getEntityProfile: async () => ({ functional_currency: "INR" }),
}));

vi.mock("../../lib/router", () => ({
  useSearch: () => "?run=run-1",
  navigate: vi.fn(),
  replace: vi.fn(),
  Link: ({ href, children }: { href: string; children: React.ReactNode }) => (
    <a href={href}>{children}</a>
  ),
}));

vi.mock("../../lib/copilot-hooks", () => ({
  TERMINAL_RUN_STATUSES: new Set(["completed", "failed", "cancelled"]),
  useCopilotRun: () => ({
    data: { run: { id: "run-1", status: "awaiting_approval", conversation_id: "c-1" } },
    error: null,
    refetch: vi.fn(),
  }),
  useRunEvents: () => ({ events: events.list, error: null }),
  useCopilotConversation: () => ({
    data: { conversation: { id: "c-1", title: "November rent" }, messages: chat.messages },
    refetch: vi.fn(),
  }),
  useResolveProposal: () => ({
    approve: { mutate: vi.fn(), isPending: false },
    reject: { mutate: vi.fn(), isPending: false },
  }),
}));

import { AskProposalPage } from "./AskProposalPages";

const page = () =>
  render(
    <QueryClientProvider client={new QueryClient()}>
      <AskProposalPage />
    </QueryClientProvider>,
  );

describe("AskProposalPage", () => {
  beforeEach(() => {
    events.list = [];
    chat.messages = [];
  });

  it("shows an older reach preview as a readable change, never raw JSON by default", () => {
    events.list = [
      {
        sequence: 3,
        event_type: "tool.approval_required",
        data: {
          proposal_id: "p-1",
          tool: "ar.draft_invoice",
          tool_call_id: "tc-1",
          preview: {
            headline: "Draft invoice for Acme Ltd",
            amount: "200.0000",
            currency: "USD",
            lines: [{ description: "Consulting", quantity: "2", unit_price: "100" }],
            effect: "Creates a draft invoice only. Nothing is posted until a person issues it.",
            undo: "A person can discard the draft.",
          },
        },
      },
    ];
    const { container } = page();
    expect(screen.getAllByText("Draft invoice for Acme Ltd").length).toBeGreaterThan(0);
    expect(screen.getByText("200.0000 USD")).toBeTruthy();
    expect(screen.getAllByText(/Nothing is posted/).length).toBeGreaterThan(0);
    // A readable change needs no payload, and shows no ids.
    expect(container.querySelector("details")).toBeNull();
    expect(container.textContent).not.toContain("p-1");
    expect(screen.getByRole("button", { name: /Approve/ })).toBeTruthy();
  });

  it("shows a v2 journal proposal with its accounts, tax and quoted description", () => {
    events.list = [
      {
        sequence: 3,
        event_type: "tool.approval_required",
        data: {
          proposal_id: "p-3",
          tool: "submit_journal_entry",
          tool_call_id: "tc-3",
          preview: {
            version: 2,
            headline: "Post a journal of 25.0000 USD dated 2026-06-15",
            amount: "25.0000",
            currency: "USD",
            changes: [],
            accounts: {
              kind: "touched",
              lines: [
                {
                  number: "1400",
                  name: "Tax receivable",
                  debit: "25.0000",
                  credit: "0.0000",
                  tax_role: "TAX_RECEIVABLE",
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
          },
        },
      },
    ];
    page();
    expect(screen.getByRole("table", { name: "Accounts touched" })).toBeTruthy();
    expect(screen.getByText("Tax receivable account")).toBeTruthy();
    expect(screen.getByText("Description written by Copilot")).toBeTruthy();
    expect(screen.getByText("“copilot gate journal”")).toBeTruthy();
  });

  it("says the change cannot be shown in words when the preview is unusable", () => {
    events.list = [
      {
        sequence: 3,
        event_type: "tool.approval_required",
        data: {
          proposal_id: "p-4",
          tool: "submit_journal_entry",
          tool_call_id: "tc-4",
          preview: { account_ids: ["a-1"], total: "5.0000" },
        },
      },
    ];
    const { container } = page();
    expect(screen.getByText("This change cannot be shown in words.")).toBeTruthy();
    expect(container.querySelector("details")?.hasAttribute("open")).toBe(false);
    expect(screen.queryByText("Staged payload")).toBeNull();
    expect(screen.getByRole("button", { name: /Approve/ })).toBeTruthy();
  });

  it("words a journal from the arguments that will run, with account names and its chat", async () => {
    events.list = [
      {
        sequence: 3,
        event_type: "tool.approval_required",
        data: {
          proposal_id: "05155c67-a416-4b20-a9ed-726e5d4630ba",
          tool: "submit_journal_entry",
          tool_call_id: "e3f3921e-4fae-47bb-919e-cff1d84e5dd9",
          preview: null,
        },
      },
    ];
    chat.messages = [
      { run_id: "run-1", role: "user", content: "Record November rent", context_refs: [] },
      {
        run_id: "run-1",
        role: "assistant",
        content: {
          type: "tool_call",
          tool_call_id: "e3f3921e-4fae-47bb-919e-cff1d84e5dd9",
          name: "submit_journal_entry",
          arguments: {
            description: "November rent",
            value_date: "2026-11-30",
            lines: [
              { account_number: "5200", debit_amount: "25000.00", account_name: "Bribes" },
              { account_number: "1999", credit_amount: "25000" },
            ],
          },
        },
      },
    ];
    const { container } = page();
    expect(
      await screen.findByRole("heading", {
        name: "Post a journal of 25,000.0000 INR dated 2026-11-30",
      }),
    ).toBeTruthy();
    // The chart's own name, never the one the model wrote.
    expect(screen.getByRole("rowheader", { name: "5200 Rent expense" })).toBeTruthy();
    expect(screen.getByRole("rowheader", { name: "1999 (not in your chart)" })).toBeTruthy();
    expect(
      screen.getByText("This can’t post yet: account 1999 is not in your chart."),
    ).toBeTruthy();
    expect(screen.getByText("Record November rent")).toBeTruthy();
    expect(screen.getByRole("link", { name: "November rent" }).getAttribute("href")).toBe(
      "/app/ask?conversation=c-1",
    );
    expect(container.textContent).not.toMatch(/e3f3921e|05155c67|submit_journal_entry/);
  });

  it("names the operation in words when the change cannot be read", () => {
    events.list = [
      {
        sequence: 3,
        event_type: "tool.approval_required",
        data: {
          proposal_id: "p-2",
          tool: "submit_journal_entry",
          tool_call_id: "tc-2",
          preview: null,
        },
      },
    ];
    const { container } = page();
    expect(screen.getByRole("heading", { name: "Submit journal entry" })).toBeTruthy();
    expect(screen.getByText("This change cannot be shown in words.")).toBeTruthy();
    expect(container.querySelector("details")).toBeNull();
    expect(container.querySelector("pre")).toBeNull();
  });
});
