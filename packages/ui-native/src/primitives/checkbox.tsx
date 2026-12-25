import React, { useEffect } from "react";
import { StyleSheet, View, type StyleProp, type ViewStyle } from "react-native";
import Animated, {
  useAnimatedStyle,
  useSharedValue,
} from "react-native-reanimated";
import { radius } from "@finops/design-tokens";

import { NIcon, NText } from "../atoms";
import { PressableScale, haptic, springTo, useReducedMotion } from "../motion";
import { useTheme } from "../theme";
import { useControllable } from "./use-controllable";

export type CheckedState = boolean | "indeterminate";

export interface CheckboxProps {
  /** `"indeterminate"`: some of a list is chosen. Held by the caller, or by the
   * box from `defaultChecked`. */
  checked?: CheckedState;
  defaultChecked?: CheckedState;
  /** Pressing an indeterminate box asks for `true`. */
  onCheckedChange?: (checked: boolean) => void;
  /** Words beside the box. The whole row is then the control and they name it. */
  label?: string;
  /** Names a box that has no `label`. */
  accessibilityLabel?: string;
  disabled?: boolean;
  testID?: string;
  style?: StyleProp<ViewStyle>;
}

/** The web `Checkbox` on native: a 20pt box in a 44pt target. A check or a dash
 * marks the state, so it never rests on colour alone. */
export function Checkbox({
  checked: checkedProp,
  defaultChecked = false,
  onCheckedChange,
  label,
  accessibilityLabel,
  disabled = false,
  testID,
  style,
}: CheckboxProps): React.JSX.Element {
  const { colors } = useTheme();
  const reduced = useReducedMotion();
  const [checked, setChecked] = useControllable<CheckedState>(
    checkedProp,
    defaultChecked,
    (next) => onCheckedChange?.(next === true),
  );
  const marked = checked !== false;
  const mark = useSharedValue(marked ? 1 : 0);
  useEffect(() => {
    mark.value = springTo(marked ? 1 : 0, "lively", reduced);
  }, [marked, reduced, mark]);
  const markMotion = useAnimatedStyle(() => ({
    transform: [{ scale: mark.value }],
  }));
  return (
    <PressableScale
      scale={label ? "row" : "control"}
      testID={testID}
      accessibilityRole="checkbox"
      accessibilityLabel={label ?? accessibilityLabel}
      accessibilityState={{
        checked: checked === "indeterminate" ? "mixed" : checked,
        disabled,
      }}
      disabled={disabled}
      onPress={() => {
        haptic.selection();
        setChecked(checked !== true);
      }}
      style={[styles.target, disabled && styles.disabled, style]}
    >
      <View
        style={[
          styles.box,
          {
            borderColor: marked ? colors.accentDefault : colors.textTertiary,
            backgroundColor: marked
              ? colors.accentDefault
              : colors.surfacePrimary,
          },
        ]}
      >
        {marked ? (
          <Animated.View style={markMotion}>
            {checked === "indeterminate" ? (
              <View
                style={[styles.dash, { backgroundColor: colors.textInverse }]}
              />
            ) : (
              <NIcon name="check" size={14} color={colors.textInverse} />
            )}
          </Animated.View>
        ) : null}
      </View>
      {label ? (
        <NText variant="body" color={colors.textPrimary} style={styles.label}>
          {label}
        </NText>
      ) : null}
    </PressableScale>
  );
}

const styles = StyleSheet.create({
  target: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "center",
    gap: 12,
    minWidth: 44,
    minHeight: 44,
  },
  disabled: { opacity: 0.5 },
  box: {
    width: 20,
    height: 20,
    borderWidth: 2,
    borderRadius: radius.xs,
    alignItems: "center",
    justifyContent: "center",
  },
  dash: { width: 10, height: 2, borderRadius: 1 },
  label: { flex: 1, minWidth: 0 },
});
