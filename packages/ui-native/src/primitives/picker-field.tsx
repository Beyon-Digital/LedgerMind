import React from "react";
import {
  Pressable,
  StyleSheet,
  type StyleProp,
  type ViewStyle,
} from "react-native";
import { radius } from "@finops/design-tokens";
import type { IconName } from "@finops/icons";

import { NIcon, NText } from "../atoms";
import { useTheme } from "../theme";

/** The closed face of a `Combobox` or `DatePicker`: what is chosen, or the
 * placeholder, and the picture of what opens. */
export function PickerField({
  text,
  filled,
  icon,
  accessibilityLabel,
  disabled,
  invalid,
  onPress,
  style,
}: {
  text: string;
  filled: boolean;
  icon: IconName;
  accessibilityLabel: string;
  disabled?: boolean;
  invalid?: boolean;
  onPress: () => void;
  style?: StyleProp<ViewStyle>;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={accessibilityLabel}
      accessibilityState={{ disabled }}
      disabled={disabled}
      onPress={onPress}
      style={[
        styles.field,
        {
          backgroundColor: colors.surfaceSecondary,
          borderColor: invalid ? colors.dangerDefault : "transparent",
          opacity: disabled ? 0.5 : 1,
        },
        style,
      ]}
    >
      <NText
        variant="body"
        color={filled ? colors.textPrimary : colors.textTertiary}
        style={styles.text}
        numberOfLines={1}
      >
        {text}
      </NText>
      <NIcon name={icon} size={16} color={colors.textTertiary} />
    </Pressable>
  );
}

const styles = StyleSheet.create({
  field: {
    flexDirection: "row",
    alignItems: "center",
    gap: 8,
    borderRadius: radius.control,
    borderWidth: 1,
    paddingHorizontal: 16,
    height: 44,
  },
  text: { flex: 1 },
});
