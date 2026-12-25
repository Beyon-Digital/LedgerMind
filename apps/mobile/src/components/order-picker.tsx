//! The order a list is in, in words. Pressing it offers the others.

import React, { useState } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import { Choice, NIcon, NText, haptic, useTheme } from "@finops/ui-native";

import type { ListOrdering } from "../lib/list-order";
import { Sheet } from "./sheet";

export function OrderPicker<Column extends string>({
  ordering,
}: {
  ordering: ListOrdering<Column>;
}): React.JSX.Element {
  const { colors } = useTheme();
  const [open, setOpen] = useState(false);
  const { order, choices, choose } = ordering;
  const same = (other: typeof order) =>
    other?.column === order?.column && other?.direction === order?.direction;
  const current = choices.find((choice) => same(choice.order))?.label;
  return (
    <>
      <Pressable
        accessibilityRole="button"
        accessibilityLabel={`Order: ${current ?? "Chosen column"}`}
        onPress={() => setOpen(true)}
        style={styles.button}
      >
        <NText variant="label" color={colors.textSecondary}>
          {current ?? "Chosen column"}
        </NText>
        <NIcon name="chevron-down" size={14} color={colors.textTertiary} />
      </Pressable>
      <Sheet open={open} title="Order" onClose={() => setOpen(false)}>
        <View style={{ gap: 6, paddingBottom: 4 }}>
          {choices.map((choice) => (
            <Choice
              key={choice.label}
              title={choice.label}
              selected={same(choice.order)}
              onPress={() => {
                haptic.selection();
                choose(choice.order);
                setOpen(false);
              }}
            />
          ))}
        </View>
      </Sheet>
    </>
  );
}

const styles = StyleSheet.create({
  button: {
    minHeight: 44,
    alignSelf: "flex-end",
    flexDirection: "row",
    alignItems: "center",
    gap: 4,
    paddingHorizontal: 8,
  },
});
