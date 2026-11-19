import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({
  list: vi.fn(),
  forget: vi.fn(),
}));

vi.mock("../../lib/copilot-memory", async () => {
  const actual = await vi.importActual<typeof import("../../lib/copilot-memory")>(
    "../../lib/copilot-memory",
  );
  return { ...actual, listMemoryNotes: api.list, forgetMemoryNote: api.forget };
});

import { ForgetError } from "../../lib/copilot-memory";
import { MemoryNotesCard } from "./MemoryNotesCard";

const NOTES = [
  {
    evidence_id: "n-1",
    summary: "Prefers invoices in INR",
    origin: "person",
    saved_at: "2026-11-19T10:00:00+00:00",
    row_version: 3,
  },
  {
    evidence_id: "n-2",
    summary: "Rent is due on the 1st",
    origin: "model",
    saved_at: "2026-11-18T10:00:00+00:00",
    row_version: 1,
  },
];

function renderCard() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <MemoryNotesCard />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  api.list.mockReset();
  api.forget.mockReset();
});
afterEach(cleanup);

describe("MemoryNotesCard", () => {
  it("shows an honest empty state", async () => {
    api.list.mockResolvedValue([]);
    renderCard();
    expect(await screen.findByText("Copilot hasn’t saved any notes.")).toBeVisible();
    expect(screen.queryByRole("button", { name: /forget/i })).not.toBeInTheDocument();
  });

  it("offers no Forget while loading or after an error", async () => {
    api.list.mockReturnValue(new Promise(() => undefined));
    renderCard();
    expect(screen.queryByRole("button", { name: /forget/i })).not.toBeInTheDocument();
    cleanup();

    api.list.mockReset();
    api.list.mockRejectedValue(new Error("boom"));
    renderCard();
    expect(await screen.findByText("Could not load your notes.")).toBeVisible();
    expect(screen.queryByRole("button", { name: /forget/i })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Try again" })).toBeVisible();
  });

  it("lists notes with who saved them, in words", async () => {
    api.list.mockResolvedValue(NOTES);
    renderCard();
    expect(await screen.findByText("Prefers invoices in INR")).toBeVisible();
    expect(screen.getByText("Saved by you")).toBeVisible();
    expect(screen.getByText("Saved by Copilot")).toBeVisible();
    expect(screen.getByText(/redacted record stays in the audit trail/i)).toBeVisible();
  });

  it("forgets a note after confirming, sends its version, and announces it", async () => {
    const user = userEvent.setup();
    api.list.mockResolvedValueOnce(NOTES).mockResolvedValue(NOTES.slice(1));
    api.forget.mockResolvedValue(undefined);
    renderCard();
    await user.click(await screen.findByRole("button", { name: /forget note: prefers invoices/i }));
    const dialog = await screen.findByRole("dialog", { name: "Forget this note?" });
    expect(within(dialog).getByText(/will stop using this note/i)).toBeVisible();
    await user.click(within(dialog).getByRole("button", { name: "Forget note" }));
    await waitFor(() => expect(api.forget).toHaveBeenCalledTimes(1));
    expect(api.forget.mock.calls[0]?.[0]).toMatchObject({ evidence_id: "n-1", row_version: 3 });
    await waitFor(() =>
      expect(screen.queryByText("Prefers invoices in INR")).not.toBeInTheDocument(),
    );
    expect(screen.getByRole("status")).toHaveTextContent("Note forgotten");
    expect(screen.getByText("Rent is due on the 1st")).toBeVisible();
  });

  it("works from the keyboard and can be cancelled without forgetting", async () => {
    const user = userEvent.setup();
    api.list.mockResolvedValue(NOTES);
    renderCard();
    const first = await screen.findByRole("button", { name: /forget note: prefers invoices/i });
    first.focus();
    await user.keyboard("{Enter}");
    const dialog = await screen.findByRole("dialog");
    await user.keyboard("{Escape}");
    await waitFor(() => expect(dialog).not.toBeInTheDocument());
    expect(api.forget).not.toHaveBeenCalled();
    expect(screen.getByText("Prefers invoices in INR")).toBeVisible();
  });

  it("says plainly when the note changed (conflict) and refetches", async () => {
    const user = userEvent.setup();
    api.list.mockResolvedValue(NOTES);
    api.forget.mockRejectedValue(new ForgetError("changed"));
    renderCard();
    await user.click(await screen.findByRole("button", { name: /forget note: prefers invoices/i }));
    await user.click(
      within(await screen.findByRole("dialog")).getByRole("button", { name: "Forget note" }),
    );
    expect(await screen.findByRole("alert")).toHaveTextContent(/this note changed/i);
    await waitFor(() => expect(api.list.mock.calls.length).toBeGreaterThanOrEqual(2));
  });

  it("says nothing changed on any other failure", async () => {
    const user = userEvent.setup();
    api.list.mockResolvedValue(NOTES);
    api.forget.mockRejectedValue(new ForgetError("failed"));
    renderCard();
    await user.click(await screen.findByRole("button", { name: /forget note: rent is due/i }));
    await user.click(
      within(await screen.findByRole("dialog")).getByRole("button", { name: "Forget note" }),
    );
    expect(await screen.findByRole("alert")).toHaveTextContent(/nothing changed/i);
  });
});
