import { cleanup, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it } from "vitest";
import type { Overview } from "@finops/api-client";
import { workspaceKeys } from "../../lib/query";
import { displayMoney } from "../../lib/finance";
import { HomePage } from "./HomePage";

const clients: QueryClient[] = [];
afterEach(() => {
  cleanup();
  clients.splice(0).forEach((client) => client.clear());
});

function renderActivity(amount: string): void {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  clients.push(client);
  const overview: Overview = {
    total_assets: "0.0000",
    receivables: "0.0000",
    receivable_count: 0,
    payables: "0.0000",
    payable_count: 0,
    net_income: "0.0000",
    money_in: "0.0000",
    money_out: "0.0000",
    chart: [],
    activity: [
      {
        id: "synthetic-line",
        journal_entry_id: "synthetic-journal",
        posted_at: "2026-10-25T12:00:00+00:00",
        description: "Synthetic posted activity",
        account_name: "Synthetic account",
        debit_amount: amount,
        credit_amount: "0.0000",
      },
    ],
  };
  client.setQueryData(workspaceKeys.overview(), overview);
  client.setQueryData(workspaceKeys.suggestions(), []);
  client.setQueryData(workspaceKeys.entityProfile(), { functional_currency: "INR" });
  render(
    <QueryClientProvider client={client}>
      <HomePage />
    </QueryClientProvider>,
  );
}

describe("exact recent activity rendering", () => {
  it.each([
    ["12500.0000", "12,500.0000"],
    ["-12500.1250", "-12,500.1250"],
    ["999999999999999999999999.9999", "999,999,999,999,999,999,999,999.9999"],
    ["0.0001", "0.0001"],
  ])("preserves %s through the real journal rollup and UI", async (wire, expected) => {
    renderActivity(wire);
    const amount = await screen.findByText(expected, { exact: true });
    expect(amount).toBeVisible();
    expect(amount.closest("button")).toHaveTextContent("Synthetic posted activity");
  });

  it("keeps raw wire validation strict instead of guessing currency or locale separators", () => {
    for (const invalidWire of ["12,500.0000", "₹12,500.0000", "12.500,0000", "USD 12500.0000"]) {
      expect(displayMoney(invalidWire)).toBe("—");
    }
  });
});
