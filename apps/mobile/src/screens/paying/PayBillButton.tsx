//! From a posted bill to paying it: its vendor and amount are filled in. Offered
//! while something is owed on it and nobody has put it on hold.

import React from "react";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import { Button } from "@finops/ui-native";

import type { Bill } from "../../lib/money-out";
import { getOpenItem } from "../../lib/payments";
import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";

export function PayBillButton({
  bill,
  otherwise = null,
}: {
  bill: Pick<Bill, "party_id" | "book_id" | "open_item_id">;
  /** Shown when there is nothing to pay on this bill. */
  otherwise?: React.ReactElement | null;
}): React.JSX.Element | null {
  const router = useRouter();
  const tenant = useActiveTenant();
  const id = bill.open_item_id;
  const owed = useQuery({
    queryKey: [...workspaceKeys.payments(tenant), "open-item", id ?? "none"],
    enabled: !!id,
    staleTime: stale.feed,
    retry: false,
    queryFn: ({ signal }) => getOpenItem(id!, bill.book_id, { signal }),
  });
  const item = owed.data;
  if (
    item?.lifecycle !== "OPEN" ||
    (item.hold_state ?? "NONE").toUpperCase() !== "NONE"
  )
    return owed.isLoading ? null : otherwise;
  return (
    <Button
      block
      icon="payments"
      onPress={() =>
        router.push(
          `/payments/prepare?party=${bill.party_id}&open_item=${item.open_item_id}` as never,
        )
      }
    >
      Pay this bill
    </Button>
  );
}
