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

  it("shows a reach write as a readable change, never raw JSON", () => {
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
    expect(screen.getByText(/Nothing is posted/)).toBeTruthy();
    expect(container.querySelector("pre")).toBeNull();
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
    render(<AskProposalPage />);
    expect(screen.getAllByText("submit_journal_entry").length).toBeGreaterThan(0);
  });
});
