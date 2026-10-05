import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import "./accounting-api"; // side-effect: wires configureClientEnvironment for requestJson
import { isMoneyString } from "@finops/api-client";

import { JournalEntryModal } from "../features/accounting/AccountsPage";
import { resolveActiveWorkspace, clearWorkspace } from "./active-workspace";
import { displayMoney, journalTotals, listBookAccounts, INVALID_MONEY_MARKER } from "./finance";
import { createAppQueryClient } from "./query";

/**
 * HC11-B — fixture assertions the retired `{app,components,lib}` suites were
 * still proving, re-expressed on the canonical surface before those trees
 * were deleted. Each `describe` names the fixture it replaces.
 *
 *  - `components/money-cell*`        → `displayMoney` / `isMoneyString`:
 *    invalid input yields the error marker, never a numeric approximation.
 *  - `components/journal-entry-form*` → `journalTotals` + the live
 *    `JournalEntryModal` submit gate: exact-decimal balance, invalid input
 *    keeps the gate closed.
 *  - `app/(dashboard)/accounts/page*` → `listBookAccounts` completeness:
 *    rows missing a rendered field are dropped, never shown as placeholders.
 *  - `lib/graphql/client*.test.ts`    → request wiring: every scoped call
 *    carries the bearer token AND the explicit tenant header.
 */

const TENANTS = {
  tenant_mappings: [{ tenant_id: "tenant-a", label: "Alpha" }],
};

