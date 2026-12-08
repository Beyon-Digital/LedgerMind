//! Reads that both the Today ring and a card use. Sharing the query key means one
//! request, and the ring can never disagree with the card under it.

import { useQuery } from "@tanstack/react-query";

import { stale } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { accountSummaries, listKeys, statusTotals } from "../lists/api";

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
