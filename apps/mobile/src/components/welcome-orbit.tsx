//! The signed-out welcome: the app's mark with the things it keeps turning
//! around it. Each takes a turn in the spotlight while its name shows. For
//! anyone who asked for reduced motion it is a still picture with every name.

import React, { useEffect, useState } from "react";
import { StyleSheet, View, useWindowDimensions } from "react-native";
import Animated, {
  Easing,
  FadeInDown,
  cancelAnimation,
  useAnimatedStyle,
  useSharedValue,
  withDelay,
  withRepeat,
  withSequence,
  withSpring,
  withTiming,
} from "react-native-reanimated";
import { motion } from "@finops/design-tokens";
import type { IconName } from "@finops/icons";
import {
  NText,
  Symbol,
  springs,
  useReducedMotion,
  useTheme,
} from "@finops/ui-native";

import { LogoMark } from "./shell";

export const WELCOME_FEATURES: { icon: IconName; name: string }[] = [
  { icon: "money-in", name: "Invoices" },
  { icon: "money-out", name: "Bills" },
  { icon: "bank", name: "Banking" },
  { icon: "reports", name: "Reports" },
  { icon: "documents", name: "Documents" },
  { icon: "sparkles", name: "Copilot" },
];

const NAMES = WELCOME_FEATURES.map((feature) => feature.name);

type Turn = { value: number };

function Satellite({
  icon,
  index,
  turn,
  distance,
  size,
  lit,
  reduced,
}: {
  icon: IconName;
  index: number;
  turn: Turn;
  distance: number;
  size: number;
  lit: boolean;
  reduced: boolean;
}): React.JSX.Element {
  const { colors } = useTheme();
  const arrival = useSharedValue(0);
  const glow = useSharedValue(0);

  useEffect(() => {
    arrival.value = reduced
      ? 1
      : withDelay(
          motion.stagger * 4 * (index + 2),
          withSpring(1, springs.lively),
        );
  }, [arrival, index, reduced]);
  useEffect(() => {
    glow.value = reduced ? 0 : withSpring(lit ? 1 : 0, springs.lively);
  }, [glow, lit, reduced]);

  // Placed by its angle rather than by rotating a parent, so it stays upright.
  const place = useAnimatedStyle(() => {
    const angle =
      (index / WELCOME_FEATURES.length + turn.value) * 2 * Math.PI -
      Math.PI / 2;
    const out = arrival.value;
    return {
      opacity: Math.min(1, out),
      transform: [
        { translateX: Math.cos(angle) * distance * out },
        { translateY: Math.sin(angle) * distance * out },
        { scale: (0.4 + 0.6 * out) * (1 + 0.28 * glow.value) },
      ],
    };
  });
  const fill = useAnimatedStyle(() => ({ opacity: glow.value }));
  const chip = {
    width: size,
    height: size,
    borderRadius: size * 0.32,
  };

  return (
    <Animated.View style={[styles.floating, chip, place]}>
      <View
        style={[
          styles.chip,
          chip,
          {
            backgroundColor: colors.surfacePrimary,
            borderColor: colors.borderDefault,
          },
        ]}
      >
        <Symbol name={icon} size={size * 0.48} color={colors.accentStrong} />
      </View>
      <Animated.View
        style={[
          styles.floating,
          styles.chip,
          chip,
          {
            backgroundColor: colors.accentDefault,
            borderColor: colors.accentDefault,
          },
          fill,
        ]}
      >
        <Symbol name={icon} size={size * 0.48} color={colors.textInverse} />
      </Animated.View>
    </Animated.View>
  );
}