function jsonResponse(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function stubFetch(handler: (url: string, init: RequestInit) => Response | Promise<Response>) {
  const fetchMock = vi
    .fn()
    .mockImplementation((url: string, init: RequestInit) => Promise.resolve(handler(url, init)));
  vi.stubGlobal("fetch", fetchMock);
  return fetchMock;
}

const readResponse = (data: unknown) => jsonResponse(200, { ok: true, data });

const ACCOUNT = (n: string, over: Record<string, unknown> = {}): object => ({
  id: `id-${n}`,
  account_number: n,
  account_name: `Account ${n}`,
  account_type: "asset",
  is_active: true,
  balance: "1200.0000",
  ...over,
});

beforeEach(() => {
  localStorage.clear();
  clearWorkspace();
  resolveActiveWorkspace({ ...TENANTS, active_tenant_context: "tenant-a" });
});
afterEach(() => {
  vi.unstubAllGlobals();
  clearWorkspace();
});

describe("displayMoney (ported from components/money-cell)", () => {
  it("renders a valid Monetary_String verbatim — grouped form comes from the wire", () => {
    expect(displayMoney("1200.0000")).toBe("1200.0000");
    expect(displayMoney("-3450.7500")).toBe("-3450.7500");
    expect(displayMoney(" 12.3400 ")).toBe("12.3400");
  });

  it("invalid input yields the error marker, never an approximation", () => {
    for (const bad of ["abc", "1.2.3", "", "NaN", "12,00", "1e5", "Infinity"]) {
      expect(displayMoney(bad)).toBe(INVALID_MONEY_MARKER);
    }
    // null/undefined wire holes mark, never coerce to "0.0000".
    expect(displayMoney(null)).toBe(INVALID_MONEY_MARKER);
    expect(displayMoney(undefined)).toBe(INVALID_MONEY_MARKER);
  });

  it("isMoneyString is the codec's own acceptance rule — no exponent/space junk", () => {
    expect(isMoneyString("0.0000")).toBe(true);
    expect(isMoneyString("-9999999999999999999999.9999")).toBe(true);
    expect(isMoneyString("1e5")).toBe(false);
    expect(isMoneyString("0x10")).toBe(false);
  });
});

describe("journalTotals (ported from journal-entry-form computeTotals)", () => {
  it("empty fields read as zero — an untouched form is balanced", () => {
    const totals = journalTotals([{ debit: "", credit: "" }]);
    expect(totals).toMatchObject({
      debitTotal: "0.0000",
      creditTotal: "0.0000",
      difference: "0.0000",
      balanced: true,
      valid: true,
    });
  });

  it("sums in exact decimal — the float trap never opens", () => {
    const totals = journalTotals([
      { debit: "0.1", credit: "" },
      { debit: "0.2", credit: "0.3" },
    ]);
    expect(totals.debitTotal).toBe("0.3000");
    expect(totals.creditTotal).toBe("0.3000");
    expect(totals.difference).toBe("0.0000");
    expect(totals.balanced).toBe(true);
  });

  it("unbalanced drafts report the exact difference", () => {
    const totals = journalTotals([
      { debit: "25.0000", credit: "0.0000" },
      { debit: "0.0000", credit: "10.0000" },
    ]);
    expect(totals.balanced).toBe(false);
    expect(totals.difference).toBe("15.0000");
  });

  it("an unparseable amount marks the draft invalid but totals still compute", () => {
    const totals = journalTotals([
      { debit: "abc", credit: "0.0000" },
      { debit: "10.0000", credit: "0.0000" },
    ]);
    expect(totals.valid).toBe(false);
    expect(totals.debitTotal).toBe("10.0000");
  });
});

describe("JournalEntryModal submit gate (ported from Property 10)", () => {
  function renderModal() {
    const client = createAppQueryClient();
    render(
      <QueryClientProvider client={client}>
        <JournalEntryModal
          open
          bookId="book-1"
          onClose={() => undefined}
          onSaved={() => undefined}
        />
      </QueryClientProvider>,
    );
    return screen.getByRole("button", { name: "Post entry" });
  }

  it("an untouched (empty-line) form reads as balanced — the gate mirrors the wire rule", () => {
    const button = renderModal();
    expect(button).toBeEnabled();
    expect(screen.getByTestId("journal-totals").textContent).toContain("0.0000");
  });

  it("the gate closes while debits do not equal credits, opens at exact balance", async () => {
    const button = renderModal();
    // Placeholders repeat per line: [l1.debit, l1.credit, l2.debit, l2.credit].
    const fields = screen.getAllByPlaceholderText("0.0000");
    // One-sided amount → closed.
    fireEvent.change(fields[0]!, { target: { value: "25.0000" } });
    await waitFor(() => expect(button).toBeDisabled());
    // Balance it exactly → open.
    fireEvent.change(fields[1]!, { target: { value: "25.0000" } });
    await waitFor(() => expect(button).toBeEnabled());
  });

  it("an invalid amount keeps the gate closed — no approximation unlocks it", async () => {
    const button = renderModal();
    const debit = screen.getAllByPlaceholderText("0.0000")[0]!;
    fireEvent.change(debit, { target: { value: "not-money" } });
    await waitFor(() => expect(button).toBeDisabled());
  });
});

describe("account completeness (ported from accounts-page Property 6)", () => {
  it("listBookAccounts drops rows missing any rendered field", async () => {
    stubFetch(() =>
      readResponse({
        items: [
          ACCOUNT("1000"),
          ACCOUNT("2000", { balance: undefined }),
          ACCOUNT("3000", { account_name: undefined }),
          ACCOUNT("4000", { account_number: undefined }),
        ],
        next_cursor: null,
      }),
    );
    const accounts = await listBookAccounts("book-1");
    expect(accounts.map((a) => a.account_number)).toEqual(["1000"]);
  });
});

describe("scoped request headers (ported from graphql client Property 1)", () => {
  it("every scoped call carries the bearer AND the explicit tenant id", async () => {
    localStorage.setItem("ledgermind.access_token", "tok-ported");
    const fetchMock = stubFetch(() => readResponse({ items: [], next_cursor: null }));
    await listBookAccounts("book-1");
    const headers = new Headers(fetchMock.mock.calls[0]?.[1]?.headers);
    expect(headers.get("authorization")).toBe("Bearer tok-ported");
    expect(headers.get("x-tenant-id")).toBe("tenant-a");
  });
});
