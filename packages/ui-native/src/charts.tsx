//! The pictures money screens lead with (ADR-0017): the Today ring, a split bar
//! and monthly bars. Marks grow into place; figures never move. Each says its
//! numbers in words too, and with reduced motion appears finished.

import React, { useEffect } from "react";
import { StyleSheet, View } from "react-native";
import Animated, {
  useAnimatedProps,
  useAnimatedStyle,
  useSharedValue,
  withDelay,
  withSpring,
} from "react-native-reanimated";
import Svg, { Circle } from "react-native-svg";
import { motion } from "@finops/design-tokens";

import { NText } from "./atoms";
import { springs, useReducedMotion } from "./motion";
import { useTheme } from "./theme";

const AnimatedCircle = Animated.createAnimatedComponent(Circle);

/** Starts at 0 and springs to 1, after `order` steps. */
function useArrival(order: number) {
  const reduced = useReducedMotion();
  const arrived = useSharedValue(0);
  useEffect(() => {
    arrived.value = reduced
      ? 1
      : withDelay(motion.stagger * 3 * order, withSpring(1, springs.smooth));
  }, [arrived, order, reduced]);
  return arrived;
}

function Segment({
  index,
  total,
  size,
  stroke,
  filled,
  color,
  track,
}: {
  index: number;
  total: number;
  size: number;
  stroke: number;
  filled: boolean;
  color: string;
  track: string;
}): React.JSX.Element {
  const radius = (size - stroke) / 2;
  const around = 2 * Math.PI * radius;
  // Round ends reach half a stroke past each side, so the gap allows for them.
  const gap = total > 1 ? stroke + 6 : 0;
  const length = around / total - gap;
  const turn = -90 + (360 / total) * index + (gap / 2 / around) * 360;
  const arrived = useArrival(index);
  // Faded in rather than drawn: a part is then always in its place, even if the
  // animation is interrupted.
  const drawn = useAnimatedProps(() => ({ strokeOpacity: arrived.value }));
  const circle = {
    cx: size / 2,
    cy: size / 2,
    r: radius,
    fill: "none",
    strokeWidth: stroke,
    strokeLinecap: "round" as const,
    transform: `rotate(${turn} ${size / 2} ${size / 2})`,
  };
  return (
    <>
      <Circle
        {...circle}
        stroke={track}
        strokeDasharray={[length, around - length]}
      />
      {filled ? (
        <AnimatedCircle
          {...circle}
          stroke={color}
          strokeDasharray={[length, around - length]}
          animatedProps={drawn}
        />
      ) : null}
    </>
  );
}

/** A ring of `total` parts with the first `done` filled. */
export function ProgressRing({
  done,
  total,
  size = 168,
  stroke = 18,
  label,
  color,
  track,
  children,
}: {
  /** Override the part colours, for a ring on a coloured ground. */
  color?: string;
  track?: string;
  done: number;
  total: number;
  size?: number;
  stroke?: number;
  /** What the ring says to a screen reader. */
  label: string;
  children?: React.ReactNode;
}): React.JSX.Element {
  const { colors } = useTheme();
  const closed = total > 0 && done === total;
  return (
    <View
      accessible
      accessibilityRole="progressbar"
      accessibilityLabel={label}
      accessibilityValue={{ min: 0, max: total, now: done }}
      style={[styles.ring, { width: size, height: size }]}
    >
      <Svg width={size} height={size} style={StyleSheet.absoluteFill}>
        {Array.from({ length: total }, (_, index) => (
          <Segment
            key={index}
            index={index}
            total={total}
            size={size}
            stroke={stroke}
            filled={index < done}
            color={
              color ?? (closed ? colors.positiveDefault : colors.accentDefault)
            }
            track={track ?? colors.borderDefault}
          />
        ))}
      </Svg>
      {children}
    </View>
  );
}

/** Overdue, the main part, and the rest. Told apart by lightness as well as hue
 * (checked for colour-blind readers); every part is also named with its figure. */
export type SplitTone = "danger" | "strong" | "muted";

export interface SplitSegment {
  key: string;
  name: string;
  /** Its share of the whole, 0 to 1: sizes the bar only. */
  share: number;
  /** The exact figure, as written. */
  text: string;
  tone: SplitTone;
}

