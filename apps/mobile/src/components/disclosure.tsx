import React, { useState } from "react";
import { Pressable, View } from "react-native";
import { NIcon, NText, useTheme } from "@finops/ui-native";

/** A closed-by-default section: a labelled row that opens to show its children.
 * The state is spoken (`expanded`) and drawn as a chevron, so it never rests on
 * colour. */
export function Disclosure({
  label,
  defaultOpen = false,
  children,
}: {
  label: string;
  defaultOpen?: boolean;
  children: React.ReactNode;
}): React.JSX.Element {
  const { colors } = useTheme();
  const [open, setOpen] = useState(defaultOpen);
  return (
    <View style={{ gap: 8 }}>
      <Pressable
        accessibilityRole="button"
        accessibilityLabel={label}
        accessibilityState={{ expanded: open }}
        hitSlop={8}
        onPress={() => setOpen((v) => !v)}
        style={{
          flexDirection: "row",
          alignItems: "center",
          gap: 6,
          minHeight: 32,
        }}
      >
        <NIcon
          name={open ? "chevron-down" : "chevron"}
          size={14}
          color={colors.textSecondary}
        />
        <NText variant="label" color={colors.textSecondary}>
          {label}
        </NText>
      </Pressable>
      {open ? <View>{children}</View> : null}
    </View>
  );
}
