import { render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const events = vi.hoisted(() => ({ list: [] as unknown[] }));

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
  useResolveProposal: () => ({
    approve: { mutate: vi.fn(), isPending: false },
    reject: { mutate: vi.fn(), isPending: false },
  }),
}));

import { AskProposalPage } from "./AskProposalPages";

describe("AskProposalPage", () => {
  beforeEach(() => {
    events.list = [];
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
    const { container } = render(<AskProposalPage />);
    expect(screen.getAllByText("Draft invoice for Acme Ltd").length).toBeGreaterThan(0);
    expect(screen.getByText("200.0000 USD")).toBeTruthy();
    expect(screen.getAllByText(/Nothing is posted/).length).toBeGreaterThan(0);
    expect(container.querySelector("details")?.hasAttribute("open")).toBe(false);
    expect(screen.getByText("Technical details")).toBeTruthy();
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
    render(<AskProposalPage />);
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
    const { container } = render(<AskProposalPage />);
    expect(screen.getByText("This change cannot be shown in words.")).toBeTruthy();
    expect(container.querySelector("details")?.hasAttribute("open")).toBe(false);
    expect(screen.queryByText("Staged payload")).toBeNull();
    expect(screen.getByRole("button", { name: /Approve/ })).toBeTruthy();
  });

  it("falls back to the tool name when the event has no readable preview", () => {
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
    const { container } = render(<AskProposalPage />);
    expect(screen.getAllByText("submit_journal_entry").length).toBeGreaterThan(0);
    expect(screen.getByText("This change cannot be shown in words.")).toBeTruthy();
    expect(container.querySelector("details")).toBeNull();
    expect(container.querySelector("pre")).toBeNull();
  });
});
