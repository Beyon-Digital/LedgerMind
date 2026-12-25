//! Contacts → All: every party with what it owes you and what you owe it, per
//! currency, as the server totals it.

import React, { useState } from "react";
import { View } from "react-native";
import { useInfiniteQuery } from "@tanstack/react-query";
import { useRouter } from "expo-router";
import { SearchField } from "@finops/ui-native";

import { RecordRows } from "../../components/record-rows";
import { ScreenShell } from "../../components/shell";
import {
  balanceWords,
  balancesOwed,
  roleWords,
  searchParties,
  type PartyRow,
} from "../../lib/contacts";
import { useCan } from "../../lib/items";
import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { ListBody, styles } from "../items/parts";

/** One balance sits at the end of the row. More than one goes under the name,
 * where they can wrap and none is cut off. */
function contactRow(party: PartyRow) {
  const owed = balancesOwed(party.balances);
  const only = owed.length === 1 ? owed[0] : undefined;
  return {
    title: party.display_name,
    subtitle: [
      party.status === "ACTIVE" ? null : "Inactive",
      roleWords(party.roles),
      party.email,
      ...(only ? [] : balanceWords(party.balances)),
    ]
      .filter(Boolean)
      .join(" · "),
    amount: only?.amount,
    value: only?.side,
  };
}

export function AllContactsScreen(): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const can = useCan();
  const [search, setSearch] = useState("");
  const q = search.trim();
  const list = useInfiniteQuery({
    // Under the contacts root, which contact writes already invalidate.
    queryKey: [...workspaceKeys.contacts(tenant), "balances", q],
    staleTime: stale.accounts,
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam, signal }) =>
      searchParties({ q: q || undefined, cursor: pageParam }, { signal }),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const rows = list.data?.pages.flatMap((page) => page.items) ?? [];
  const create = (route: string) => () => router.push(route as never);

  return (
    <ScreenShell
      route="/contacts"
      title="Contacts"
      scroll={false}
      bleed
      headerActions={
        can("commercial.party.create")
          ? [
              {
                icon: "vendors",
                label: "New vendor",
                onPress: create("/purchases/vendors?new=1"),
              },
              {
                icon: "plus",
                label: "New customer",
                onPress: create("/sales/customers?new=1"),
              },
            ]
          : []
      }
    >
      <View style={styles.padded}>
        <SearchField
          accessibilityLabel="Search contacts"
          placeholder="Search contacts"
          value={search}
          onChangeText={setSearch}
        />
      </View>
      <ListBody
        bare
        loading={list.isPending}
        error={rows.length ? null : list.error}
        errorTitle="Contacts could not be loaded"
        onRefresh={() => list.refetch()}
        empty={
          rows.length
            ? null
            : {
                icon: q ? "search" : "customers",
                title: q ? "No contacts match." : "No contacts yet.",
              }
        }
      >
        <RecordRows
          label="Contacts"
          rows={rows}
          more={{ ...list, isError: list.isFetchNextPageError }}
          onRefresh={() => list.refetch()}
          rowId={(party) => party.party_id}
          onPressRow={(party) => () =>
            router.push(`/contacts/${party.party_id}` as never)
          }
          row={contactRow}
          columns={[
            {
              id: "name",
              label: "Name",
              flex: 2,
              cell: (party) => party.display_name,
            },
            {
              id: "roles",
              label: "Kind",
              cell: (party) =>
                [
                  party.status === "ACTIVE" ? null : "Inactive",
                  roleWords(party.roles),
                ]
                  .filter(Boolean)
                  .join(" · "),
            },
            {
              id: "email",
              label: "Email",
              flex: 2,
              cell: (party) => party.email,
            },
            {
              id: "balance",
              label: "Balance",
              flex: 2,
              numeric: true,
              cell: (party) => balanceWords(party.balances).join(" · "),
            },
          ]}
        />
      </ListBody>
    </ScreenShell>
  );
}
