//! Reads that both Today and a tile use. Sharing the query key means one request,
//! and Today can never disagree with the tile under it.

import { useQuery } from "@tanstack/react-query";

import { stale } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { accountSummaries, listKeys, statusTotals, type AccountSummary } from "../lists/api";

export function useAccountSummaries() {
  const tenant = useActiveTenant();
  return useQuery({
    queryKey: listKeys.accountSummaries(tenant),
    staleTime: stale.overview,
    queryFn: ({ signal }) => accountSummaries({ signal }),
  });
}

/** Invoices or bills by status. The key is the list page's own, so the writes
 * that refresh that list refresh Home too. */
export function useStatusTotals(kind: "INVOICE" | "BILL") {
  const tenant = useActiveTenant();
  return useQuery({
    queryKey: [...listKeys.documents(tenant, kind), "totals"],
    staleTime: stale.feed,
    queryFn: ({ signal }) => statusTotals(kind, { signal }),
  });
}

/** The bank page to open: the lines to review when there are any, for the one
 * account that has them. */
export function bankHref(accounts: AccountSummary[]): string {
  const waiting = accounts.filter((account) => account.to_review_count > 0);
  if (waiting.length === 0) return "/app/money/bank";
  return waiting.length === 1
    ? `/app/money/bank/review?account=${encodeURIComponent(waiting[0]!.bank_account_id)}`
    : "/app/money/bank/review";
}
