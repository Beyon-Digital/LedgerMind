import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import { createFakeBackend } from "@/test/fake-backend";
import { renderApp } from "@/test/render";
import { expectMessage } from "@/test/utils";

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
