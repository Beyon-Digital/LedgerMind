import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import { DataTable } from "@/components/DataTable";
import { createFakeBackend } from "@/test/fake-backend";
import { renderApp } from "@/test/render";
import { setViewportWidth } from "@/test/viewport";

const PHONE = 375;
const TABLET_NARROW = 700;
const TABLET = 900;
const DESKTOP = 1280;

describe("table versus card list", () => {
  it("renders a table with column headers on desktop", async () => {
    setViewportWidth(DESKTOP);
    renderApp({ path: "/tenants" });
    const table = await screen.findByRole("table", { name: "Tenants" });
    expect(
      within(table)
        .getAllByRole("columnheader")
        .map((h) => h.textContent),
    ).toEqual(expect.arrayContaining(["Tenant", "Status", "Plan", "Members"]));
    expect(screen.queryByRole("list", { name: "Tenants" })).not.toBeInTheDocument();
  });

  it("keeps the table at 768px and above", async () => {
    setViewportWidth(TABLET);
    renderApp({ path: "/tenants" });
    expect(await screen.findByRole("table", { name: "Tenants" })).toBeInTheDocument();
  });

  it("renders stacked, whole-row links instead of a table on phones", async () => {
    setViewportWidth(PHONE);
    const backend = createFakeBackend();
    renderApp({ backend, path: "/tenants" });
    const list = await screen.findByRole("list", { name: "Tenants" });
    expect(screen.queryByRole("table")).not.toBeInTheDocument();
    const first = within(list).getAllByRole("listitem")[0] as HTMLElement;
    // Title, status badge and key fields live in one tappable link to the detail page.
    const link = within(first).getByRole("link");
    const tenant = backend.state.tenants[0]?.tenant;
    expect(link).toHaveAttribute("href", `/tenants/${tenant?.id}`);
    expect(link).toHaveTextContent(tenant?.name as string);
    expect(link).toHaveTextContent("Active");
    expect(link).toHaveTextContent(/Members/);
  });

  it("switches to cards between 640 and 767px without the phone chrome", async () => {
    setViewportWidth(TABLET_NARROW);
    renderApp({ path: "/tenants" });
    expect(await screen.findByRole("list", { name: "Tenants" })).toBeInTheDocument();
    expect(screen.queryByRole("table")).not.toBeInTheDocument();
    expect(screen.queryByRole("navigation", { name: "Primary" })).not.toBeInTheDocument();
  });

  it("opens the tenant when a card is tapped", async () => {
    setViewportWidth(PHONE);
    renderApp({ path: "/tenants" });
    const list = await screen.findByRole("list", { name: "Tenants" });
    await userEvent.click(within(list).getAllByRole("link")[0] as HTMLElement);
    expect(await screen.findByRole("button", { name: "Suspend tenant" })).toBeInTheDocument();
    expect(window.location.pathname).toMatch(/^\/tenants\/.+/);
  });

  it("shows card skeletons while loading on phones, a table skeleton on desktop", () => {
    const props = {
      label: "Tenants",
      columns: [{ key: "a", header: "A", render: () => "x" }],
      rows: [],
      getRowId: () => "1",
      isPending: true,
      error: null,
      onRetry: () => undefined,
      empty: { title: "None" },
    };
    setViewportWidth(PHONE);
    const phone = render(<DataTable {...props} />);
    expect(screen.getByRole("status", { name: "Loading tenants" }).tagName).toBe("UL");
    phone.unmount();
    setViewportWidth(DESKTOP);
    render(<DataTable {...props} />);
    expect(screen.getByRole("status", { name: "Loading tenants" }).tagName).toBe("DIV");
  });
});

