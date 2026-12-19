import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { copilotApi, type AiCreditEntry, type AiCredits } from "../../lib/copilot-api";
import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import { CreditsIndicator } from "./CreditsIndicator";

const entry = (over: Partial<AiCreditEntry> = {}): AiCreditEntry => ({
  id: "e-1",
  at: "2026-12-01T10:00:00+00:00",
  kind: "DEBIT",
  amount: "-1.250000",
  balance_after: "122.200000",
  run_id: "run-1",
  conversation_id: "c-1",
  purpose: "copilot.run",
  model_id: "claude-x",
  prompt_tokens: 100,
  completion_tokens: 20,
  priced: true,
  memo: null,
  ...over,
});

const credits = (over: Partial<AiCredits> = {}): AiCredits => ({
  balance: "123.450000",
  unit: "credits",
  enforced: true,
  recent: [entry()],
  next_cursor: null,
  ...over,
});

const clients: QueryClient[] = [];
function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  clients.push(client);
  return render(
    <QueryClientProvider client={client}>
      <CreditsIndicator />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: "tenant-a", label: "Alpha" }],
    active_tenant_context: "tenant-a",
  });
});
afterEach(() => {
  cleanup();
  clients.splice(0).forEach((client) => client.clear());
  vi.restoreAllMocks();
  clearWorkspace();
});

describe("the AI credits indicator", () => {
  it("shows the balance as a short number on one icon button", async () => {
    vi.spyOn(copilotApi, "credits").mockResolvedValue(credits());
    mount();
    const button = await screen.findByRole("button", { name: "AI credits: 123.5" });
    expect(button).toHaveTextContent("123.5");
    expect(copilotApi.credits).toHaveBeenCalledWith(20, expect.anything());
  });

  it("lists the latest ledger rows with signed, tabular amounts, newest first and at most ten", async () => {
    const user = userEvent.setup();
    vi.spyOn(copilotApi, "credits").mockResolvedValue(
      credits({
        recent: [
          entry({ id: "grant", kind: "GRANT", amount: "50.000000", purpose: null, memo: "Top-up" }),
          entry({ id: "debit", amount: "-1.250000" }),
          ...Array.from({ length: 10 }, (_, index) =>
            entry({ id: `older-${index}`, amount: "-0.500000", memo: `Older ${index}` }),
          ),
        ],
      }),
    );
    mount();
    await user.click(await screen.findByRole("button", { name: "AI credits: 123.5" }));
    const popover = await screen.findByRole("dialog", { name: "AI credits" });
    expect(within(popover).getByText("123.45 credits")).toBeVisible();
    const rows = within(popover).getAllByRole("listitem");
    expect(rows).toHaveLength(10);
    expect(rows[0]).toHaveTextContent("Top-up");
    expect(rows[0]).toHaveTextContent("+50");
    expect(rows[1]).toHaveTextContent("Copilot run");
    expect(rows[1]).toHaveTextContent("-1.25");
    expect(rows[0]!.querySelector(".tabular-nums")).not.toBeNull();
    expect(within(popover).queryByText("Older 9")).not.toBeInTheDocument();
  });

  it("offers Buy credits and opens the checkout link in a new window", async () => {
    const user = userEvent.setup();
    vi.spyOn(copilotApi, "credits").mockResolvedValue(credits());
    vi.spyOn(copilotApi, "checkoutLink").mockResolvedValue({
      url: "https://checkout.example.test/session/1",
    });
    const open = vi.spyOn(window, "open").mockReturnValue(null);
    mount();
    await user.click(await screen.findByRole("button", { name: "AI credits: 123.5" }));
    await user.click(await screen.findByRole("button", { name: "Buy credits" }));
    await waitFor(() =>
      expect(open).toHaveBeenCalledWith(
        "https://checkout.example.test/session/1",
        "_blank",
        "noopener,noreferrer",
      ),
    );
    expect(copilotApi.checkoutLink).toHaveBeenCalledWith("credits", expect.anything());
  });

  it("says so in words when buying credits is not available", async () => {
    const user = userEvent.setup();
    vi.spyOn(copilotApi, "credits").mockResolvedValue(credits());
    vi.spyOn(copilotApi, "checkoutLink").mockRejectedValue(new Error("unavailable"));
    const open = vi.spyOn(window, "open").mockReturnValue(null);
    mount();
    await user.click(await screen.findByRole("button", { name: "AI credits: 123.5" }));
    await user.click(await screen.findByRole("button", { name: "Buy credits" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Buying credits is not available right now.",
    );
    expect(open).not.toHaveBeenCalled();
  });

  it("says there is no activity yet when the ledger is empty", async () => {
    const user = userEvent.setup();
    vi.spyOn(copilotApi, "credits").mockResolvedValue(credits({ recent: [] }));
    mount();
    await user.click(await screen.findByRole("button", { name: "AI credits: 123.5" }));
    expect(await screen.findByText("No activity yet.")).toBeVisible();
  });

  it("shows an empty, enforced balance with an alert icon and words, not colour alone", async () => {
    const user = userEvent.setup();
    vi.spyOn(copilotApi, "credits").mockResolvedValue(credits({ balance: "0.000000" }));
    mount();
    const button = await screen.findByRole("button", { name: "AI credits: 0" });
    expect(button.querySelector("svg")).toHaveClass("lucide-circle-alert");
    expect(button).toHaveTextContent("0");
    await user.click(button);
    expect(await screen.findByText("You're out of AI credits.")).toBeVisible();
  });

  it("treats a negative balance the same way, and a zero balance as ordinary when it is not enforced", async () => {
    const user = userEvent.setup();
    const spy = vi
      .spyOn(copilotApi, "credits")
      .mockResolvedValue(credits({ balance: "-2.000000" }));
    const { unmount } = mount();
    expect(await screen.findByRole("button", { name: "AI credits: -2" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "AI credits: -2" }));
    expect(await screen.findByText("You're out of AI credits.")).toBeVisible();
    unmount();

    spy.mockResolvedValue(credits({ balance: "0.000000", enforced: false }));
    mount();
    const button = await screen.findByRole("button", { name: "AI credits: 0" });
    expect(button.querySelector("svg")).not.toHaveClass("lucide-circle-alert");
    await user.click(button);
    expect(screen.queryByText("You're out of AI credits.")).not.toBeInTheDocument();
  });

  it("says the credits are unavailable when they cannot be read, and tries again on request", async () => {
    const user = userEvent.setup();
    const spy = vi
      .spyOn(copilotApi, "credits")
      .mockRejectedValue(new Error("Server is down (500)"));
    mount();
    const button = await screen.findByRole("button", { name: "AI credits unavailable" });
    await user.click(button);
    expect(await screen.findByRole("alert")).toHaveTextContent("Server is down (500)");
    spy.mockResolvedValue(credits());
    await user.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "AI credits: 123.5" })).toBeVisible(),
    );
  });
});
