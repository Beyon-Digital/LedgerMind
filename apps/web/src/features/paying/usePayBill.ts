//! Where a posted bill is paid, from the bill's own screens. Nothing is offered
//! once nothing is owed on it.

import { useQuery } from "@tanstack/react-query";

import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { moneyOutReads, type Bill } from "../money-out/api";

export interface PayBill {
  /** The page that pays it, or null while there is nothing to pay. */
  href: string | null;
  /** Everything owed on it has been paid. */
  paid: boolean;
}

export function usePayBill(bill: Pick<Bill, "party_id" | "open_item_id"> | null): PayBill {
  const tenant = useActiveTenant();
  const id = bill?.open_item_id ?? null;
  const item = useQuery({
    queryKey: [...workspaceKeys.books(tenant), "bill-owed", id],
    queryFn: ({ signal }) => moneyOutReads.getOpenItem(id!, { signal }),
    enabled: id !== null,
    staleTime: stale.feed,
    retry: false,
  });
  const paid = item.data?.lifecycle === "SETTLED";
  // An answer that can't be had hides nothing: the next page and the server decide.
  const owed = item.isError || item.data?.lifecycle === "OPEN";
  const params = new URLSearchParams({ party: bill?.party_id ?? "", open_item: id ?? "" });
  return { href: id && owed ? `/app/money/payments/prepare?${params}` : null, paid };
}
