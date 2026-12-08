//! The welcome's one action: a large pill with its arrow in a circle. The arrow
//! nudges now and then to say "this way", except with reduced motion.

import React, { useEffect } from "react";
import { ActivityIndicator, StyleSheet, View } from "react-native";
import Animated, {
  cancelAnimation,
  useAnimatedStyle,
  useSharedValue,
  withDelay,
  withRepeat,
  withSequence,
  withSpring,
  withTiming,
} from "react-native-reanimated";
import { SymbolView } from "expo-symbols";
import { motion } from "@finops/design-tokens";
import {
  NText,
  PressableScale,
  haptic,
  springs,
  useReducedMotion,
  useTheme,
} from "@finops/ui-native";

const HEIGHT = 72;
const CIRCLE = HEIGHT - 16;

export function SignInButton({
  label,
  onPress,
  disabled = false,
  loading = false,
}: {
  label: string;
  onPress: () => void;
  disabled?: boolean;
  loading?: boolean;
}): React.JSX.Element {
  const { colors } = useTheme();
  const reduced = useReducedMotion();
  const idle = !disabled && !loading;
  const nudge = useSharedValue(0);

  useEffect(() => {
    if (reduced || !idle) {
      cancelAnimation(nudge);
      nudge.value = 0;
      return;
    }
    nudge.value = withRepeat(
      withSequence(
        withDelay(
          motion.ambient.step,
          withTiming(6, { duration: motion.duration.slow }),
        ),
        withSpring(0, springs.lively),
      ),
      -1,
    );
    return () => cancelAnimation(nudge);
  }, [reduced, idle, nudge]);
  const arrow = useAnimatedStyle(() => ({
    transform: [{ translateX: nudge.value }],
  }));

  const ground = disabled ? colors.surfaceSecondary : colors.actionDefault;
  const ink = disabled ? colors.textTertiary : colors.textInverse;

  return (
    <PressableScale
      accessibilityRole="button"
      accessibilityLabel={label}
      accessibilityState={{ disabled: disabled || loading, busy: loading }}
      disabled={disabled || loading}
      onPress={() => {
        haptic.selection();
        onPress();
      }}
      style={[styles.pill, { backgroundColor: ground }]}
    >
      {/* Balances the circle, so the words sit in the middle of the pill. */}
      <View style={styles.spacer} />
      <NText
        variant="heading"
        color={ink}
        numberOfLines={1}
        adjustsFontSizeToFit
        style={styles.label}
      >
        {label}
      </NText>
      <View style={[styles.circle, { backgroundColor: ink }]}>
        {loading ? (
          <ActivityIndicator color={ground} />
        ) : (
          <Animated.View style={arrow}>
            <SymbolView
              name={{ ios: "arrow.right", android: "arrow_forward" }}
              size={26}
              weight="bold"
              tintColor={ground}
            />
          </Animated.View>
        )}
      </View>
    </PressableScale>
  );
}

const styles = StyleSheet.create({
  pill: {
    alignSelf: "stretch",
    flexDirection: "row",
    alignItems: "center",
    minHeight: HEIGHT,
    borderRadius: HEIGHT / 2,
    paddingHorizontal: 8,
  },
  spacer: { width: CIRCLE },
  label: { flex: 1, textAlign: "center" },
  circle: {
    width: CIRCLE,
    height: CIRCLE,
    borderRadius: CIRCLE / 2,
    alignItems: "center",
    justifyContent: "center",
  },
});
