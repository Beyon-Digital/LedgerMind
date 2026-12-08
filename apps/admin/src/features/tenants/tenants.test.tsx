import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import { createFakeBackend } from "@/test/fake-backend";
import { renderApp } from "@/test/render";
import { expectMessage, tabularNumbersClass } from "@/test/utils";
import { setViewportWidth } from "@/test/viewport";

function firstTenantId(backend: ReturnType<typeof createFakeBackend>): string {
  return (
    backend.state.tenants.find((row) => row.tenant.status === "ACTIVE") as {
      tenant: { id: string };
    }
  ).tenant.id;
}

describe("tenants", () => {
  it("lists tenants with Load more using the cursor", async () => {
    const backend = createFakeBackend({ tenantCount: 30 });
    renderApp({ backend, path: "/tenants" });
    const table = await screen.findByRole("table", { name: "Tenants" });
    expect(within(table).getAllByRole("row")).toHaveLength(26); // header + 25
    await userEvent.click(screen.getByRole("button", { name: "Load more" }));
    await waitFor(() => expect(within(table).getAllByRole("row")).toHaveLength(31));
    expect(screen.queryByRole("button", { name: "Load more" })).not.toBeInTheDocument();
    const paged = backend.calls.filter((call) => call.path === "/tenants");
    expect(paged[0]?.query.cursor).toBeUndefined();
    expect(paged[1]?.query.cursor).toBeTruthy();
  });

  it("filters by search text, sending it to the API", async () => {
    const backend = createFakeBackend({ tenantCount: 30 });
    renderApp({ backend, path: "/tenants" });
    await screen.findByRole("table", { name: "Tenants" });
    await userEvent.type(screen.getByRole("searchbox", { name: /search tenants/i }), "Globex");
    await waitFor(() =>
      expect(backend.calls.some((call) => call.query.search === "Globex")).toBe(true),
    );
    const table = await screen.findByRole("table", { name: "Tenants" });
    await waitFor(() => {
      for (const link of within(table).getAllByRole("link"))
        expect(link).toHaveTextContent(/Globex/);
    });
  });

  it("shows an empty state with a recovery action when nothing matches", async () => {
    renderApp({ path: "/tenants" });
    await screen.findByRole("table", { name: "Tenants" });
    await userEvent.type(screen.getByRole("searchbox", { name: /search tenants/i }), "zzzz-none");
    expect(await screen.findByText("No tenants match these filters.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Clear filters" }));
    expect(await screen.findByRole("table", { name: "Tenants" })).toBeInTheDocument();
  });

  it("shows an error state with retry when the list fails", async () => {
    const backend = createFakeBackend();
    let fail = true;
    const original = backend.handle;
    backend.handle = (method, target, body, bearer) =>
      fail && target.includes("/tenants")
        ? {
            status: 500,
            body: { error: { code: "INTERNAL", message: "Database is unavailable." } },
          }
        : original(method, target, body, bearer);
    renderApp({ backend, path: "/tenants" });
    expect(await screen.findByText("Database is unavailable.")).toBeInTheDocument();
    fail = false;
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("table", { name: "Tenants" })).toBeInTheDocument();
  });
});

