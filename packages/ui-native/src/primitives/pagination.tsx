import React from "react";
import { StyleSheet, View, type StyleProp, type ViewStyle } from "react-native";

import { Button, NText } from "../atoms";
import { useTheme } from "../theme";

export interface PaginationProps {
  /** There is a page before this one. */
  hasPrevious: boolean;
  /** There is a page after this one. */
  hasNext: boolean;
  onPrevious: () => void;
  onNext: () => void;
  /** A page is being fetched: neither button answers until it arrives. */
  pending?: boolean;
  previousLabel?: string;
  nextLabel?: string;
  /** Between the buttons, for example the range on screen. */
  children?: string;
  accessibilityLabel?: string;
  style?: StyleProp<ViewStyle>;
}

/** The web `Pagination` on native: Previous and Next for a list that pages by
 * cursor. A button with nowhere to go is disabled, not removed, so the pair
 * keeps its place. On a phone `PaginationLoadMore` is usually the better fit. */
export function Pagination({
  hasPrevious,
  hasNext,
  onPrevious,
  onNext,
  pending = false,
  previousLabel = "Previous",
  nextLabel = "Next",
  children,
  accessibilityLabel = "Pagination",
  style,
}: PaginationProps): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View
      accessibilityLabel={accessibilityLabel}
      accessibilityState={{ busy: pending }}
      style={[styles.pair, style]}
    >
      <Button
        variant="secondary"
        icon="back"
        disabled={!hasPrevious || pending}
        onPress={onPrevious}
      >
        {previousLabel}
      </Button>
      {children ? (
        <NText
          variant="small"
          color={colors.textSecondary}
          style={styles.middle}
          numberOfLines={1}
        >
          {children}
        </NText>
      ) : null}
      <Button
        variant="secondary"
        disabled={!hasNext || pending}
        onPress={onNext}
      >
        {nextLabel}
      </Button>
    </View>
  );
}

export interface PaginationLoadMoreProps {
  /** There are more rows to fetch. When false nothing is rendered. */
  hasMore: boolean;
  onLoadMore: () => void;
  /** The next rows are being fetched: the button waits and keeps its width. */
  pending?: boolean;
  label?: string;
  style?: StyleProp<ViewStyle>;
}

/** The other way to page by cursor: one button under the list that adds to it. */
export function PaginationLoadMore({
  hasMore,
  onLoadMore,
  pending = false,
  label = "Load more",
  style,
}: PaginationLoadMoreProps): React.JSX.Element | null {
  if (!hasMore) return null;
  return (
    <View style={[styles.more, style]}>
      <Button variant="secondary" loading={pending} onPress={onLoadMore}>
        {label}
      </Button>
    </View>
  );
}

const styles = StyleSheet.create({
  pair: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    gap: 12,
  },
  middle: { flexShrink: 1, fontVariant: ["tabular-nums"] },
  more: { alignItems: "center", paddingVertical: 8 },
});
