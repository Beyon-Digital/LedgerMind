"use client";

import { DataTable } from "@finops/ui";
import type { ColumnDef } from "@tanstack/react-table";
import { useCallback, useEffect, useRef, useState } from "react";
import { useClient } from "urql";

import { MoneyCell } from "@/components/money-cell";
import { useTenantContext } from "@/lib/auth/tenant-context";
import { getAccountBalances } from "@/lib/graphql/operations";
import type { AccountBalance, ResultErrorKind } from "@/lib/graphql/types";

import { selectRenderableAccounts } from "./account-selection";

/**
 * Account_Balances_View — chart-of-accounts balances from `getAccountBalances`.
 *
 * Responsibilities (design Component 6):
 * - Request balances for the `Active_Tenant_Context` and render
 *   `accountNumber`/`accountName`/`balance`, the `balance` right-aligned
 *   `tabular-nums` via the shared {@link MoneyCell} (Req 4.1, 4.2).
 * - Empty list → an empty-state message, never an error (Req 4.3).
 * - Omit any account missing `accountNumber`/`accountName`/`balance` rather than
 *   rendering it with placeholder values (Req 4.4) — see
 *   {@link selectRenderableAccounts}.
 * - A request error → an error state with a retry affordance, and never render
 *   partial or stale balances as current (Req 4.5): each fetch first replaces
 *   the view with a loading state, and an error response clears any previously
 *   loaded rows.
 *
 * The view re-requests whenever the `Active_Tenant_Context` (and therefore the
 * request `epoch`) changes (Req 5.3), and a per-request guard discards a
 * superseded in-flight response so a stale context's balances never render.
 */

/** Column definitions for the balances table; `balance` renders via MoneyCell. */
const accountColumns: ColumnDef<AccountBalance>[] = [
  {
    accessorKey: "accountNumber",
    header: "Account #",
    cell: ({ row }) => (
      <span className="font-mono tabular-nums">{row.original.accountNumber}</span>
    ),
  },
  {
    accessorKey: "accountName",
    header: "Account Name",
  },
  {
    accessorKey: "balance",
    header: () => <div className="text-right">Balance</div>,
    cell: ({ row }) => (
      <MoneyCell
        value={row.original.balance}
        aria-label={`Balance for ${row.original.accountName}`}
      />
    ),
  },
];

/** The discriminated view state; loaded data and an error are mutually exclusive. */
type ViewState =
  | { status: "loading" }
  | { status: "loaded"; accounts: AccountBalance[] }
  | { status: "error"; kind: ResultErrorKind };

/** Human-readable error copy per classified failure (Req 4.5, 1.4). */
function errorMessage(kind: ResultErrorKind): string {
  if (kind === "authorization") {
    return "You do not have access to the balances for this context.";
  }
  if (kind === "authentication") {
    return "Your session is no longer valid. Please sign in again.";
  }
  return "We couldn't load account balances.";
}

export default function AccountsPage(): React.JSX.Element {
  const client = useClient();
  const { activeTenantId, epoch } = useTenantContext();
  const [state, setState] = useState<ViewState>({ status: "loading" });

  // Guards against a superseded in-flight response (rapid context switches):
  // only the latest issued request may write state (Req 4.5, 5.3).
  const requestIdRef = useRef(0);

  const load = useCallback(() => {
    const requestId = requestIdRef.current + 1;
    requestIdRef.current = requestId;
    // Replace the view with a loading state so stale/partial rows are never
    // shown as current while a fresh request is in flight (Req 4.5).
    setState({ status: "loading" });

    void getAccountBalances(client).then((result) => {
      if (requestId !== requestIdRef.current) {
        return; // a newer request superseded this one
      }
      if (result.ok) {
        setState({
          status: "loaded",
          accounts: selectRenderableAccounts(result.data),
        });
      } else {
        setState({ status: "error", kind: result.kind });
      }
    });
  }, [client]);

  // First load and re-load on every context/epoch change (Req 4.1, 5.3).
  useEffect(() => {
    load();
  }, [load, activeTenantId, epoch]);

  return (
    <section className="space-y-4">
      <header>
        <h1 className="text-xl font-semibold text-ink">Account Balances</h1>
        <p className="text-sm text-muted">
          Chart-of-accounts balances for the active context.
        </p>
      </header>

      {state.status === "loading" && (
        <div
          role="status"
          aria-live="polite"
          className="rounded-md border border-border bg-surface p-6 text-sm text-muted"
        >
          Loading account balances…
        </div>
      )}

      {state.status === "error" && (
        <div
          role="alert"
          className="space-y-3 rounded-md border border-border bg-surface p-6"
        >
          <p className="text-sm text-ink">{errorMessage(state.kind)}</p>
          <button
            type="button"
            onClick={load}
            className="rounded-md bg-accent px-3 py-1.5 text-sm font-medium text-white"
          >
            Retry
          </button>
        </div>
      )}

      {state.status === "loaded" && state.accounts.length === 0 && (
        <div className="rounded-md border border-border bg-surface p-6 text-sm text-muted">
          No account balances to display for this context.
        </div>
      )}

      {state.status === "loaded" && state.accounts.length > 0 && (
        <DataTable columns={accountColumns} data={state.accounts} stickyHeader />
      )}
    </section>
  );
}
