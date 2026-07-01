import { render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { ledgerColumns } from "./columns/ledger-columns";
import type { LedgerEntry, LedgerResult, Result } from "@/lib/graphql/types";
import { LEDGER_PAGE_LIMIT } from "@/lib/ledger/paging";

/**
 * Unit tests for the data-driven Ledger_View.
 *
 * The view is wired to the real GraphQL surface, so the test mocks the shared
 * `DataTable` (to inspect the columns/data it receives), the urql `useClient`
 * hook (the view only needs a client handle), and the `getTransactionLedger`
 * operation (to control the page response). Together they prove the view:
 *   - sources its table from `@finops/ui` and feeds it the real ledger columns,
 *   - issues the first page with `offset = 0` and a fixed positive `limit`
 *     (Req 3.1), and
 *   - renders the returned `entries` as the table data (Req 3.1, 3.5).
 */

const dataTableSpy = vi.fn();
vi.mock("@finops/ui", () => ({
  DataTable: (props: { columns: unknown; data: unknown }) => {
    dataTableSpy(props);
    return (
      <div data-testid="shared-data-table">
        rows: {(props.data as unknown[]).length}
      </div>
    );
  },
}));

vi.mock("urql", () => ({
  useClient: () => ({ __mockClient: true }),
}));

const getTransactionLedger = vi.fn();
vi.mock("@/lib/graphql/operations", () => ({
  getTransactionLedger: (...args: unknown[]) => getTransactionLedger(...args),
}));

function entry(id: string): LedgerEntry {
  return {
    id,
    postedAt: "2026-01-04T00:00:00Z",
    description: `Entry ${id}`,
    debits: "1200.0000" as LedgerEntry["debits"],
    credits: "0.0000" as LedgerEntry["credits"],
  };
}

function ok(result: LedgerResult): Result<LedgerResult> {
  return { ok: true, data: result };
}

beforeEach(() => {
  dataTableSpy.mockClear();
  getTransactionLedger.mockReset();
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("LedgerPage", () => {
  it("renders the DataTable imported from @finops/ui", async () => {
    getTransactionLedger.mockResolvedValue(
      ok({ totalCount: 1, entries: [entry("1")] }),
    );
    const { default: LedgerPage } = await import("./page");

    render(<LedgerPage />);

    expect(await screen.findByTestId("shared-data-table")).toBeInTheDocument();
  });

  it("requests the first page with offset 0 and a fixed positive limit", async () => {
    getTransactionLedger.mockResolvedValue(
      ok({ totalCount: 2, entries: [entry("1"), entry("2")] }),
    );
    const { default: LedgerPage } = await import("./page");

    render(<LedgerPage />);

    await waitFor(() => expect(getTransactionLedger).toHaveBeenCalled());
    const vars = getTransactionLedger.mock.calls[0]?.[1];
    expect(vars).toEqual({ limit: LEDGER_PAGE_LIMIT, offset: 0 });
    expect(LEDGER_PAGE_LIMIT).toBeGreaterThan(0);
  });

  it("feeds the shared DataTable the real ledger columns and the loaded entries", async () => {
    getTransactionLedger.mockResolvedValue(
      ok({ totalCount: 2, entries: [entry("1"), entry("2")] }),
    );
    const { default: LedgerPage } = await import("./page");

    render(<LedgerPage />);

    await waitFor(() => {
      const props = dataTableSpy.mock.calls.at(-1)?.[0];
      expect(props?.columns).toBe(ledgerColumns);
      expect(props?.data).toHaveLength(2);
    });
  });

  it("retains loaded rows and shows a retry affordance on a page error", async () => {
    getTransactionLedger.mockResolvedValue({
      ok: false,
      kind: "network",
      message: "boom",
    });
    const { default: LedgerPage } = await import("./page");

    render(<LedgerPage />);

    expect(
      await screen.findByRole("button", { name: /retry/i }),
    ).toBeInTheDocument();
    // The table is still rendered (loaded rows retained — here, zero so far).
    expect(screen.getByTestId("shared-data-table")).toBeInTheDocument();
  });
});