/** One whole shown as parts, each named with its figure below. */
export function SplitBar({
  segments,
}: {
  segments: SplitSegment[];
}): React.JSX.Element {
  const { colors } = useTheme();
  const arrived = useArrival(1);
  const grow = useAnimatedStyle(() => ({
    transform: [{ scaleX: arrived.value }],
  }));
  const ink: Record<SplitTone, string> = {
    danger: colors.dangerDefault,
    strong: colors.textPrimary,
    muted: colors.borderStrong,
  };
  return (
    <View style={{ gap: 12 }}>
      <Animated.View
        accessibilityElementsHidden
        importantForAccessibility="no-hide-descendants"
        style={[styles.split, grow]}
      >
        {segments.map((segment) => (
          <View
            key={segment.key}
            style={{
              flex: Math.max(segment.share, 0.04),
              backgroundColor: ink[segment.tone],
            }}
          />
        ))}
      </Animated.View>
      {segments.map((segment) => (
        <View
          key={segment.key}
          accessible
          accessibilityLabel={`${segment.name} ${segment.text}`}
          style={styles.legend}
        >
          <View style={[styles.key, { backgroundColor: ink[segment.tone] }]} />
          <NText
            variant="body"
            color={colors.textSecondary}
            style={styles.name}
          >
            {segment.name}
          </NText>
          <NText variant="strong" color={colors.textPrimary}>
            {segment.text}
          </NText>
        </View>
      ))}
    </View>
  );
}

export interface MonthBar {
  key: string;
  /** Short month name under the bar. */
  month: string;
  /** Height against the largest bar, 0 to 1. */
  share: number;
  negative: boolean;
  /** The month and its figure in words, for a screen reader. */
  words: string;
}

const PLOT = 132;

function Column({
  bar,
  order,
  above,
  below,
  current,
}: {
  bar: MonthBar;
  order: number;
  above: number;
  below: number;
  current: boolean;
}): React.JSX.Element {
  const { colors } = useTheme();
  const arrived = useArrival(order);
  const grow = useAnimatedStyle(() => ({
    transform: [{ scaleY: arrived.value }],
  }));
  const room = bar.negative ? below : above;
  const height = bar.share > 0 ? Math.max(6, bar.share * room) : 3;
  // One series, one colour; the latest month is picked out by its label.
  const color = bar.negative ? colors.dangerDefault : colors.accentDefault;
  return (
    <View accessible accessibilityLabel={bar.words} style={styles.column}>
      <View style={{ height: above, justifyContent: "flex-end" }}>
        {bar.negative ? null : (
          <Animated.View
            style={[
              styles.upBar,
              { height, backgroundColor: color, transformOrigin: "bottom" },
              grow,
            ]}
          />
        )}
      </View>
      <View style={[styles.zero, { backgroundColor: colors.borderDefault }]} />
      {below > 0 ? (
        <View style={{ height: below }}>
          {bar.negative ? (
            <Animated.View
              style={[
                styles.downBar,
                { height, backgroundColor: color, transformOrigin: "top" },
                grow,
              ]}
            />
          ) : null}
        </View>
      ) : null}
      <NText
        variant="caption"
        color={current ? colors.textPrimary : colors.textTertiary}
        style={styles.month}
      >
        {bar.month}
      </NText>
    </View>
  );
}

/** Months on a zero line, the latest one picked out. */
export function MonthBars({ bars }: { bars: MonthBar[] }): React.JSX.Element {
  const anyLoss = bars.some((bar) => bar.negative);
  const anyGain = bars.some((bar) => !bar.negative && bar.share > 0);
  const above = anyLoss && anyGain ? PLOT * 0.65 : anyLoss ? 3 : PLOT;
  const below = anyLoss ? PLOT - above : 0;
  return (
    <View style={styles.bars}>
      {bars.map((bar, index) => (
        <Column
          key={bar.key}
          bar={bar}
          order={index}
          above={above}
          below={below}
          current={index === bars.length - 1}
        />
      ))}
    </View>
  );
}

const styles = StyleSheet.create({
  ring: { alignItems: "center", justifyContent: "center" },
  split: {
    flexDirection: "row",
    height: 26,
    gap: 2,
    borderRadius: 13,
    overflow: "hidden",
    transformOrigin: "left",
  },
  legend: { flexDirection: "row", alignItems: "center", gap: 10 },
  key: { width: 14, height: 14, borderRadius: 5 },
  name: { flex: 1 },
  bars: { flexDirection: "row", gap: 8 },
  column: { flex: 1, alignItems: "stretch" },
  upBar: { borderTopLeftRadius: 8, borderTopRightRadius: 8 },
  downBar: { borderBottomLeftRadius: 8, borderBottomRightRadius: 8 },
  zero: { height: 1 },
  month: { textAlign: "center", marginTop: 6 },
});
