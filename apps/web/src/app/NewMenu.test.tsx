import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { NEW_ITEMS } from "../lib/adaptive/actions";
import { forgetEverything, readMemory, recordVisit } from "../lib/adaptive/store";
import * as preferences from "../lib/preferences";
import { NewMenu } from "./NewMenu";

afterEach(() => {
  cleanup();
  forgetEverything();
  vi.restoreAllMocks();
  window.history.replaceState(null, "", "/");
});

async function openMenu(denied: string[] = []) {
  vi.spyOn(preferences, "getDeniedOperations").mockResolvedValue(new Set(denied));
  render(
    <QueryClientProvider client={new QueryClient()}>
      <NewMenu>
        <button type="button">New</button>
      </NewMenu>
    </QueryClientProvider>,
  );
  await userEvent.click(screen.getByRole("button", { name: "New" }));
  return screen.findByRole("menu");
}

const rows = (menu: HTMLElement, group: string) =>
  within(within(menu).getByRole("group", { name: group }))
    .getAllByRole("menuitem")
    .map((row) => row.textContent);

describe("+ New", () => {
  it("groups what can be started, with no Frequent before anything is used", async () => {
    const menu = await openMenu();
    expect(within(menu).queryByRole("group", { name: "Frequent" })).not.toBeInTheDocument();
    expect(rows(menu, "Customer")).toEqual([
      "Invoice",
      "Quote",
      "Sales order",
      "Receive payment",
      "Credit note",
      "Customer",
    ]);
    expect(rows(menu, "Vendor")).toEqual([
      "Bill",
      "Expense",
      "Purchase order",
      "Pay bills",
      "Vendor",
    ]);
    expect(rows(menu, "Other")).toEqual(["Journal entry", "Item", "Upload document"]);
  });

  it("puts the three most used first, most used on top", async () => {
    const used = (target: string, times: number) => {
      for (let i = 0; i < times; i += 1) recordVisit("default", target, "");
    };
    used("/app/money/bills/new", 4);
    used("new:vendor", 3);
    used("/app/money/invoices/new", 2);
    used("new:item", 1);
    // Looking at a list is not starting a record on it.
    used("/app/tools/customers", 9);
    const menu = await openMenu();
    expect(rows(menu, "Frequent")).toEqual(["Bill", "Vendor", "Invoice"]);
  });

  it("opens the choice and remembers one whose screen is also a list", async () => {
    const menu = await openMenu();
    await userEvent.click(within(menu).getByRole("menuitem", { name: "Vendor" }));
    expect(window.location.pathname + window.location.search).toBe("/app/tools/vendors?new=1");
    expect(readMemory("default").visits.map((visit) => visit.to)).toEqual(["new:vendor"]);
  });

  it("leaves out what the person may not do", async () => {
    const menu = await openMenu(["journal.post"]);
    await waitFor(() =>
      expect(
        within(menu).queryByRole("menuitem", { name: "Journal entry" }),
      ).not.toBeInTheDocument(),
    );
  });

  it("only links into the app", () => {
    for (const entry of NEW_ITEMS) expect(entry.href).toMatch(/^\/app\/[a-z/-]+(\?new=\w+)?$/);
  });
});

describe("+ New on a phone", () => {
  const desktop = window.innerWidth;
  afterEach(() => {
    window.innerWidth = desktop;
  });

  it("opens a sheet from the bottom, and a choice closes it", async () => {
    window.innerWidth = 390;
    vi.spyOn(preferences, "getDeniedOperations").mockResolvedValue(new Set());
    render(
      <QueryClientProvider client={new QueryClient()}>
        <NewMenu>
          <button type="button">New</button>
        </NewMenu>
      </QueryClientProvider>,
    );
    await userEvent.click(screen.getByRole("button", { name: "New" }));
    const sheet = await screen.findByRole("dialog", { name: "New" });
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(within(sheet).getByRole("group", { name: "Vendor" })).toBeVisible();
    await userEvent.click(within(sheet).getByRole("button", { name: "Bill" }));
    expect(window.location.pathname).toBe("/app/money/bills/new");
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });
});