export function WelcomeOrbit(): React.JSX.Element {
  const { colors } = useTheme();
  const reduced = useReducedMotion();
  const { width, height } = useWindowDimensions();
  const [lit, setLit] = useState(0);
  // A short phone gets a smaller picture, so the button stays in view.
  const box = Math.min(width - 48, height * 0.42, 360);
  const satellite = Math.round(box * 0.19);
  const mark = Math.round(box * 0.3);
  const distance = (box - satellite * 1.3) / 2;

  const turn = useSharedValue(0);
  const beat = useSharedValue(0.4);
  const ripple = useSharedValue(1);

  useEffect(() => {
    if (reduced) {
      cancelAnimation(turn);
      turn.value = 0;
      beat.value = 1;
      return;
    }
    beat.value = withSpring(1, springs.lively);
    turn.value = withRepeat(
      withTiming(1, {
        duration: motion.ambient.orbit,
        easing: Easing.linear,
      }),
      -1,
      false,
    );
    const timer = setInterval(
      () => setLit((now) => (now + 1) % WELCOME_FEATURES.length),
      motion.ambient.step,
    );
    return () => {
      clearInterval(timer);
      cancelAnimation(turn);
    };
  }, [reduced, turn, beat]);

  // The mark answers each new spotlight: a heartbeat and a ring going out.
  useEffect(() => {
    if (reduced || lit === 0) return;
    beat.value = withSequence(
      withTiming(1.08, { duration: motion.duration.control }),
      withSpring(1, springs.lively),
    );
    ripple.value = 0;
    ripple.value = withTiming(1, {
      duration: motion.ambient.ripple,
      easing: Easing.out(Easing.cubic),
    });
  }, [lit, reduced, beat, ripple]);

  const markStyle = useAnimatedStyle(() => ({
    transform: [{ scale: beat.value }],
  }));
  const rippleStyle = useAnimatedStyle(() => ({
    opacity: (1 - ripple.value) * 0.5,
    transform: [{ scale: 1 + ripple.value * 1.5 }],
  }));

  return (
    <View
      accessible
      accessibilityRole="header"
      accessibilityLabel={`LedgerMind: ${NAMES.join(", ")}`}
      style={styles.welcome}
    >
      <View
        accessibilityElementsHidden
        importantForAccessibility="no-hide-descendants"
        style={[styles.orbit, { width: box, height: box }]}
      >
        <View
          style={[
            styles.floating,
            {
              width: distance * 2,
              height: distance * 2,
              borderRadius: distance,
              borderWidth: 1,
              borderColor: colors.borderDefault,
            },
          ]}
        />
        <Animated.View
          style={[
            styles.floating,
            {
              width: mark,
              height: mark,
              borderRadius: mark * 0.32,
              borderWidth: 2,
              borderColor: colors.accentDefault,
            },
            rippleStyle,
          ]}
        />
        <Animated.View style={markStyle}>
          <LogoMark size={mark} />
        </Animated.View>
        {WELCOME_FEATURES.map((feature, index) => (
          <Satellite
            key={feature.name}
            icon={feature.icon}
            index={index}
            turn={turn}
            distance={distance}
            size={satellite}
            lit={!reduced && index === lit}
            reduced={reduced}
          />
        ))}
      </View>
      <NText variant="display" color={colors.textPrimary} style={styles.name}>
        LedgerMind
      </NText>
      {reduced ? (
        <NText
          variant="body"
          color={colors.textSecondary}
          style={styles.centered}
        >
          {NAMES.join(" · ")}
        </NText>
      ) : (
        // Keyed by name, so each arrives as the last one leaves.
        <Animated.View
          key={NAMES[lit]}
          entering={FadeInDown.duration(motion.duration.slow)}
        >
          <NText
            variant="heading"
            color={colors.accentStrong}
            style={styles.centered}
          >
            {NAMES[lit]}
          </NText>
        </Animated.View>
      )}
    </View>
  );
}

const styles = StyleSheet.create({
  welcome: { alignItems: "center" },
  orbit: { alignItems: "center", justifyContent: "center" },
  floating: { position: "absolute" },
  chip: { alignItems: "center", justifyContent: "center", borderWidth: 1 },
  name: { marginTop: 20, textAlign: "center" },
  centered: { textAlign: "center" },
});
