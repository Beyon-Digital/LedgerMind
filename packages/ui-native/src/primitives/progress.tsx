import React, { useEffect, useState } from "react";
import { StyleSheet, View, type StyleProp, type ViewStyle } from "react-native";
import Animated, {
  useAnimatedStyle,
  useSharedValue,
} from "react-native-reanimated";
import { radius } from "@finops/design-tokens";

import { springTo, useReducedMotion } from "../motion";
import { useTheme } from "../theme";

export interface ProgressProps {
  /** How far along, from 0 to `max`. Values outside the range are held to it. */
  value: number;
  /** The value that means done. Default 100. */
  max?: number;
  /** What a screen reader says for the value, for example "3 of 12 filed".
   * Default: the whole percentage ("25%"). */
  valueText?: string;
  /** What is progressing. */
  accessibilityLabel: string;
  testID?: string;
  style?: StyleProp<ViewStyle>;
}

/** The web `Progress` on native: the fill's length is the share done. A figure
 * shown beside it is the caller's static text; only the bar moves. */
export function Progress({
  value,
  max = 100,
  valueText,
  accessibilityLabel,
  testID,
  style,
}: ProgressProps): React.JSX.Element {
  const { colors } = useTheme();
  const reduced = useReducedMotion();
  const top = Number.isFinite(max) && max > 0 ? max : 100;
  const held = Number.isFinite(value) ? Math.min(Math.max(value, 0), top) : 0;
  const share = held / top;
  const [width, setWidth] = useState(0);
  const shown = useSharedValue(share);
  useEffect(() => {
    shown.value = springTo(share, "smooth", reduced);
  }, [share, reduced, shown]);
  // Moved rather than resized, so the bar never causes layout.
  const fill = useAnimatedStyle(() => ({
    transform: [{ translateX: (shown.value - 1) * width }],
  }));
  return (
    <View
      testID={testID}
      accessible
      accessibilityRole="progressbar"
      accessibilityLabel={accessibilityLabel}
      accessibilityValue={{
        min: 0,
        max: 100,
        now: Math.round(share * 100),
        text: valueText ?? `${Math.round(share * 100)}%`,
      }}
      onLayout={(event) => setWidth(event.nativeEvent.layout.width)}
      style={[
        styles.track,
        { backgroundColor: colors.surfaceSecondary },
        style,
      ]}
    >
      {width > 0 ? (
        <Animated.View
          style={[styles.fill, { backgroundColor: colors.accentDefault }, fill]}
        />
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  track: { height: 8, borderRadius: radius.full, overflow: "hidden" },
  fill: { height: "100%", width: "100%", borderRadius: radius.full },
});
