/**
 * Native motion vocabulary (ADR-0013). Spring presets come from
 * `@finops/design-tokens` so web and native settle the same way. Every
 * spatial spring has a reduced-motion fallback that fades or switches
 * instantly; haptics follow the device setting on their own.
 */
import React, { useCallback, useEffect, useState } from "react";
import {
  AccessibilityInfo,
  Platform,
  Pressable,
  type GestureResponderEvent,
  type PressableProps,
  type PressableStateCallbackType,
  type StyleProp,
  type ViewStyle,
} from "react-native";
import * as Haptics from "expo-haptics";
import Animated, {
  Easing,
  cancelAnimation,
  useAnimatedStyle,
  useSharedValue,
  withSpring,
  withTiming,
  type WithSpringConfig,
} from "react-native-reanimated";
import { motion } from "@finops/design-tokens";

export type SpringName = keyof typeof motion.spring;

function springConfig(name: SpringName): WithSpringConfig {
  const s = motion.spring[name];
  return {
    stiffness: s.stiffness,
    damping: s.damping,
    mass: s.mass,
    // A critically damped preset must never creep past its target.
    overshootClamping: s.overshoot === 0,
  };
}

/** `withSpring` configs mapped from the shared presets. */
export const springs: Record<SpringName, WithSpringConfig> = {
  snappy: springConfig("snappy"),
  smooth: springConfig("smooth"),
  lively: springConfig("lively"),
  celebrate: springConfig("celebrate"),
};

/** Effects (colour, opacity) stay quick and never overshoot. */
export const effectMs = motion.duration.control;

export const effectEasing = Easing.out(Easing.cubic);

/** Whether the person asked the system for reduced motion. Reactive: the hook
 * follows the accessibility setting while the app runs. */
export function useReducedMotion(): boolean {
  const [reduced, setReduced] = useState(false);
  useEffect(() => {
    let alive = true;
    void Promise.resolve(AccessibilityInfo.isReduceMotionEnabled?.())
      .then((value) => {
        // Reduced motion is off until the system says otherwise.
        if (alive && value) setReduced(true);
      })
      .catch(() => undefined);
    const subscription = AccessibilityInfo.addEventListener?.(
      "reduceMotionChanged",
      (value: boolean) => setReduced(Boolean(value)),
    );
    return () => {
      alive = false;
      subscription?.remove?.();
    };
  }, []);
  return reduced;
}

/** A spring toward `to`; instant when motion is reduced (a position or size
 * never travels for someone who asked the system not to). */
export function springTo(
  to: number,
  spring: SpringName,
  reduced: boolean,
): number {
  return reduced ? to : withSpring(to, springs[spring]);
}

function fire(run: () => Promise<void> | void): void {
  if (Platform.OS === "web") return;
  try {
    void Promise.resolve(run()).catch(() => undefined);
  } catch {
    /* A device without a haptic engine is not an error. */
  }
}

/** Haptic feedback. `success` is for a finished decision or completion,
 * `warning` for something that needs a second look, `selection` for a
 * control that changed, `light` for a quiet settle. Never on errors. */
export const haptic = {
  success: () =>
    fire(() =>
      Haptics.notificationAsync(Haptics.NotificationFeedbackType.Success),
    ),
  warning: () =>
    fire(() =>
      Haptics.notificationAsync(Haptics.NotificationFeedbackType.Warning),
    ),
  selection: () => fire(() => Haptics.selectionAsync()),
  light: () =>
    fire(() => Haptics.impactAsync(Haptics.ImpactFeedbackStyle.Light)),
};

const AnimatedPressable = Animated.createAnimatedComponent(Pressable);

export interface PressableScaleProps
  extends Omit<PressableProps, "style" | "children"> {
  /** `control` (0.96) for buttons, `row` (0.99) for wide rows. */
  scale?: keyof typeof motion.pressScale;
  /** The spring that releases the press. `lively` overshoots slightly, so a
   * destructive control asks for `snappy`. */
  release?: SpringName;
  style?:
    | StyleProp<ViewStyle>
    | ((state: PressableStateCallbackType) => StyleProp<ViewStyle>);
  children?:
    | React.ReactNode
    | ((state: PressableStateCallbackType) => React.ReactNode);
}

/** A pressable that dips on press and springs back with `lively`. With
 * reduced motion it changes opacity only and never scales. */
export function PressableScale({
  scale = "control",
  release = "lively",
  style,
  children,
  disabled,
  onPressIn,
  onPressOut,
  ...props
}: PressableScaleProps): React.JSX.Element {
  const reduced = useReducedMotion();
  const [pressed, setPressed] = useState(false);
  const progress = useSharedValue(1);
  const target = motion.pressScale[scale];

  const handleIn = useCallback(
    (event: GestureResponderEvent) => {
      setPressed(true);
      if (!reduced) {
        cancelAnimation(progress);
        progress.value = withTiming(target, {
          duration: motion.duration.fast,
          easing: effectEasing,
        });
      }
      onPressIn?.(event);
    },
    [onPressIn, progress, reduced, target],
  );
  const handleOut = useCallback(
    (event: GestureResponderEvent) => {
      setPressed(false);
      if (!reduced) progress.value = withSpring(1, springs[release]);
      onPressOut?.(event);
    },
    [onPressOut, progress, reduced, release],
  );

  const animated = useAnimatedStyle(() =>
    reduced
      ? pressed
        ? { opacity: 0.72 }
        : {}
      : { transform: [{ scale: progress.value }] },
  );

  // Cast: `@expo/ui` widens this type with a web-only `hovered`.
  const state = { pressed } as PressableStateCallbackType;
  const resolvedStyle = typeof style === "function" ? style(state) : style;
  return (
    <AnimatedPressable
      disabled={disabled}
      onPressIn={handleIn}
      onPressOut={handleOut}
      style={[resolvedStyle, animated]}
      {...props}
    >
      {typeof children === "function" ? children(state) : children}
    </AnimatedPressable>
  );
}
