import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import * as finance from "../../lib/finance";
import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import { AccountsPage } from "./AccountsPage";

vi.mock("../workbench/Workbench", async (original) => ({
  ...(await original<typeof import("../workbench/Workbench")>()),
  useBookScope: () => ({
    bookId: "book-1",
    setBookId: () => undefined,
    books: [],
    loading: false,
    error: null,
  }),
}));

const ACCOUNTS: finance.BookAccount[] = [
  {
    id: "a1",
    account_number: "1000",
    account_name: "Operating cash",
    account_type: "ASSET",
    is_active: true,
    balance: "1250.0000",
  },
  {
    id: "a2",
    account_number: "2000",
    account_name: "Old loan",
    account_type: "LIABILITY",
    is_active: false,
    balance: "0.0000",
  },
];

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  render(
    <QueryClientProvider client={client}>
      <AccountsPage />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: "accounts-tenant" }],
    active_tenant_context: "accounts-tenant",
  });
  vi.spyOn(finance, "listBookAccounts").mockResolvedValue(ACCOUNTS);
});
afterEach(() => {
  cleanup();
  clearWorkspace();
  vi.restoreAllMocks();
});

describe("AccountsPage", () => {
  it("shows one row per account: number and name, type beneath, balance, a badge only when inactive", async () => {
    mount();
    const list = await screen.findByRole("list", { name: "Accounts" });
    const [cash, loan] = within(list).getAllByRole("listitem");
    expect(within(cash!).getByRole("link")).toHaveAttribute(
      "href",
      "/app/tools/accounting/accounts/1000",
    );
    expect(within(cash!).getByText("1000 Operating cash")).toBeTruthy();
    expect(within(cash!).getByText("Asset")).toBeTruthy();
    expect(within(cash!).getByText("1250.0000")).toBeTruthy();
    expect(within(cash!).queryByText("Active")).toBeNull();
    expect(within(cash!).queryByText("Inactive")).toBeNull();
    expect(within(loan!).getByText("Inactive")).toBeTruthy();
    // No repeated label/value lines per account.
    expect(screen.queryByText("Status")).toBeNull();
    expect(screen.queryByText("Balance")).toBeNull();
  });

  it("filters by number, name or type, and says so when nothing matches", async () => {
    const user = userEvent.setup();
    mount();
    await screen.findByRole("list", { name: "Accounts" });
    await user.type(screen.getByRole("searchbox", { name: "Search accounts" }), "liability");
    expect(screen.queryByText("1000 Operating cash")).toBeNull();
    expect(screen.getByText("2000 Old loan")).toBeTruthy();
    await user.clear(screen.getByRole("searchbox", { name: "Search accounts" }));
    await user.type(screen.getByRole("searchbox", { name: "Search accounts" }), "zzz");
    expect(screen.getByText("No accounts match.")).toBeTruthy();
  });

  it("offers a first account when the chart is empty", async () => {
    vi.spyOn(finance, "listBookAccounts").mockResolvedValue([]);
    mount();
    expect(await screen.findByText("Your chart is empty.")).toBeTruthy();
    expect(screen.getAllByRole("button", { name: "New account" }).length).toBeGreaterThan(0);
  });
});
