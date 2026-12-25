//! One list of records at two sizes. On a phone it is the platform's own list;
//! where there is room it is a table, so a tablet shows a record's parts in
//! columns that line up instead of one long row.

import React, { useState } from "react";
import { RefreshControl, ScrollView } from "react-native";
import {
  NativeButton,
  NativeHost,
  NativeList,
  NativeRow,
  PaginationLoadMore,
  RecordTable,
  useTheme,
  useWideLayout,
  type NativeRowProps,
  type RecordColumn,
} from "@finops/ui-native";

export interface MoreRows {
  hasNextPage: boolean;
  isFetchingNextPage: boolean;
  isError: boolean;
  fetchNextPage: () => unknown;
}

/** The widest a page of records gets, so a row's ends stay in one glance. */
export const LIST_MEASURE = 1100;

export function RecordRows<Row>({
  label,
  rows,
  rowId,
  columns,
  row: phoneRow,
  onPressRow,
  more,
  onRefresh,
}: {
  /** What the rows are, for assistive technology. */
  label: string;
  rows: readonly Row[];
  rowId: (row: Row) => string;
  /** The table's columns; the first names the record. */
  columns: readonly RecordColumn<Row>[];
  /** The same record as one row of the platform's list. */
  row: (row: Row) => Omit<NativeRowProps, "onPress">;
  /** Null for a record that opens nothing. */
  onPressRow?: (row: Row) => (() => void) | undefined;
  more: MoreRows;
  onRefresh: () => Promise<unknown>;
}): React.JSX.Element {
  const { colors } = useTheme();
  const wide = useWideLayout();
  const [refreshing, setRefreshing] = useState(false);
  const refresh = async () => {
    await onRefresh();
  };
  const next = more.isError ? "Couldn’t load more. Try again" : "Show more";
  if (!wide)
    return (
      <NativeHost>
        <NativeList onRefresh={refresh}>
          {rows.map((item) => (
            <NativeRow
              key={rowId(item)}
              {...phoneRow(item)}
              onPress={onPressRow?.(item)}
            />
          ))}
          {more.hasNextPage ? (
            <NativeButton
              variant="plain"
              label={next}
              disabled={more.isFetchingNextPage}
              onPress={() => void more.fetchNextPage()}
            />
          ) : null}
        </NativeList>
      </NativeHost>
    );
  return (
    <ScrollView
      contentContainerStyle={{
        width: "100%",
        maxWidth: LIST_MEASURE,
        alignSelf: "center",
        paddingHorizontal: 16,
        paddingBottom: 28,
      }}
      refreshControl={
        <RefreshControl
          refreshing={refreshing}
          tintColor={colors.accentDefault}
          onRefresh={() => {
            setRefreshing(true);
            void refresh().finally(() => setRefreshing(false));
          }}
        />
      }
    >
      <RecordTable
        accessibilityLabel={label}
        columns={columns}
        rows={rows}
        rowId={rowId}
        onPressRow={onPressRow ? (item) => onPressRow(item)?.() : undefined}
      />
      <PaginationLoadMore
        hasMore={more.hasNextPage}
        pending={more.isFetchingNextPage}
        label={next}
        onLoadMore={() => void more.fetchNextPage()}
      />
    </ScrollView>
  );
}
