/**
 * Toasts (ADR-0013): a short sentence that confirms a change which leaves the
 * person where they are. Success and information only; errors stay inline with
 * a recovery action. One toast shows at a time and a new one replaces it.
 */
import React, { useCallback, useEffect, useSyncExternalStore } from "react";
import { AccessibilityInfo, StyleSheet, View } from "react-native";
import { Gesture, GestureDetector } from "react-native-gesture-handler";
import Animated, {
  FadeIn,
  FadeInDown,
  FadeOut,
  useAnimatedStyle,
  useSharedValue,
  withSpring,
  withTiming,
} from "react-native-reanimated";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { motion, radius, sizing } from "@finops/design-tokens";

import { Button, NIcon, NText } from "./atoms";
import { effectEasing, springs, useReducedMotion } from "./motion";
import { useTheme } from "./theme";

export type ToastTone = "success" | "info";

export interface ToastAction {
  label: string;
  onPress: () => void;
}

export interface ToastOptions {
  /** One action beside the message, for example Undo. */
  action?: ToastAction;
  /** How long it stays. Longer when there is an action to reach. */
  durationMs?: number;
}

export interface ToastItem {
  id: number;
  tone: ToastTone;
  message: string;
  action?: ToastAction;
  durationMs: number;
}

const DEFAULT_MS = 3600;
const ACTION_MS = 6000;

let current: ToastItem | null = null;
let nextId = 1;
const listeners = new Set<() => void>();

function publish(next: ToastItem | null): void {
  current = next;
  for (const listener of [...listeners]) listener();
}

function show(
  tone: ToastTone,
  message: string,
  options: ToastOptions = {},
): number {
  const id = nextId++;
  publish({
    id,
    tone,
    message,
    action: options.action,
    durationMs: options.durationMs ?? (options.action ? ACTION_MS : DEFAULT_MS),
  });
  return id;
}

/** The imperative toast API. Safe to call from anywhere, including a query
 * client's mutation cache; nothing shows until a `ToastHost` is mounted. */
export const toast = {
  success: (message: string, options?: ToastOptions): number =>
    show("success", message, options),
  info: (message: string, options?: ToastOptions): number =>
    show("info", message, options),
  /** Remove one toast, or the current one when no id is given. */
  dismiss: (id?: number): void => {
    if (current && (id === undefined || id === current.id)) publish(null);
  },
  clear: (): void => {
    if (current) publish(null);
  },
};

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** The toast on screen now, or null. */
export function useToast(): ToastItem | null {
  return useSyncExternalStore(
    subscribe,
    () => current,
    () => null,
  );
}

const DISMISS_DISTANCE = 72;
const DISMISS_VELOCITY = 600;

function ToastCard({ item }: { item: ToastItem }): React.JSX.Element {
  const { colors } = useTheme();
  const reduced = useReducedMotion();
  const offset = useSharedValue(0);
  const dismiss = useCallback(() => toast.dismiss(item.id), [item.id]);

  useEffect(() => {
    void AccessibilityInfo.announceForAccessibility?.(item.message);
    const timer = setTimeout(dismiss, item.durationMs);
    return () => clearTimeout(timer);
  }, [item.id, item.message, item.durationMs, dismiss]);

  const pan = Gesture.Pan()
    .withTestId("toast-pan")
    .runOnJS(true)
    .activeOffsetX([-12, 12])
    .onUpdate((event) => {
      offset.value = event.translationX;
    })
    .onEnd((event) => {
      const far = Math.abs(event.translationX) > DISMISS_DISTANCE;
      const fast = Math.abs(event.velocityX) > DISMISS_VELOCITY;
      if (far || fast) {
        const direction = event.translationX < 0 ? -1 : 1;
        if (reduced) {
          dismiss();
        } else {
          offset.value = withTiming(direction * 420, {
            duration: motion.duration.navigation,
            easing: effectEasing,
          });
          setTimeout(dismiss, motion.duration.navigation);
        }
      } else {
        offset.value = reduced ? 0 : withSpring(0, springs.snappy);
      }
    });

  const slide = useAnimatedStyle(() => ({
    transform: [{ translateX: offset.value }],
    opacity: 1 - Math.min(Math.abs(offset.value) / 240, 0.6),
  }));

  const smooth = motion.spring.smooth;
  const entering = reduced
    ? FadeIn.duration(motion.duration.control)
    : FadeInDown.springify()
        .stiffness(smooth.stiffness)
        .damping(smooth.damping)
        .mass(smooth.mass);
  const exiting = FadeOut.duration(motion.duration.control);

  return (
    <GestureDetector gesture={pan}>
      <Animated.View
        entering={entering}
        exiting={exiting}
        accessibilityLiveRegion="polite"
        accessibilityActions={[{ name: "dismiss", label: "Dismiss" }]}
        onAccessibilityAction={(event) => {
          if (event.nativeEvent.actionName === "dismiss") dismiss();
        }}
        style={[
          styles.card,
          {
            backgroundColor: colors.surfaceElevated,
            borderColor: colors.borderDefault,
          },
          slide,
        ]}
      >
        <NIcon
          name={item.tone === "success" ? "check" : "info"}
          size={18}
          color={
            item.tone === "success"
              ? colors.positiveDefault
              : colors.textSecondary
          }
        />
        <NText
          variant="label"
          color={colors.textPrimary}
          style={styles.message}
          numberOfLines={3}
        >
          {item.message}
        </NText>
        {item.action ? (
          <Button
            variant="ghost"
            size="sm"
            hitSlop={8}
            onPress={() => {
              item.action?.onPress();
              dismiss();
            }}
          >
            {item.action.label}
          </Button>
        ) : null}
      </Animated.View>
    </GestureDetector>
  );
}

/** Mount once near the root, inside the theme and safe-area providers. It sits
 * above the tab bar and passes touches through everywhere except the toast. */
export function ToastHost({
  bottomOffset = sizing.bottomNav + 8,
}: {
  bottomOffset?: number;
}): React.JSX.Element {
  const insets = useSafeAreaInsets();
  const item = useToast();
  return (
    <View
      pointerEvents="box-none"
      style={[styles.host, { bottom: insets.bottom + bottomOffset }]}
    >
      {item ? <ToastCard key={item.id} item={item} /> : null}
    </View>
  );
}

const styles = StyleSheet.create({
  host: {
    position: "absolute",
    left: 16,
    right: 16,
    alignItems: "center",
    zIndex: 1000,
    elevation: 8,
  },
  card: {
    flexDirection: "row",
    alignItems: "center",
    gap: 10,
    maxWidth: 480,
    width: "100%",
    minHeight: 48,
    paddingLeft: 14,
    paddingRight: 8,
    paddingVertical: 8,
    borderRadius: radius.md,
    borderWidth: 1,
  },
  message: { flex: 1, minWidth: 0 },
});
