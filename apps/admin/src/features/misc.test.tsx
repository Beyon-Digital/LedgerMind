import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import { createFakeBackend } from "@/test/fake-backend";
import { renderApp } from "@/test/render";
import { expectMessage } from "@/test/utils";

/** Opens the table behind one of the overview's bar comparisons. */
async function showTable(section: string) {
  const region = await screen.findByRole("region", { name: section });
  await userEvent.click(within(region).getByRole("button", { name: "Show table" }));
  return region;
}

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
    const backend = createFakeBackend();
    let pastDue = 0;
    const original = backend.handle;
    backend.handle = (method, target, body, bearer) => {
      const result = original(method, target, body, bearer);
      if (target.includes("/metrics/overview")) {
        pastDue = (result.body as { subscriptions: { past_due: number } }).subscriptions.past_due;
      }
      return result;
    };
    renderApp({ backend });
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
    const statuses = within(screen.getByRole("list", { name: "Subscription status" }));
    const rows = statuses.getAllByRole("listitem");
    expect(rows).toHaveLength(4);
    for (const [index, label] of ["Active", "Trialing", "Past due", "Canceled"].entries()) {
      expect(rows[index]).toHaveTextContent(new RegExp(`^${label}\\d`));
    }
    expect(rows[2]).toHaveTextContent(new RegExp(`^Past due${pastDue}(<1|\\d+)%$`));
    expect(screen.getByRole("list", { name: "By model" })).toBeInTheDocument();
    expect(screen.queryByRole("table", { name: "AI usage by model" })).not.toBeInTheDocument();
    await showTable("By model");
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

describe("overview AI usage", () => {
  type OverviewBody = { ai: Record<string, unknown> };
  const withAi = (patch: (ai: Record<string, unknown>) => void) => {
    const backend = createFakeBackend();
    const original = backend.handle;
    backend.handle = (method, target, body, bearer) => {
      const result = original(method, target, body, bearer);
      if (target.includes("/metrics/overview")) patch((result.body as OverviewBody).ai);
      return result;
    };
    return backend;
  };

  it("splits usage by provider and model and shows eval spend apart", async () => {
    renderApp();
    await showTable("By model");
    await showTable("Eval runs");
    const table = screen.getByRole("table", { name: "AI usage by model" });
    expect(
      within(table)
        .getAllByRole("columnheader")
        .map((h) => h.textContent),
    ).toEqual(["Model", "Provider", "Runs", "Tokens", "Prompt", "Completion"]);
    expect(within(table).getByText("openrouter-eu")).toBeInTheDocument();
    const evals = screen.getByRole("table", { name: "Eval runs" });
    expect(within(evals).getByText("gpt-4o")).toBeInTheDocument();
    const section = screen.getByRole("region", { name: "AI usage" });
    const evalTile = within(section)
      .getAllByText("Eval tokens")
      .map((label) => label.closest(".stat"))
      .find(Boolean);
    expect(evalTile).toHaveTextContent(/^Eval tokens[\d,]+$/);
  });

  it("ranks top workspaces among sampled workspaces and links each to its tenant", async () => {
    const backend = createFakeBackend();
    renderApp({ backend });
    const section = await screen.findByRole("region", {
      name: "Top workspaces among sampled workspaces",
    });
    const bars = within(section).getByRole("list", {
      name: "Top workspaces among sampled workspaces",
    });
    const barLinks = within(bars)
      .getAllByRole("link")
      .map((link) => link.getAttribute("href"));
    await showTable("Top workspaces among sampled workspaces");
    const table = screen.getByRole("table", { name: "Top workspaces among sampled workspaces" });
    expect(
      screen.getByText(/^Ranked by chat and eval tokens among sampled workspaces, the \d+ newest/),
    ).toBeInTheDocument();
    const links = within(table).getAllByRole("link");
    expect(links.map((link) => link.getAttribute("href"))).toEqual(barLinks);
    expect(links.length).toBeGreaterThan(0);
    expect(links.length).toBeLessThanOrEqual(10);
    const ids = new Set(backend.state.tenants.map((row) => row.tenant.id));
    for (const link of links) {
      const href = link.getAttribute("href") ?? "";
      expect(href).toMatch(/^\/tenants\//);
      expect(ids.has(decodeURIComponent(href.slice("/tenants/".length)))).toBe(true);
    }
  });

  it("notes skipped or capped sampling only when it happened", async () => {
    renderApp();
    await screen.findByRole("list", { name: "Top workspaces among sampled workspaces" });
    expect(screen.queryByText(/not counted/)).not.toBeInTheDocument();
  });

  it("says which workspaces are not counted when sampling skipped or capped some", async () => {
    const backend = withAi((ai) => {
      ai.skipped_tenants = 2;
      ai.capped = true;
      ai.sampled_tenants = 200;
    });
    renderApp({ backend });
    expect(
      await screen.findByText(
        "AI figures cover only the 200 newest active workspaces; older ones are not counted. 2 workspaces could not be read in time and are not counted.",
      ),
    ).toBeInTheDocument();
  });

  it("still shows usage by model from an older server without the new fields", async () => {
    const backend = withAi((ai) => {
      delete ai.by_provider_model;
      delete ai.eval;
      delete ai.by_tenant;
      delete ai.by_tenant_scope;
    });
    renderApp({ backend });
    await showTable("By model");
    const table = screen.getByRole("table", { name: "AI usage by model" });
    expect(
      within(table)
        .getAllByRole("columnheader")
        .map((h) => h.textContent),
    ).toEqual(["Model", "Runs", "Tokens"]);
    expect(screen.queryByRole("region", { name: "Eval runs" })).not.toBeInTheDocument();
    expect(
      screen.queryByRole("region", { name: "Top workspaces among sampled workspaces" }),
    ).not.toBeInTheDocument();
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
    const code = await within(table).findByText("user.deactivate");
    expect(code.closest("tr")?.querySelector(".icon-chip .lucide-user-x")).not.toBeNull();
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
