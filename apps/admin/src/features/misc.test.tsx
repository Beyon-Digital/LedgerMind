import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import { createFakeBackend } from "@/test/fake-backend";
import { renderApp } from "@/test/render";
import { expectMessage } from "@/test/utils";

describe("overview", () => {
  it("renders MRR from exact strings without float conversion", async () => {
    const backend = createFakeBackend();
    const original = backend.handle;
    backend.handle = (method, target, body, bearer) => {
      const result = original(method, target, body, bearer);
      if (target.includes("/metrics/overview")) {
        (result.body as { mrr: unknown }).mrr = [
          { currency: "INR", amount: "9007199254740993.1200" },
          { currency: "USD", amount: "0.1000" },
        ];
      }
      return result;
    };
    renderApp({ backend });
    expect(await screen.findByText("INR 9,007,199,254,740,993.12")).toBeInTheDocument();
    expect(screen.getByText("USD 0.10")).toBeInTheDocument();
  });

  it("shows KPI tiles, signups chart with a text alternative, and subscription breakdown", async () => {
    renderApp();
    const kpis = await screen.findByRole("region", { name: "Key figures" });
    for (const label of [
      "Tenants",
      "Active tenants",
      "Suspended tenants",
      "New tenants",
      "Users",
      "New users",
    ]) {
      expect(within(kpis).getByText(label)).toBeInTheDocument();
    }
    const chart = await screen.findByRole("img", { name: /Daily signups from/ });
    expect(chart).toBeInTheDocument();
    expect(screen.getByRole("table", { name: "Daily signups" }) ?? true).toBeTruthy();
    expect(screen.getByRole("progressbar", { name: "Past due" })).toBeInTheDocument();
    expect(screen.getByRole("table", { name: "AI usage by model" })).toBeInTheDocument();
  });

  it("requests a new range when the selector changes", async () => {
    const backend = createFakeBackend();
    renderApp({ backend });
    await screen.findByRole("region", { name: "Key figures" });
    await userEvent.click(screen.getByRole("radio", { name: "90 days" }));
    await waitFor(() => expect(backend.calls.some((c) => c.query.days === "90")).toBe(true));
    expect(backend.calls.some((c) => c.query.days === "30")).toBe(true);
  });

  it("shows an error with retry when the overview fails", async () => {
    const backend = createFakeBackend();
    let fail = true;
    const original = backend.handle;
    backend.handle = (method, target, body, bearer) =>
      fail && target.includes("/metrics/overview")
        ? {
            status: 500,
            body: { error: { code: "INTERNAL", message: "Metrics are unavailable." } },
          }
        : original(method, target, body, bearer);
    renderApp({ backend });
    expect(await screen.findByText("Metrics are unavailable.")).toBeInTheDocument();
    fail = false;
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("region", { name: "Key figures" })).toBeInTheDocument();
  });
});

describe("users", () => {
  it("cannot deactivate yourself and shows the server's 409 message", async () => {
    const backend = createFakeBackend();
    renderApp({ backend, path: `/users/${backend.subject}` });
    await userEvent.click(await screen.findByRole("button", { name: "Deactivate user" }));
    const dialog = await screen.findByRole("dialog");
    const confirm = within(dialog).getByRole("button", { name: "Deactivate user" });
    expect(confirm).toHaveAttribute("aria-disabled", "true"); // reason required first
    await userEvent.type(within(dialog).getByRole("textbox", { name: /reason/i }), "Offboarding");
    await userEvent.click(confirm);
    await expectMessage(within(dialog), "Platform operators cannot deactivate themselves.");
    expect(backend.state.users.find((u) => u.id === backend.subject)?.is_active).toBe(true);
  });

  it("deactivates another user with a reason and offers Activate afterwards", async () => {
    const backend = createFakeBackend();
    const other = backend.state.users.find((u) => u.id !== backend.subject && u.is_active)!;
    renderApp({ backend, path: `/users/${other.id}` });
    await userEvent.click(await screen.findByRole("button", { name: "Deactivate user" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.type(
      within(dialog).getByRole("textbox", { name: /reason/i }),
      "Left the company",
    );
    await userEvent.click(within(dialog).getByRole("button", { name: "Deactivate user" }));
    expect(await screen.findByRole("button", { name: "Activate user" })).toBeInTheDocument();
    expect(backend.calls.find((c) => c.path.endsWith("/deactivate"))?.body).toEqual({
      reason: "Left the company",
    });
  });

  it("lists users and filters by active state", async () => {
    const backend = createFakeBackend();
    renderApp({ backend, path: "/users" });
    await screen.findByRole("table", { name: "Users" });
    await userEvent.click(screen.getByRole("combobox", { name: /status/i }));
    await userEvent.click(await screen.findByRole("option", { name: "Inactive" }));
    await waitFor(() =>
      expect(backend.calls.some((c) => c.query.is_active === "false")).toBe(true),
    );
  });
});

describe("audit log", () => {
  it("shows actions with a collapsed payload viewer and filters by action", async () => {
    const backend = createFakeBackend();
    const other = backend.state.users.find((u) => u.id !== backend.subject)!;
    renderApp({ backend, path: `/users/${other.id}` });
    await userEvent.click(await screen.findByRole("button", { name: "Deactivate user" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.type(within(dialog).getByRole("textbox", { name: /reason/i }), "Audit me");
    await userEvent.click(within(dialog).getByRole("button", { name: "Deactivate user" }));
    await screen.findByRole("button", { name: "Activate user" });

    await userEvent.click(screen.getByRole("link", { name: "Audit log" }));
    const table = await screen.findByRole("table", { name: "Audit log" });
    expect(await within(table).findByText("user.deactivate")).toBeInTheDocument();
    const trigger = within(table).getAllByRole("button", {
      name: /View payload/,
    })[0] as HTMLElement;
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    await userEvent.click(trigger);
    expect(trigger).toHaveAttribute("aria-expanded", "true");
    // Syntax highlighting splits the text across spans, so compare the table's text.
    await waitFor(() => expect(table.textContent).toContain('"reason": "Audit me"'));

    await userEvent.type(screen.getByRole("textbox", { name: "Action" }), "plan.create");
    await waitFor(() =>
      expect(backend.calls.some((c) => c.query.action === "plan.create")).toBe(true),
    );
    expect(await screen.findByText("plan.create")).toBeInTheDocument();
    await waitFor(() => expect(screen.queryByText("user.deactivate")).not.toBeInTheDocument());
  });
});