describe("suspend and reactivate", () => {
  it("requires a reason: the confirm button does nothing until one is typed", async () => {
    const backend = createFakeBackend();
    const id = firstTenantId(backend);
    renderApp({ backend, path: `/tenants/${id}` });
    await userEvent.click(await screen.findByRole("button", { name: "Suspend tenant" }));

    const dialog = await screen.findByRole("dialog");
    const confirm = within(dialog).getByRole("button", { name: "Suspend tenant" });
    expect(confirm).toHaveAttribute("aria-disabled", "true");
    await userEvent.click(confirm);
    expect(backend.calls.some((call) => call.path.endsWith("/suspend"))).toBe(false);

    // Whitespace is not a reason.
    await userEvent.type(within(dialog).getByRole("textbox", { name: /reason/i }), "   ");
    await userEvent.click(confirm);
    expect(backend.calls.some((call) => call.path.endsWith("/suspend"))).toBe(false);

    await userEvent.type(
      within(dialog).getByRole("textbox", { name: /reason/i }),
      "Chargeback dispute",
    );
    expect(confirm).not.toHaveAttribute("aria-disabled", "true");
    await userEvent.click(confirm);

    await waitFor(() =>
      expect(backend.calls.some((call) => call.path.endsWith("/suspend"))).toBe(true),
    );
    const call = backend.calls.find((c) => c.path.endsWith("/suspend"));
    expect(call?.body).toEqual({ reason: "Chargeback dispute" });
    // Detail refetches and the page now offers Reactivate.
    expect(await screen.findByRole("button", { name: "Reactivate tenant" })).toBeInTheDocument();
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(backend.state.audit[0]?.action).toBe("tenant.suspend");
  });

  it("cancel closes the dialog without calling the API", async () => {
    const backend = createFakeBackend();
    renderApp({ backend, path: `/tenants/${firstTenantId(backend)}` });
    await userEvent.click(await screen.findByRole("button", { name: "Suspend tenant" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(backend.calls.some((call) => call.method === "POST")).toBe(false);
  });

  it("shows the server's message inline when the action fails", async () => {
    const backend = createFakeBackend();
    const id = firstTenantId(backend);
    const original = backend.handle;
    backend.handle = (method, target, body, bearer) =>
      target.endsWith("/suspend")
        ? {
            status: 409,
            body: { error: { code: "CONFLICT", message: "Tenant is already suspended." } },
          }
        : original(method, target, body, bearer);
    renderApp({ backend, path: `/tenants/${id}` });
    await userEvent.click(await screen.findByRole("button", { name: "Suspend tenant" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.type(within(dialog).getByRole("textbox", { name: /reason/i }), "Test");
    await userEvent.click(within(dialog).getByRole("button", { name: "Suspend tenant" }));
    await expectMessage(within(dialog), "Tenant is already suspended.");
    expect(screen.getByRole("dialog")).toBeInTheDocument();
  });
});

async function showTable(region: string) {
  const section = await screen.findByRole("region", { name: region });
  await userEvent.click(within(section).getByRole("button", { name: "Show table" }));
}

describe("tenant AI usage", () => {
  /** Seeded tenants by index: 0 ran chat on three models and evals, 6 ran nothing, 16 is provisioning. */
  const tenantAt = (backend: ReturnType<typeof createFakeBackend>, index: number) =>
    (backend.state.tenants[index] as { tenant: { id: string } }).tenant.id;

  it("shows usage by provider and model and eval runs, with tabular numbers", async () => {
    const tabular = tabularNumbersClass();
    const backend = createFakeBackend();
    const id = tenantAt(backend, 0);
    renderApp({ backend, path: `/tenants/${id}` });

    // Ranked bars lead; the tables with every column are one press away.
    const bars = await screen.findByRole("list", { name: "AI tokens by model" });
    expect(within(bars).getAllByRole("listitem")).toHaveLength(3);
    expect(within(bars).getByText("135,000 tokens")).toHaveClass(tabular);
    const evalBars = screen.getByRole("list", { name: "Eval tokens by model" });
    expect(within(evalBars).getByText("80,000 tokens")).toHaveClass(tabular);
    expect(screen.queryByRole("table", { name: "AI usage by provider and model" })).toBeNull();
    await showTable("By provider and model");
    await showTable("Eval runs");

    const table = screen.getByRole("table", { name: "AI usage by provider and model" });
    expect(within(table).getAllByRole("row")).toHaveLength(4); // header + 3 pairs
    expect(within(table).getByText("openrouter-eu")).toBeInTheDocument();
    expect(within(table).getByText("anthropic/claude-sonnet-4.5-2025-09-29")).toBeInTheDocument();
    const gpt4oTokens = within(table).getByText("135,000");
    expect(gpt4oTokens).toHaveClass(tabular);
    expect(gpt4oTokens.closest("td")).toHaveTextContent("135,000");

    const evals = screen.getByRole("table", { name: "Eval runs" });
    expect(within(evals).getAllByRole("row")).toHaveLength(2);
    expect(within(evals).getByText("80,000")).toHaveClass(tabular);

    const section = screen.getByRole("region", { name: "AI usage" });
    expect(within(section).getByText("Eval tokens")).toBeInTheDocument();
    expect(within(section).getByText("225,000")).toHaveClass(tabular); // chat tokens

    const call = backend.calls.find((c) => c.path === `/tenants/${id}/ai-usage`);
    expect(call?.query.days).toBe("30");
  });

  it("refetches with the new days when the range changes", async () => {
    const backend = createFakeBackend();
    const id = tenantAt(backend, 0);
    renderApp({ backend, path: `/tenants/${id}` });
    const section = await screen.findByRole("region", { name: "AI usage" });
    await screen.findByRole("list", { name: "AI tokens by model" });
    await userEvent.click(within(section).getByRole("radio", { name: "90 days" }));
    await waitFor(() =>
      expect(
        backend.calls.some((c) => c.path === `/tenants/${id}/ai-usage` && c.query.days === "90"),
      ).toBe(true),
    );
    await showTable("By provider and model");
    const table = await screen.findByRole("table", { name: "AI usage by provider and model" });
    expect(await within(table).findByText("270")).toBeInTheDocument(); // gpt-4o runs over 90 days
  });

  it("says when the workspace ran no AI in the period", async () => {
    const backend = createFakeBackend();
    renderApp({ backend, path: `/tenants/${tenantAt(backend, 6)}` });
    expect(await screen.findByText("No AI runs in this period.")).toBeInTheDocument();
    expect(screen.queryByRole("list", { name: "AI tokens by model" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Show table" })).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Show 90 days" }));
    await waitFor(() => expect(screen.getByRole("radio", { name: "90 days" })).toBeChecked());
  });

  it("says the workspace cannot be read when the server reports it unavailable", async () => {
    const backend = createFakeBackend();
    renderApp({ backend, path: `/tenants/${tenantAt(backend, 16)}` });
    expect(
      await screen.findByText(
        "This workspace is still being set up, so its AI usage cannot be read.",
      ),
    ).toBeInTheDocument();
    expect(screen.queryByText("No AI runs in this period.")).not.toBeInTheDocument();
  });

  it("names an unreachable workspace database", async () => {
    const backend = createFakeBackend();
    const id = tenantAt(backend, 0);
    const original = backend.handle;
    backend.handle = (method, target, body, bearer) => {
      const result = original(method, target, body, bearer);
      if (target.includes("/ai-usage")) {
        Object.assign(result.body as object, {
          available: false,
          unavailable_reason: "workspace_unavailable",
        });
      }
      return result;
    };
    renderApp({ backend, path: `/tenants/${id}` });
    expect(
      await screen.findByText(
        "This workspace's database cannot be reached, so its AI usage is unknown.",
      ),
    ).toBeInTheDocument();
  });

  it("shows the error with a retry that reloads the usage", async () => {
    const backend = createFakeBackend();
    const id = tenantAt(backend, 0);
    let fail = true;
    const original = backend.handle;
    backend.handle = (method, target, body, bearer) =>
      fail && target.includes("/ai-usage")
        ? {
            status: 503,
            body: {
              error: {
                code: "DEPENDENCY_UNAVAILABLE",
                message: "The workspace database did not answer in time.",
              },
            },
          }
        : original(method, target, body, bearer);
    renderApp({ backend, path: `/tenants/${id}` });
    const section = await screen.findByRole("region", { name: "AI usage" });
    expect(
      await within(section).findByText("The workspace database did not answer in time."),
    ).toBeInTheDocument();
    expect(within(section).getByText("Could not load AI usage")).toBeInTheDocument();
    fail = false;
    await userEvent.click(within(section).getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("list", { name: "AI tokens by model" })).toBeInTheDocument();
  });

  it("lists usage as cards on a phone, keeping long model ids", async () => {
    setViewportWidth(375);
    const backend = createFakeBackend();
    renderApp({ backend, path: `/tenants/${tenantAt(backend, 0)}` });
    const bars = await screen.findByRole("list", { name: "AI tokens by model" });
    expect(within(bars).getByText("anthropic/claude-sonnet-4.5-2025-09-29")).toBeInTheDocument();
    await showTable("By provider and model");
    const list = await screen.findByRole("list", { name: "AI usage by provider and model" });
    expect(within(list).getByText("anthropic/claude-sonnet-4.5-2025-09-29")).toBeInTheDocument();
    expect(
      screen.queryByRole("table", { name: "AI usage by provider and model" }),
    ).not.toBeInTheDocument();
  });
});
