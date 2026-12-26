import React, { useEffect } from "react";
import { StyleSheet, View, type StyleProp, type ViewStyle } from "react-native";
import Animated, {
  useAnimatedStyle,
  useSharedValue,
} from "react-native-reanimated";
import { radius } from "@finops/design-tokens";

import { NText } from "../atoms";
import { PressableScale, haptic, springTo, useReducedMotion } from "../motion";
import { useTheme } from "../theme";
import { useControllable } from "./use-controllable";

export interface SwitchProps {
  /** Held by the caller, or by the switch from `defaultChecked`. */
  checked?: boolean;
  defaultChecked?: boolean;
  onCheckedChange?: (checked: boolean) => void;
  /** Words before the track. The whole row is then the control and they name
   * it. */
  label?: string;
  /** Names a switch that has no `label`. */
  accessibilityLabel?: string;
  disabled?: boolean;
  testID?: string;
  style?: StyleProp<ViewStyle>;
}

/** Width the thumb travels: track 44, less the 2pt border and 1pt padding on
 * both sides and the 18pt thumb. */
const TRAVEL = 20;

/** The web `Switch` on native: a setting that takes effect at once. The thumb's
 * side marks the state, so it never rests on colour alone. Inside a
 * `NativeHost` use `NativeSwitch`, the platform's own. */
export function Switch({
  checked: checkedProp,
  defaultChecked = false,
  onCheckedChange,
  label,
  accessibilityLabel,
  disabled = false,
  testID,
  style,
}: SwitchProps): React.JSX.Element {
  const { colors } = useTheme();
  const reduced = useReducedMotion();
  const [checked, setChecked] = useControllable(
    checkedProp,
    defaultChecked,
    onCheckedChange,
  );
  const thumbX = useSharedValue(checked ? TRAVEL : 0);
  useEffect(() => {
    thumbX.value = springTo(checked ? TRAVEL : 0, "lively", reduced);
  }, [checked, reduced, thumbX]);
  const thumbMotion = useAnimatedStyle(() => ({
    transform: [{ translateX: thumbX.value }],
  }));
  return (
    <PressableScale
      scale={label ? "row" : "control"}
      testID={testID}
      accessibilityRole="switch"
      accessibilityLabel={label ?? accessibilityLabel}
      accessibilityState={{ checked, disabled }}
      disabled={disabled}
      onPress={() => {
        haptic.selection();
        setChecked(!checked);
      }}
      style={[styles.target, disabled && styles.disabled, style]}
    >
      {label ? (
        <NText variant="body" color={colors.textPrimary} style={styles.label}>
          {label}
        </NText>
      ) : null}
      {/* The off track and thumb take the tertiary text colour, so both clear
       * 3:1 against the page in either theme. */}
      <View
        testID="switch-track"
        style={[
          styles.track,
          {
            borderColor: checked ? colors.accentDefault : colors.textTertiary,
            backgroundColor: checked
              ? colors.accentDefault
              : colors.surfaceSecondary,
          },
        ]}
      >
        <Animated.View
          testID="switch-thumb"
          style={[
            styles.thumb,
            {
              backgroundColor: checked
                ? colors.textInverse
                : colors.textTertiary,
            },
            thumbMotion,
          ]}
        />
      </View>
    </PressableScale>
  );
}

const styles = StyleSheet.create({
  target: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    minWidth: 44,
    minHeight: 44,
    alignSelf: "stretch",
  },
  disabled: { opacity: 0.5 },
  label: { flex: 1, minWidth: 0 },
  track: {
    width: 44,
    height: 26,
    borderRadius: radius.full,
    borderWidth: 2,
    padding: 1,
    justifyContent: "center",
  },
  thumb: {
    width: 18,
    height: 18,
    borderRadius: radius.full,
    alignSelf: "flex-start",
  },
});
