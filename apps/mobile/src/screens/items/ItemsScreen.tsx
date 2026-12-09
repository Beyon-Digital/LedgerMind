//! Items → Items: what you sell and buy. A row opens the item.

import React, { useState } from "react";
import { View } from "react-native";
import { useInfiniteQuery } from "@tanstack/react-query";
import { useRouter } from "expo-router";
import { NativeButton, NativeRow, SearchField } from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import {
  itemDetail,
  listCatalogItems,
  suiteKeys,
  useCan,
} from "../../lib/items";
import { stale } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { ListBody, styles } from "./parts";

export function ItemsScreen(): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const can = useCan();
  const [search, setSearch] = useState("");
  const q = search.trim();
  const list = useInfiniteQuery({
    queryKey: suiteKeys(tenant).catalog(q),
    staleTime: stale.accounts,
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam, signal }) =>
      listCatalogItems(
        { q: q || undefined, limit: 100, cursor: pageParam },
        { signal },
      ),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const rows = list.data?.pages.flatMap((page) => page.items) ?? [];
  const open = (id: string) => router.push(`/items/${id}` as never);

  return (
    <ScreenShell
      route="/items"
      title="Items"
      scroll={false}
      bleed
      headerActions={
        can("commercial.catalog.upsert")
          ? [{ icon: "plus", label: "New item", onPress: () => open("new") }]
          : []
      }
    >
      <View style={styles.padded}>
        <SearchField
          accessibilityLabel="Search items"
          placeholder="Search by name or code"
          value={search}
          onChangeText={setSearch}
        />
      </View>
      <ListBody
        loading={list.isPending}
        error={rows.length ? null : list.error}
        errorTitle="Items could not be loaded"
        onRefresh={() => list.refetch()}
        empty={
          rows.length
            ? null
            : {
                icon: q ? "search" : "package",
                title: q ? "No items match that search." : "No items yet.",
              }
        }
      >
        {rows.map((item) => (
          <NativeRow
            key={item.catalog_item_id}
            title={item.label}
            subtitle={itemDetail(item)}
            value={item.status === "ACTIVE" ? undefined : "Inactive"}
            onPress={() => open(item.catalog_item_id)}
          />
        ))}
        {list.hasNextPage ? (
          <NativeButton
            variant="plain"
            label={list.isFetchNextPageError ? "Try again" : "Show more"}
            disabled={list.isFetchingNextPage}
            onPress={() => void list.fetchNextPage()}
          />
        ) : null}
      </ListBody>
    </ScreenShell>
  );
}
