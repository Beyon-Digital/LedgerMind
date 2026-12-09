import React, { useEffect } from "react";
import type { StyleProp, ViewStyle } from "react-native";
import Svg, { Circle, Path } from "react-native-svg";
import Animated, {
  cancelAnimation,
  useAnimatedProps,
  useAnimatedStyle,
  useSharedValue,
  withDelay,
  withSpring,
  withTiming,
} from "react-native-reanimated";

import { effectEasing, springs, useReducedMotion } from "./motion";
import { useTheme } from "./theme";

const AnimatedCircle = Animated.createAnimatedComponent(Circle);
const AnimatedPath = Animated.createAnimatedComponent(Path);

const RING_LENGTH = 158;
const CHECK_LENGTH = 36;

export interface SuccessMarkProps {
  size?: number;
  /** `hero` settles with the celebrate spring and belongs on a completion
   * screen only; `inline` uses the lighter spring. */
  variant?: "hero" | "inline";
  /** Draw the ring around the check. Off for a bare check inside a button. */
  ring?: boolean;
  color?: string;
  style?: StyleProp<ViewStyle>;
}

/** A circle and a check whose strokes draw in. With reduced motion it is the
 * finished mark at once. Decorative: the words beside it carry the meaning. */
export function SuccessMark({
  size = 56,
  variant = "inline",
  ring = true,
  color,
  style,
}: SuccessMarkProps): React.JSX.Element {
  const { colors } = useTheme();
  const reduced = useReducedMotion();
  const stroke = color ?? colors.positiveDefault;
  const ringDraw = useSharedValue(reduced || !ring ? 1 : 0);
  const checkDraw = useSharedValue(reduced ? 1 : 0);
  const scale = useSharedValue(reduced ? 1 : 0.72);

  useEffect(() => {
    if (reduced) {
      cancelAnimation(ringDraw);
      cancelAnimation(checkDraw);
      cancelAnimation(scale);
      ringDraw.value = 1;
      checkDraw.value = 1;
      scale.value = 1;
      return;
    }
    scale.value = withSpring(
      1,
      variant === "hero" ? springs.celebrate : springs.lively,
    );
    if (ring) {
      ringDraw.value = withTiming(1, { duration: 260, easing: effectEasing });
    }
    checkDraw.value = withDelay(
      ring ? 180 : 0,
      withTiming(1, { duration: 220, easing: effectEasing }),
    );
  }, [reduced, ring, variant, ringDraw, checkDraw, scale]);

  const ringProps = useAnimatedProps(() => ({
    strokeDashoffset: RING_LENGTH * (1 - ringDraw.value),
  }));
  const checkProps = useAnimatedProps(() => ({
    strokeDashoffset: CHECK_LENGTH * (1 - checkDraw.value),
  }));
  const popStyle = useAnimatedStyle(() => ({
    transform: [{ scale: scale.value }],
  }));

  return (
    <Animated.View
      testID="success-mark"
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
      style={[{ width: size, height: size }, popStyle, style]}
    >
      <Svg width={size} height={size} viewBox="0 0 56 56" fill="none">
        {ring ? (
          <AnimatedCircle
            cx={28}
            cy={28}
            r={25}
            stroke={stroke}
            strokeWidth={3}
            strokeLinecap="round"
            strokeDasharray={RING_LENGTH}
            rotation={-90}
            origin="28, 28"
            animatedProps={ringProps}
          />
        ) : null}
        <AnimatedPath
          d="M17 29.5 L25 37.5 L39.5 21"
          stroke={stroke}
          strokeWidth={ring ? 3.5 : 4}
          strokeLinecap="round"
          strokeLinejoin="round"
          strokeDasharray={CHECK_LENGTH}
          animatedProps={checkProps}
        />
      </Svg>
    </Animated.View>
  );
}
