import React, { useEffect } from "react";
import { StyleSheet, View, type StyleProp, type ViewStyle } from "react-native";
import Animated, { FadeIn } from "react-native-reanimated";
import { motion } from "@finops/design-tokens";

import { NText } from "./atoms";
import { haptic, useReducedMotion } from "./motion";
import { SuccessMark } from "./success-mark";
import { useTheme } from "./theme";

export interface CompletionHeroProps {
  /** What finished, in a few words: "Bill approved". */
  title: string;
  /** One line that says what happens next or what did not happen. */
  detail?: string;
  /** Beside the title: a `MoneyText` or a `Badge`. Money is shown, never tweened. */
  children?: React.ReactNode;
  /** The one next step. */
  primaryAction?: React.ReactNode;
  /** A quieter way out. */
  secondaryAction?: React.ReactNode;
  /** Fire the success haptic once when the hero first shows. On by default. */
  haptics?: boolean;
  style?: StyleProp<ViewStyle>;
}

/** The completion moment: an oversized drawn check, the title at the emphasized
 * size, one line of detail and one primary action. Shown when a flow has
 * actually finished, never while a step is still pending. */
export function CompletionHero({
  title,
  detail,
  children,
  primaryAction,
  secondaryAction,
  haptics = true,
  style,
}: CompletionHeroProps): React.JSX.Element {
  const { colors } = useTheme();
  const reduced = useReducedMotion();
  useEffect(() => {
    if (haptics) haptic.success();
  }, [haptics]);
  const arrive = (step: number) =>
    reduced
      ? FadeIn.duration(motion.duration.control)
      : FadeIn.duration(motion.duration.control).delay(
          motion.stagger * (step + 3),
        );
  return (
    <View
      accessibilityLiveRegion="polite"
      style={[styles.hero, style]}
      testID="completion-hero"
    >
      <SuccessMark size={72} variant="hero" />
      <Animated.View entering={arrive(0)} style={styles.text}>
        <NText
          variant="title"
          color={colors.textPrimary}
          accessibilityRole="header"
          style={styles.center}
        >
          {title}
        </NText>
        {detail ? (
          <NText
            variant="body"
            color={colors.textSecondary}
            style={styles.center}
          >
            {detail}
          </NText>
        ) : null}
      </Animated.View>
      {children ? (
        <Animated.View entering={arrive(1)} style={styles.slot}>
          {children}
        </Animated.View>
      ) : null}
      {primaryAction || secondaryAction ? (
        <Animated.View entering={arrive(2)} style={styles.actions}>
          {primaryAction}
          {secondaryAction}
        </Animated.View>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create({
  hero: { alignItems: "center", gap: 16, paddingVertical: 12 },
  text: { alignItems: "center", gap: 6, alignSelf: "stretch" },
  center: { textAlign: "center" },
  slot: { alignItems: "center", gap: 8 },
  actions: { alignSelf: "stretch", gap: 8 },
});
