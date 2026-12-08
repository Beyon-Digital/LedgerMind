//! Payments received and made (`settlements/list_payments`). A row opens the
//! contact the money moved with.

import { useState } from "react";
import { useInfiniteQuery } from "@tanstack/react-query";
import { formatAmount } from "@finops/api-client";

import { stale } from "../../lib/query";
import { shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { initialsOf } from "../money-in/shared";
import { listKeys, listPayments, type PaymentListRow } from "./api";
import { ListRow, StandardList, useDebounced } from "./StandardList";

const words = (value: string) => {
  const lower = value.toLowerCase().replace(/_/g, " ");
  return lower.charAt(0).toUpperCase() + lower.slice(1);
};

function meta(row: PaymentListRow): string {
  return [shortDate(row.payment_date), row.method ? words(row.method) : null, row.reference]
    .filter(Boolean)
    .join(" · ");
}

export function PaymentsList({
  direction,
  title,
  actions,
  emptyMessage,
  emptyAction,
}: {
  direction: "RECEIVED" | "MADE";
  title: string;
  actions?: React.ReactNode;
  emptyMessage: string;
  emptyAction?: React.ReactNode;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const [search, setSearch] = useState("");
  const q = useDebounced(search.trim());
  const list = useInfiniteQuery({
    queryKey: [...listKeys.payments(tenant, direction), q],
    staleTime: stale.feed,
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam, signal }) =>
      listPayments({ direction, q: q || undefined, cursor: pageParam, limit: 50 }, { signal }),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const rows = list.data?.pages.flatMap((page) => page.items) ?? [];
  const side = direction === "RECEIVED" ? "customers" : "vendors";
  const icon = direction === "RECEIVED" ? ("money-in" as const) : ("money-out" as const);

  return (
    <StandardList
      title={title}
      noun="payments"
      actions={actions}
      search={search}
      onSearch={setSearch}
      list={list}
      count={rows.length}
      emptyIcon={icon}
      emptyMessage={emptyMessage}
      emptyAction={emptyAction}
    >
      {rows.map((row) => (
        <ListRow
          key={row.payment_id}
          icon={icon}
          initials={initialsOf(row.party_name)}
          href={row.party_id ? `/app/tools/${side}/${encodeURIComponent(row.party_id)}` : undefined}
          title={row.party_name ?? "No contact"}
          meta={meta(row)}
          amount={formatAmount(row.amount, row.currency)}
          badge={row.status === "REVERSED" ? { label: "Reversed", tone: "danger" } : undefined}
        />
      ))}
    </StandardList>
  );
}
