//! The shape of a page before its data arrives. A screen that waits shows the
//! outline of what is coming, never a spinner: those stay inside the control
//! that was pressed (docs/design/motion-and-feedback.md).

import React from "react";
import { StyleSheet, View, type StyleProp, type ViewStyle } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { radius } from "@finops/design-tokens";
import {
  CardShell,
  NText,
  RowSkeleton,
  Skeleton,
  useTheme,
} from "@finops/ui-native";

function Waiting({
  label,
  style,
  children,
}: {
  /** What is being waited for: the shapes say nothing to a screen reader. */
  label: string;
  style?: StyleProp<ViewStyle>;
  children: React.ReactNode;
}): React.JSX.Element {
  return (
    <View
      accessible
      accessibilityRole="progressbar"
      accessibilityLabel={label}
      style={style}
    >
      {children}
    </View>
  );
}

/** A list, or the rows inside a card. */
export function RowsSkeleton({
  label,
  rows = 3,
}: {
  label: string;
  rows?: number;
}): React.JSX.Element {
  return (
    <Waiting label={label}>
      {Array.from({ length: rows }, (_, row) => (
        <RowSkeleton key={row} />
      ))}
    </Waiting>
  );
}

/** One record: its facts, then what belongs to it. */
export function RecordSkeleton({
  label,
}: {
  label: string;
}): React.JSX.Element {
  return (
    <Waiting label={label} style={styles.record}>
      <CardShell>
        <View style={styles.facts}>
          <Skeleton height={18} width="45%" />
          {(["60%", "48%", "66%", "40%"] as const).map((width) => (
            <View key={width} style={styles.fact}>
              <Skeleton height={12} width="26%" />
              <Skeleton height={12} width={width === "40%" ? "20%" : "34%"} />
            </View>
          ))}
        </View>
      </CardShell>
      <CardShell>
        <RowSkeleton />
        <RowSkeleton />
      </CardShell>
    </Waiting>
  );
}

/** A page that ends in one answer: a mark, a line and a button. */
export function ResultSkeleton({
  label,
}: {
  label: string;
}): React.JSX.Element {
  return (
    <Waiting label={label} style={styles.result}>
      <Skeleton width={72} height={72} radius={36} />
      <Skeleton height={20} width="60%" />
      <Skeleton height={44} radius="control" style={styles.button} />
    </Waiting>
  );
}

/** A conversation: what was asked on the right, the answer on the left. */
export function ChatSkeleton({ label }: { label: string }): React.JSX.Element {
  return (
    <Waiting label={label} style={styles.chat}>
      <Skeleton width="58%" height={42} radius="lg" style={styles.asked} />
      <View style={styles.answer}>
        <Skeleton height={13} width="92%" />
        <Skeleton height={13} width="84%" />
        <Skeleton height={13} width="52%" />
      </View>
      <Skeleton width="42%" height={42} radius="lg" style={styles.asked} />
      <View style={styles.answer}>
        <Skeleton height={13} width="88%" />
        <Skeleton height={13} width="64%" />
      </View>
    </Waiting>
  );
}

/** Home as it opens: title, the next step, four tiles, in Home's own places. */
export function HomeSkeleton({
  label,
  title,
}: {
  label: string;
  /** Said where Home's title goes, when the wait is worth a word. */
  title?: string;
}): React.JSX.Element {
  const { colors } = useTheme();
  const insets = useSafeAreaInsets();
  return (
    <Waiting
      label={label}
      style={[
        styles.home,
        { backgroundColor: colors.bgBase, paddingTop: insets.top + 56 },
      ]}
    >
      <View style={styles.title}>
        {title ? (
          <NText variant="title" color={colors.textPrimary}>
            {title}
          </NText>
        ) : (
          <Skeleton width={110} height={30} radius="sm" />
        )}
      </View>
      <Skeleton height={162} radius="card" />
      <View style={styles.grid}>
        {[0, 1, 2, 3].map((tile) => (
          <View key={tile} style={styles.cell}>
            <Skeleton height={186} radius="card" />
          </View>
        ))}
      </View>
      <Skeleton height={104} radius="card" />
      <RowSkeleton />
    </Waiting>
  );
}

const styles = StyleSheet.create({
  record: { gap: 14 },
  facts: { gap: 14, paddingVertical: 4 },
  fact: { flexDirection: "row", justifyContent: "space-between" },
  result: { alignItems: "center", gap: 18, paddingVertical: 32 },
  button: { marginTop: 6, borderRadius: radius.control },
  chat: { gap: 18 },
  asked: { alignSelf: "flex-end" },
  answer: { gap: 9 },
  home: { flex: 1, paddingHorizontal: 16, gap: 14, overflow: "hidden" },
  title: { minHeight: 52, justifyContent: "center" },
  grid: { flexDirection: "row", flexWrap: "wrap", margin: -6 },
  cell: { width: "50%", padding: 6 },
});
