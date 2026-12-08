import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import { createFakeBackend } from "@/test/fake-backend";
import { renderApp } from "@/test/render";
import { expectMessage } from "@/test/utils";

async function rowFor(tenantName: string) {
  const table = await screen.findByRole("table", { name: "Subscriptions" });
  const link = await within(table).findByRole("link", { name: tenantName });
  return link.closest("tr") as HTMLElement;
}

function activeSubscription(backend: ReturnType<typeof createFakeBackend>) {
  return backend.state.subscriptions.find((s) => s.status === "ACTIVE" && !s.cancel_at_period_end)!;
}

describe("subscriptions", () => {
  it("filters by status through the API", async () => {
    const backend = createFakeBackend();
    renderApp({ backend, path: "/subscriptions" });
    await screen.findByRole("table", { name: "Subscriptions" });
    const filter = screen.getByRole("group", { name: "Status" });
    expect(within(filter).getByRole("button", { name: "All statuses" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await userEvent.click(within(filter).getByRole("button", { name: "Past due" }));
    expect(within(filter).getByRole("button", { name: "Past due" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await waitFor(() =>
      expect(backend.calls.some((c) => c.query.status === "PAST_DUE")).toBe(true),
    );
    const table = await screen.findByRole("table", { name: "Subscriptions" });
    await waitFor(() => {
      const badges = within(table).getAllByText("Past due");
      expect(badges.length).toBeGreaterThan(0);
      expect(within(table).queryByText("Trialing")).not.toBeInTheDocument();
    });
  });

  it("offers a way on from each empty state", async () => {
    const backend = createFakeBackend();
    backend.state.subscriptions.length = 0;
    renderApp({ backend, path: "/subscriptions" });
    expect(await screen.findByText("No subscriptions yet.")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "View tenants" })).toHaveAttribute("href", "/tenants");
    await userEvent.click(screen.getByRole("button", { name: "Trialing" }));
    expect(await screen.findByText("No subscriptions have this status.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Show all statuses" }));
    expect(await screen.findByText("No subscriptions yet.")).toBeInTheDocument();
  });

  it("cancels at period end by default", async () => {
    const backend = createFakeBackend({ tenantCount: 8 });
    const sub = activeSubscription(backend);
    renderApp({ backend, path: "/subscriptions" });
    const row = await rowFor(sub.tenant_name);
    await userEvent.click(within(row).getByRole("button", { name: "Cancel" }));
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByRole("radio", { name: /end of the current period/i })).toBeChecked();
    await userEvent.click(within(dialog).getByRole("button", { name: "Cancel at period end" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    const call = backend.calls.find((c) => c.path.endsWith("/subscription/cancel"));
    expect(call?.body).toEqual({ at_period_end: true });
    expect(sub.cancel_at_period_end).toBe(true);
    expect(
      await within(await rowFor(sub.tenant_name)).findByText("Cancels at period end"),
    ).toBeInTheDocument();
  });

  it("cancels immediately when chosen, and the status becomes Canceled", async () => {
    const backend = createFakeBackend({ tenantCount: 8 });
    const sub = activeSubscription(backend);
    renderApp({ backend, path: "/subscriptions" });
    const row = await rowFor(sub.tenant_name);
    await userEvent.click(within(row).getByRole("button", { name: "Cancel" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.click(within(dialog).getByRole("radio", { name: "Immediately" }));
    await userEvent.click(within(dialog).getByRole("button", { name: "Cancel now" }));
    await waitFor(() =>
      expect(backend.calls.find((c) => c.path.endsWith("/subscription/cancel"))?.body).toEqual({
        at_period_end: false,
      }),
    );
    expect(sub.status).toBe("CANCELED");
    expect(await within(await rowFor(sub.tenant_name)).findByText("Canceled")).toBeInTheDocument();
  });

  it("changes a tenant's plan by choosing a plan and one of its active prices", async () => {
    const backend = createFakeBackend({ tenantCount: 8 });
    const sub = activeSubscription(backend);
    const statusBefore = sub.status;
    renderApp({ backend, path: "/subscriptions" });
    const row = await rowFor(sub.tenant_name);
    await userEvent.click(within(row).getByRole("button", { name: "Change plan" }));
    const dialog = await screen.findByRole("dialog");
    const submit = within(dialog).getByRole("button", { name: "Save plan" });

    // Choose Growth, then its USD price.
    await userEvent.click(await within(dialog).findByRole("combobox", { name: /^plan/i }));
    await userEvent.click(await screen.findByRole("option", { name: /Growth/ }));
    expect(submit).toHaveAttribute("aria-disabled", "true"); // a price must be chosen
    await userEvent.click(within(dialog).getByRole("combobox", { name: /^price/i }));
    await userEvent.click(await screen.findByRole("option", { name: /USD 29\.99 per month/ }));
    await userEvent.click(submit);

    await waitFor(() => expect(backend.calls.some((c) => c.method === "PUT")).toBe(true));
    const put = backend.calls.find((c) => c.method === "PUT");
    const growth = backend.state.plans.find((p) => p.code === "growth")!;
    const usd = growth.prices.find((p) => p.currency === "USD")!;
    expect(put?.body).toEqual({ plan_id: growth.id, price_id: usd.id, status: statusBefore });
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    // Money is shown from the exact string, not a float.
    // The tenant's new row shows the exact price from the string, formatted without floats.
    await waitFor(() => {
      const newest = screen.getAllByRole("link", { name: sub.tenant_name })[0]?.closest("tr");
      expect(newest).toHaveTextContent("USD 29.99 / month");
    });
  });

  it("assigns a plan from the tenant page and shows the server error inline", async () => {
    const backend = createFakeBackend({ tenantCount: 8 });
    const bare = backend.state.tenants.find(
      (r) => !backend.state.subscriptions.some((s) => s.tenant_id === r.tenant.id),
    )!;
    const original = backend.handle;
    backend.handle = (method, target, body, bearer) =>
      method === "PUT"
        ? {
            status: 409,
            body: {
              error: { code: "CONFLICT", message: "Tenant already has a live subscription." },
            },
          }
        : original(method, target, body, bearer);
    renderApp({ backend, path: `/tenants/${bare.tenant.id}` });
    await userEvent.click(await screen.findByRole("button", { name: "Assign plan" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.click(await within(dialog).findByRole("combobox", { name: /^plan/i }));
    await userEvent.click(await screen.findByRole("option", { name: /Starter/ }));
    await userEvent.click(within(dialog).getByRole("combobox", { name: /^price/i }));
    await userEvent.click(await screen.findByRole("option", { name: /INR 499\.00 per month/ }));
    await userEvent.click(within(dialog).getByRole("button", { name: "Assign plan" }));
    await expectMessage(within(dialog), "Tenant already has a live subscription.");
  });
});