describe("navigation per breakpoint", () => {
  it("uses a sidebar on desktop and no bottom tab bar", async () => {
    setViewportWidth(DESKTOP);
    renderApp();
    expect(await screen.findByRole("navigation", { name: "Admin sections" })).toBeInTheDocument();
    expect(screen.queryByRole("navigation", { name: "Primary" })).not.toBeInTheDocument();
  });

  it("uses a sidebar rail on tablet", async () => {
    setViewportWidth(TABLET);
    renderApp();
    expect(await screen.findByRole("navigation", { name: "Admin sections" })).toBeInTheDocument();
    expect(screen.queryByRole("navigation", { name: "Primary" })).not.toBeInTheDocument();
  });

  it("uses a bottom tab bar with five areas on phones, and no sidebar or hamburger", async () => {
    setViewportWidth(PHONE);
    renderApp();
    const bar = await screen.findByRole("navigation", { name: "Primary" });
    for (const label of ["Overview", "Tenants", "Users", "Billing"]) {
      expect(within(bar).getByRole("link", { name: label })).toHaveAttribute("href");
    }
    expect(within(bar).getByRole("button", { name: "More" })).toBeInTheDocument();
    expect(screen.queryByRole("navigation", { name: "Admin sections" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Open navigation" })).not.toBeInTheDocument();
  });

  it("tucks AI providers, audit log and sign-out under More", async () => {
    setViewportWidth(PHONE);
    renderApp();
    const bar = await screen.findByRole("navigation", { name: "Primary" });
    await userEvent.click(within(bar).getByRole("button", { name: "More" }));
    const sheet = await screen.findByRole("dialog", { name: "More" });
    expect(within(sheet).getByRole("link", { name: "AI providers" })).toBeInTheDocument();
    expect(within(sheet).getByRole("link", { name: "Audit log" })).toBeInTheDocument();
    expect(within(sheet).getByRole("button", { name: "Sign out" })).toBeInTheDocument();
    await userEvent.click(within(sheet).getByRole("button", { name: "Sign out" }));
    expect(
      await screen.findByRole("heading", { name: "You have been signed out" }),
    ).toBeInTheDocument();
  });

  it("navigates with the tab bar", async () => {
    setViewportWidth(PHONE);
    renderApp();
    const bar = await screen.findByRole("navigation", { name: "Primary" });
    await userEvent.click(within(bar).getByRole("link", { name: "Users" }));
    expect(await screen.findByRole("heading", { name: "Users", level: 1 })).toBeInTheDocument();
    await userEvent.click(within(bar).getByRole("link", { name: "Billing" }));
    expect(
      await screen.findByRole("heading", { name: "Subscriptions", level: 1 }),
    ).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "Plans and prices" })).toBeInTheDocument();
  });
});

describe("phone filters, sheets and actions", () => {
  it("keeps search visible and moves other filters into a sheet with applied chips", async () => {
    setViewportWidth(PHONE);
    const backend = createFakeBackend();
    renderApp({ backend, path: "/tenants" });
    await screen.findByRole("list", { name: "Tenants" });
    expect(screen.getByRole("searchbox", { name: "Search tenants" })).toBeInTheDocument();
    expect(screen.queryByRole("combobox", { name: "Status" })).not.toBeInTheDocument();

    await userEvent.click(screen.getByRole("button", { name: "Filters" }));
    const sheet = await screen.findByRole("dialog", { name: "Filters" });
    await userEvent.click(within(sheet).getByRole("combobox", { name: "Status" }));
    await userEvent.click(await screen.findByRole("option", { name: "Suspended" }));
    await userEvent.click(within(sheet).getByRole("button", { name: "Done" }));

    await waitFor(() =>
      expect(backend.calls.some((c) => c.query.status === "SUSPENDED")).toBe(true),
    );
    const chips = await screen.findByRole("list", { name: "Applied filters" });
    expect(within(chips).getByText("Status: Suspended")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Filters (1)" })).toBeInTheDocument();
  });

  it("opens confirmations as a bottom sheet with the primary action pinned", async () => {
    setViewportWidth(PHONE);
    const backend = createFakeBackend();
    const id = backend.state.tenants.find((row) => row.tenant.status === "ACTIVE")?.tenant.id;
    renderApp({ backend, path: `/tenants/${id}` });
    const actions = await screen.findByRole("region", { name: "Page actions" });
    await userEvent.click(within(actions).getByRole("button", { name: "Suspend tenant" }));
    const sheet = await screen.findByRole("dialog", { name: "Suspend tenant" });
    expect(sheet.tagName).toBe("DIALOG");
    expect(sheet.className).not.toContain("astryx-dialog");
    expect(sheet.querySelector(".sheet-footer")).not.toBeNull();
    const confirm = within(sheet).getByRole("button", { name: "Suspend tenant" });
    expect(confirm).toHaveAttribute("aria-disabled", "true");
  });

  it("shows the detail page's primary action in a sticky bar on phones only", async () => {
    const backend = createFakeBackend();
    const id = backend.state.tenants[0]?.tenant.id;
    setViewportWidth(PHONE);
    const phone = renderApp({ backend, path: `/tenants/${id}` });
    expect(await screen.findByRole("region", { name: "Page actions" })).toBeInTheDocument();
    phone.unmount();
    setViewportWidth(DESKTOP);
    renderApp({ backend, path: `/tenants/${id}` });
    await screen.findByRole("button", { name: "Suspend tenant" });
    expect(screen.queryByRole("region", { name: "Page actions" })).not.toBeInTheDocument();
  });

  it("lets a tap on the chart read a day's value", async () => {
    setViewportWidth(PHONE);
    renderApp();
    const group = await screen.findByRole("group", { name: /Signups chart/ });
    expect(group).toHaveAttribute("tabindex", "0");
    await userEvent.type(group, "{ArrowLeft}{ArrowLeft}");
    expect(screen.getByText(/\d{4}-\d{2}-\d{2}: \d+ tenants, \d+ users/)).toBeInTheDocument();
  });
});
