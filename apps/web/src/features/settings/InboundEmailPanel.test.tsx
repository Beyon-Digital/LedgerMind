import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { ApiError, financeV2Api } from "@finops/api-client";

const api = vi.hoisted(() => ({ get: vi.fn() }));

vi.mock("../../lib/inbound-email", async () => {
  const actual =
    await vi.importActual<typeof import("../../lib/inbound-email")>("../../lib/inbound-email");
  return { ...actual, getInboundEmail: api.get };
});

import type { InboundEmailSettings } from "../../lib/inbound-email";
import { classifyInbound } from "../../lib/inbound-email";
import { InboundEmailPanel } from "./InboundEmailPanel";

const ADDRESS = "bills+0123456789abcdef0123456789abcdef@in.example.com";

function settings(over: Partial<InboundEmailSettings> = {}): InboundEmailSettings {
  return {
    enabled: true,
    route: { route_id: "r1", created_at: "2026-11-19T10:00:00+00:00", address: ADDRESS },
    senders: [
      {
        sender_id: "s1",
        address: "ap@vendor.com",
        added_by: "u1",
        added_at: "2026-11-19T10:00:00+00:00",
      },
    ],
    ...over,
  };
}

const ok = { receipt: { state: "SUCCEEDED", result: {} }, effects: [] };
const post = vi.spyOn(financeV2Api, "commandWithRecovery");

function renderPanel() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <InboundEmailPanel />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  api.get.mockReset();
  post.mockReset();
});
afterEach(cleanup);

describe("InboundEmailPanel", () => {
  it("shows the address, what happens to mail, and the verified senders", async () => {
    api.get.mockResolvedValue(settings());
    renderPanel();
    expect(await screen.findByTestId("email-in-address")).toHaveTextContent(ADDRESS);
    expect(screen.getByText(/read without AI suggestions/)).toBeVisible();
    expect(screen.getByText(/waits for your approval/)).toBeVisible();
    const list = screen.getByRole("list", { name: "Verified senders" });
    expect(within(list).getByText("ap@vendor.com")).toBeVisible();
    expect(screen.getByRole("button", { name: "Remove ap@vendor.com" })).toBeEnabled();
    // One primary action: adding a sender.
    expect(screen.getByRole("button", { name: "Add sender" })).toHaveClass("bg-accent");
    expect(screen.getByRole("button", { name: "Copy address" })).not.toHaveClass("bg-accent");
  });

  it("offers to create the address when there is none", async () => {
    api.get.mockResolvedValue(settings({ route: null, senders: [] }));
    post.mockResolvedValue(ok as never);
    renderPanel();
    const create = await screen.findByRole("button", { name: "Create address" });
    expect(create).toHaveClass("bg-accent");
    expect(screen.getByText("No verified senders yet.")).toBeVisible();
    await userEvent.click(create);
    await waitFor(() => expect(post).toHaveBeenCalledTimes(1));
    expect(post.mock.calls[0]?.[0]).toBe("evidence.inbound.route.rotate");
    expect(post.mock.calls[0]?.[1]).toEqual({});
  });

  it("says plainly when this server has no email-in", async () => {
    api.get.mockResolvedValue(settings({ enabled: false, route: null, senders: [] }));
    renderPanel();
    expect(await screen.findByText("Email-in isn’t available on this server yet.")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Add sender" })).toBeNull();
  });

  it("tells someone without the capability they cannot change it", async () => {
    api.get.mockRejectedValue(new ApiError(403, "forbidden", "evidence_manage_required"));
    renderPanel();
    expect(
      await screen.findByText("Only people who manage documents can see or change email-in."),
    ).toBeVisible();
  });

  it("adds a sender with a fresh key per click, so adding again after removing is new", async () => {
    api.get.mockResolvedValue(settings({ senders: [] }));
    post.mockResolvedValue(ok as never);
    renderPanel();
    const input = await screen.findByLabelText("Sender email");
    await userEvent.type(input, "billing@supplier.com");
    await userEvent.click(screen.getByRole("button", { name: "Add sender" }));
    await waitFor(() => expect(post).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(input).toHaveValue(""));
    await userEvent.type(input, "billing@supplier.com");
    await userEvent.click(screen.getByRole("button", { name: "Add sender" }));
    await waitFor(() => expect(post).toHaveBeenCalledTimes(2));
    const [first, second] = post.mock.calls;
    expect(first?.[0]).toBe("evidence.inbound.sender.add");
    expect(first?.[1]).toEqual({ address: "billing@supplier.com" });
    expect(first?.[2]).not.toBe(second?.[2]);
  });

  it("keeps a malformed address in the field with a specific error", async () => {
    api.get.mockResolvedValue(settings({ senders: [] }));
    renderPanel();
    const input = await screen.findByLabelText("Sender email");
    await userEvent.type(input, "not an address");
    await userEvent.click(screen.getByRole("button", { name: "Add sender" }));
    expect(await screen.findByText("Enter one email address, like ap@supplier.com.")).toBeVisible();
    expect(post).not.toHaveBeenCalled();
    expect(input).toHaveAttribute("aria-invalid", "true");
  });

  it("removes a sender and words a refusal from the server", async () => {
    api.get.mockResolvedValue(settings());
    post.mockRejectedValue(new ApiError(403, "forbidden", "re-check authority", "FORBIDDEN"));
    renderPanel();
    await userEvent.click(await screen.findByRole("button", { name: "Remove ap@vendor.com" }));
    await waitFor(() => expect(post).toHaveBeenCalledTimes(1));
    expect(post.mock.calls[0]?.[0]).toBe("evidence.inbound.sender.remove");
    expect(post.mock.calls[0]?.[1]).toEqual({ address: "ap@vendor.com" });
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "You don’t have permission to change this.",
    );
  });

  it("asks before replacing the address", async () => {
    api.get.mockResolvedValue(settings());
    post.mockResolvedValue(ok as never);
    renderPanel();
    await userEvent.click(await screen.findByRole("button", { name: "Replace address" }));
    const dialog = await screen.findByRole("dialog");
    expect(
      within(dialog).getByText("Mail sent to the current address will be refused from now on."),
    ).toBeVisible();
    expect(post).not.toHaveBeenCalled();
    await userEvent.click(within(dialog).getByRole("button", { name: "Replace address" }));
    await waitFor(() => expect(post).toHaveBeenCalledTimes(1));
    expect(post.mock.calls[0]?.[0]).toBe("evidence.inbound.route.rotate");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("classifies the server's answers", () => {
    expect(classifyInbound("FORBIDDEN", "address_invalid")).toBe("invalid");
    expect(classifyInbound("FORBIDDEN", "person_required")).toBe("forbidden");
    expect(classifyInbound("RESOURCE_NOT_FOUND", null)).toBe("gone");
    expect(classifyInbound("DEPENDENCY_UNAVAILABLE", null)).toBe("failed");
  });
});
