//! Contacts → All: every party with what it owes you and what you owe it, per
//! currency, as the server totals it.

import { useState } from "react";
import { useInfiniteQuery } from "@tanstack/react-query";
import { Store, UserPlus } from "@finops/ui/icons";
import { formatAmount, isMoneyString, scaledMoney } from "@finops/api-client";
import { buttonVariants } from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { Link, navigate } from "../../lib/router";
import { stale } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { initialsOf } from "../money-in/shared";
import { listKeys, searchPartiesWithBalances, type PartyBalance } from "./api";
import { ListRow, StandardList, useDebounced } from "./StandardList";

const NEW_CUSTOMER = "/app/tools/customers?new=1";

const owed = (amount: string) => isMoneyString(amount) && scaledMoney(amount) !== 0n;

function balances(rows: readonly PartyBalance[] = []): { amount?: string; note?: string } {
  const lines = (pick: "receivable" | "payable", label: string) =>
    rows
      .filter((row) => owed(row[pick]))
      .map((row) => `${label} ${formatAmount(row[pick], row.currency)}`)
      .join(", ");
  const theirs = lines("receivable", "Owes you");
  const yours = lines("payable", "You owe");
  return theirs ? { amount: theirs, note: yours || undefined } : { amount: yours || undefined };
}

const roleWords = (roles: readonly string[]) =>
  roles.map((role) => role.charAt(0) + role.slice(1).toLowerCase()).join(", ");

export function AllContactsPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const [search, setSearch] = useState("");
  const q = useDebounced(search.trim());
  const list = useInfiniteQuery({
    queryKey: [...listKeys.parties(tenant), q],
    staleTime: stale.accounts,
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam, signal }) =>
      searchPartiesWithBalances({ q: q || undefined, cursor: pageParam, limit: 50 }, { signal }),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const rows = list.data?.pages.flatMap((page) => page.items) ?? [];
  return (
    <StandardList
      title="Contacts"
      noun="contacts"
      actions={
        <>
          <HeaderAction icon={Store} label="New vendor" href="/app/tools/vendors?new=1" />
          <HeaderAction
            icon={UserPlus}
            label="New customer"
            primary
            onClick={() => navigate(NEW_CUSTOMER)}
          />
        </>
      }
      search={search}
      onSearch={setSearch}
      list={list}
      count={rows.length}
      emptyIcon="customers"
      emptyMessage="No contacts yet."
      emptyAction={
        <Link
          href={NEW_CUSTOMER}
          data-slot="button"
          className={buttonVariants({ variant: "secondary" })}
        >
          New customer
        </Link>
      }
    >
      {rows.map((party) => {
        const side =
          party.roles.includes("VENDOR") && !party.roles.includes("CUSTOMER")
            ? "vendors"
            : "customers";
        return (
          <ListRow
            key={party.party_id}
            icon="customers"
            initials={initialsOf(party.display_name)}
            href={`/app/tools/${side}/${encodeURIComponent(party.party_id)}`}
            title={party.display_name}
            meta={[roleWords(party.roles), party.email].filter(Boolean).join(" · ")}
            badge={party.status === "ACTIVE" ? undefined : { label: "Inactive" }}
            {...balances(party.balances)}
          />
        );
      })}
    </StandardList>
  );
}
