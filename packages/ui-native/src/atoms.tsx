import React, { useCallback, useEffect, useState } from "react";
import {
  ActivityIndicator,
  Pressable,
  StyleSheet,
  Text as RNText,
  TextInput as RNTextInput,
  View,
  type LayoutChangeEvent,
  type PressableProps,
  type StyleProp,
  type TextInputProps,
  type TextStyle,
  type ViewProps,
  type ViewStyle,
} from "react-native";
import Svg, { Path } from "react-native-svg";
import { glyphFor, type IconName } from "@finops/icons";
import { ledgerGlyphs, type LedgerGlyph } from "@finops/icons";
import {
  radius as radiusTokens,
  sizing,
  type RadiusToken,
} from "@finops/design-tokens";
import Animated, {
  cancelAnimation,
  useAnimatedStyle,
  useSharedValue,
  withRepeat,
  withSequence,
  withTiming,
} from "react-native-reanimated";

import { formatMoney } from "@finops/api-client";
import {
  PressableScale,
  effectEasing,
  haptic,
  springTo,
  useReducedMotion,
  type SpringName,
} from "./motion";
import { SuccessMark } from "./success-mark";
import { useTheme } from "./theme";

/** A slightly darker shade of a hex colour; anything else is returned as is. */
function darken(color: string, amount: number): string {
  const match = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(color);
  if (!match) return color;
  const hex =
    match[1]!.length === 3
      ? match[1]!
          .split("")
          .map((c) => c + c)
          .join("")
      : match[1]!;
  const channel = (i: number) =>
    Math.round(parseInt(hex.slice(i * 2, i * 2 + 2), 16) * (1 - amount));
  const toHex = (n: number) => n.toString(16).padStart(2, "0");
  return `#${toHex(channel(0))}${toHex(channel(1))}${toHex(channel(2))}`;
}

type Variant = keyof ReturnType<typeof useTheme>["typography"];

export function NIcon({
  name,
  size = 18,
  color,
  filled = false,
  style,
}: {
  name: IconName;
  size?: number;
  color?: string;
  /** Draw the closed shapes solid: the pressed form of a toggle. */
  filled?: boolean;
  style?: StyleProp<ViewStyle>;
}): React.JSX.Element {
  const { colors } = useTheme();
  const resolved = color ?? colors.textSecondary;
  // Our own two-tone drawing wins; a name not drawn keeps the shared glyph.
  const own = (ledgerGlyphs as Partial<Record<string, LedgerGlyph>>)[name];
  if (own)
    return (
      <Svg
        width={size}
        height={size}
        viewBox="0 0 32 32"
        style={style}
        fill="none"
      >
        {own.soft ? (
          <Path d={own.soft} fill={resolved} fillOpacity={filled ? 1 : 0.28} />
        ) : null}
        {own.line ? (
          <Path
            d={own.line}
            stroke={resolved}
            // Small icons need a heavier line to hold their shape.
            strokeWidth={size < 20 ? 2.8 : 2.4}
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        ) : null}
        {own.solid ? <Path d={own.solid} fill={resolved} /> : null}
      </Svg>
    );
  const glyph = glyphFor(name);
  return (
    <Svg
      width={size}
      height={size}
      viewBox={glyph.viewBox}
      style={style}
      fill="none"
    >
      {glyph.stroke?.map((v, i) => (
        <Path
          key={`s${i}`}
          d={v.d}
          fill={filled ? resolved : undefined}
          stroke={resolved}
          strokeWidth={v.strokeWidth ?? 1.7}
          strokeLinecap="round"
          strokeLinejoin="round"
        />
      ))}
      {glyph.fill?.map((v, i) => (
        <Path key={`f${i}`} d={v.d} fill={resolved} />
      ))}
    </Svg>
  );
}

export interface NTextProps extends React.ComponentProps<typeof RNText> {
  variant?: Variant;
  color?: string;
}

export function NText({
  variant = "body",
  color,
  style,
  ...props
}: NTextProps): React.JSX.Element {
  const { colors, typography } = useTheme();
  const token = typography[variant];
  const themed: TextStyle = {
    fontSize: token.fontSize,
    lineHeight: token.lineHeight,
    fontWeight: token.fontWeight as TextStyle["fontWeight"],
    letterSpacing: token.letterSpacing ?? 0,
    color: color ?? colors.textPrimary,
    fontVariant: ["tabular-nums"],
  };
  // Text follows the system size up to double; headlines, already large, stop
  // sooner so they cannot push the screen's actions out of sight.
  return (
    <RNText
      maxFontSizeMultiplier={token.fontSize >= 20 ? 1.4 : 2}
      style={[themed, style]}
      {...props}
    />
  );
}

export function MoneyText({
  amount,
  currency,
  variant = "strong",
  color,
  style,
  ...props
}: {
  amount: string;
  /** ISO currency code of the amount (`null` while it is unknown). When given,
   * the amount is written by `formatMoney`; when omitted it is shown as is. */
  currency?: string | null;
} & Omit<NTextProps, "children">): React.JSX.Element {
  // Signed zero arrives from the wire for rows that are exactly zero —
  // display the unsigned form (a nonzero sign is preserved verbatim).
  const display =
    currency === undefined
      ? amount.replace(/^-(?=0+(\.0+)?$)/, "")
      : formatMoney(amount, currency);
  return (
    <NText variant={variant} color={color} style={style} {...props}>
      {display}
    </NText>
  );
}

export type ButtonVariant = "primary" | "secondary" | "ghost" | "danger";
export type ButtonSize = "sm" | "md" | "lg";

export interface NButtonProps
  extends Omit<PressableProps, "style" | "children"> {
  variant?: ButtonVariant;
  size?: ButtonSize;
  icon?: IconName;
  block?: boolean;
  /** The action is in flight: a spinner replaces the label, the width holds. */
  loading?: boolean;
  /** The action just finished: a drawn check replaces the label for a moment.
   * The caller clears it. */
  succeeded?: boolean;
  /** For a label that is someone's own words (a chat's title): one line, cut
   * short. Fixed labels wrap instead, so none loses words. */
  oneLine?: boolean;
  style?: StyleProp<ViewStyle>;
  children: React.ReactNode;
}

export function Button({
  variant = "primary",
  size = "md",
  icon,
  block = false,
  loading = false,
  succeeded = false,
  oneLine = false,
  disabled,
  style,
  children,
  accessibilityLabel,
  onLayout,
  ...props
}: NButtonProps): React.JSX.Element {
  const { colors } = useTheme();
  const [idleWidth, setIdleWidth] = useState<number | undefined>();
  const heights: Record<ButtonSize, number> = {
    sm: sizing.controlSm,
    md: sizing.controlMd,
    lg: sizing.controlLg,
  };
  const palette: Record<
    ButtonVariant,
    { bg: string; fg: string; pressedBg: string; border: string }
  > = {
    primary: {
      bg: colors.actionDefault,
      fg: colors.textInverse,
      pressedBg: colors.actionPressed,
      border: "transparent",
    },
    secondary: {
      bg: colors.surfacePrimary,
      fg: colors.textPrimary,
      pressedBg: colors.surfaceSecondary,
      border: colors.borderDefault,
    },
    ghost: {
      bg: "transparent",
      fg: colors.textSecondary,
      pressedBg: colors.surfaceSecondary,
      border: "transparent",
    },
    danger: {
      bg: colors.dangerDefault,
      fg: colors.textInverse,
      pressedBg: darken(colors.dangerDefault, 0.14),
      border: "transparent",
    },
  };
  const p = palette[variant];
  const isDisabled = disabled || loading;
  const showsMark = succeeded && !loading;
  const handleLayout = useCallback(
    (event: LayoutChangeEvent) => {
      // The width of the resting label is what the spinner and the check hold.
      if (!loading && !succeeded) setIdleWidth(event.nativeEvent.layout.width);
      onLayout?.(event);
    },
    [loading, succeeded, onLayout],
  );
  // The label is hidden while the spinner or the check shows; keep the name.
  const name =
    accessibilityLabel ??
    (typeof children === "string" && (loading || succeeded)
      ? children
      : undefined);
  return (
    <PressableScale
      release={variant === "danger" ? "snappy" : "lively"}
      accessibilityRole="button"
      accessibilityLabel={name && showsMark ? `${name}, done` : name}
      accessibilityState={{
        disabled: Boolean(isDisabled),
        busy: loading,
      }}
      disabled={isDisabled || succeeded}
      onLayout={handleLayout}
      style={({ pressed }) => [
        styles.button,
        {
          // A floor, not a fixed height: a larger system text size grows it.
          minHeight: heights[size],
          paddingVertical: 4,
          paddingHorizontal: size === "sm" ? 12 : 16,
          minWidth: loading || succeeded ? idleWidth : undefined,
          backgroundColor: isDisabled
            ? variant === "primary" || variant === "danger"
              ? colors.surfaceSecondary
              : p.bg
            : pressed
              ? p.pressedBg
              : p.bg,
          borderColor: p.border,
          opacity:
            isDisabled && (variant === "secondary" || variant === "ghost")
              ? 0.5
              : 1,
          alignSelf: block ? "stretch" : "flex-start",
        },
        style,
      ]}
      {...props}
    >
      {loading ? (
        <ActivityIndicator size="small" color={p.fg} />
      ) : showsMark ? (
        <SuccessMark size={22} ring={false} color={p.fg} />
      ) : (
        <>
          {icon ? (
            <NIcon
              name={icon}
              size={16}
              color={isDisabled ? colors.textTertiary : p.fg}
            />
          ) : null}
          <NText
            variant="label"
            color={isDisabled ? colors.textTertiary : p.fg}
            numberOfLines={oneLine ? 1 : undefined}
            style={{
              includeFontPadding: false,
              flexShrink: 1,
              textAlign: "center",
            }}
          >
            {children}
          </NText>
        </>
      )}
    </PressableScale>
  );
}

export interface NIconButtonProps
  extends Omit<PressableProps, "style" | "children"> {
  icon: IconName;
  size?: number;
  variant?: "default" | "ghost";
  color?: string;
  /** Solid glyph, for a toggle that is on. Set `accessibilityState` too. */
  filled?: boolean;
  /** The press release; `snappy` on error and destructive steps. */
  release?: SpringName;
  style?: StyleProp<ViewStyle>;
}

export function IconButton({
  icon,
  size = 36,
  variant = "default",
  color,
  filled,
  disabled,
  style,
  ...props
}: NIconButtonProps): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <PressableScale
      accessibilityRole="button"
      disabled={disabled}
      style={[
        {
          width: size,
          height: size,
          borderRadius: radiusTokens.control,
          alignItems: "center",
          justifyContent: "center",
          backgroundColor:
            variant === "ghost" ? "transparent" : colors.surfaceSecondary,
          opacity: disabled ? 0.5 : 1,
        },
        style,
      ]}
      {...props}
    >
      <NIcon
        name={icon}
        size={16}
        color={color ?? colors.textSecondary}
        filled={filled}
      />
    </PressableScale>
  );
}

export interface NTextFieldProps extends TextInputProps {
  invalid?: boolean;
}

export function TextField({
  invalid,
  style,
  ...props
}: NTextFieldProps): React.JSX.Element {
  const { colors, typography } = useTheme();
  return (
    <RNTextInput
      placeholderTextColor={colors.textTertiary}
      style={[
        styles.field,
        props.multiline && styles.multiline,
        {
          backgroundColor: colors.surfacePrimary,
          borderColor: invalid ? colors.dangerDefault : colors.borderStrong,
          color: colors.textPrimary,
          fontSize: typography.body.fontSize,
          // A line height pushes a single-line iOS input's text below centre.
          lineHeight: props.multiline
            ? typography.body.lineHeight
            : undefined,
        },
        style,
      ]}
      {...props}
    />
  );
}

export function SearchField(props: NTextFieldProps): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View
      style={[styles.searchWrap, { backgroundColor: colors.surfaceSecondary }]}
    >
      <NIcon name="search" size={16} color={colors.textTertiary} />
      <RNTextInput
        placeholderTextColor={colors.textTertiary}
        style={[
          styles.searchInput,
          { color: colors.textPrimary },
          props.style as StyleProp<TextStyle>,
        ]}
        {...props}
      />
    </View>
  );
}

export type BadgeTone =
  | "accent"
  | "neutral"
  | "success"
  | "warning"
  | "danger"
  | "info";

export function Badge({
  tone = "neutral",
  children,
  style,
}: {
  tone?: BadgeTone;
  children: React.ReactNode;
  style?: StyleProp<ViewStyle>;
}): React.JSX.Element {
  const { colors } = useTheme();
  const palette: Record<BadgeTone, [string, string]> = {
    accent: [colors.accentSubtle, colors.accentStrong],
    neutral: [colors.surfaceSecondary, colors.textSecondary],
    success: [colors.positiveSubtle, colors.positiveDefault],
    warning: [colors.warningSubtle, colors.warningDefault],
    danger: [colors.dangerSubtle, colors.dangerDefault],
    info: [colors.infoSubtle, colors.infoDefault],
  };
  const [bg, fg] = palette[tone];
  return (
    <View style={[styles.badge, { backgroundColor: bg }, style]}>
      <NText variant="small" color={fg} style={{ fontWeight: "500" }}>
        {children}
      </NText>
    </View>
  );
}

export function Avatar({
  initials,
  size = 32,
  style,
}: {
  initials: string;
  size?: number;
  style?: StyleProp<ViewStyle>;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View
      style={[
        {
          width: size,
          height: size,
          borderRadius: size / 2,
          backgroundColor: colors.accentSubtle,
          alignItems: "center",
          justifyContent: "center",
        },
        style,
      ]}
    >
      <NText
        variant="caption"
        color={colors.accentStrong}
        style={{ fontWeight: "600" }}
      >
        {initials.slice(0, 2).toUpperCase()}
      </NText>
    </View>
  );
}

/** Width the thumb travels: track 44, minus the 2px border and 1px padding on
 * both sides, minus the 18px thumb. */
const SWITCH_TRAVEL = 20;

export function NSwitch({
  value,
  onValueChange,
}: {
  value: boolean;
  onValueChange: (next: boolean) => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  const reduced = useReducedMotion();
  const thumbX = useSharedValue(value ? SWITCH_TRAVEL : 0);
  useEffect(() => {
    thumbX.value = springTo(value ? SWITCH_TRAVEL : 0, "lively", reduced);
  }, [value, reduced, thumbX]);
  const thumbMotion = useAnimatedStyle(() => ({
    transform: [{ translateX: thumbX.value }],
  }));
  /** The off track is outlined in the tertiary text colour and the thumb takes
   * it too, so both clear 3:1 against the page in either theme; the specification's
   * border tones are decorative and do not. The thumb's side carries the state
   * as well as the colours. */
  const track = value ? colors.accentDefault : colors.textTertiary;
  return (
    <Pressable
      accessibilityRole="switch"
      accessibilityState={{ checked: value }}
      onPress={() => {
        haptic.selection();
        onValueChange(!value);
      }}
      style={{
        width: 44,
        height: 26,
        borderRadius: radiusTokens.full,
        borderWidth: 2,
        borderColor: track,
        backgroundColor: value ? colors.accentDefault : colors.surfaceSecondary,
        padding: 1,
        justifyContent: "center",
      }}
    >
      <Animated.View
        style={[
          {
            width: 18,
            height: 18,
            borderRadius: radiusTokens.full,
            backgroundColor: value ? colors.textInverse : colors.textTertiary,
            alignSelf: "flex-start",
          },
          thumbMotion,
        ]}
      />
    </Pressable>
  );
}

interface SegmentBox {
  x: number;
  y: number;
  width: number;
  height: number;
}

export function Segmented<T extends string>({
  options,
  value,
  onChange,
  style,
}: {
  /** With icons, each choice shows its picture above its label. */
  options: Array<{ value: T; label: string; icon?: IconName }>;
  value: T;
  onChange: (value: T) => void;
  style?: StyleProp<ViewStyle>;
}): React.JSX.Element {
  const { colors } = useTheme();
  const reduced = useReducedMotion();
  const [boxes, setBoxes] = useState<Partial<Record<T, SegmentBox>>>({});
  const active = boxes[value];
  const left = useSharedValue(0);
  const top = useSharedValue(0);
  const width = useSharedValue(0);
  const height = useSharedValue(0);
  const placed = useSharedValue(0);
  useEffect(() => {
    if (!active) return;
    if (placed.value === 0 || reduced) {
      // The first placement, and every placement under reduced motion, is a cut.
      left.value = active.x;
      top.value = active.y;
      width.value = active.width;
      height.value = active.height;
      placed.value = 1;
      return;
    }
    left.value = springTo(active.x, "snappy", false);
    top.value = springTo(active.y, "snappy", false);
    width.value = springTo(active.width, "snappy", false);
    height.value = springTo(active.height, "snappy", false);
  }, [active, reduced, left, top, width, height, placed]);
  const thumb = useAnimatedStyle(() => ({
    transform: [{ translateX: left.value }, { translateY: top.value }],
    width: width.value,
    height: height.value,
  }));
  const raised = {
    backgroundColor: colors.surfaceElevated,
    shadowColor: "#000",
    shadowOpacity: 0.06,
    shadowRadius: 4,
    shadowOffset: { width: 0, height: 1 },
  };
  return (
    <View
      style={[
        styles.segmented,
        { backgroundColor: colors.surfaceSecondary },
        style,
      ]}
    >
      {active ? (
        <Animated.View
          pointerEvents="none"
          style={[styles.segmentThumb, raised, thumb]}
        />
      ) : null}
      {options.map((opt) => {
        const selected = opt.value === value;
        return (
          <Pressable
            key={opt.value}
            accessibilityRole="button"
            accessibilityState={{ selected }}
            onLayout={(event) => {
              const { x, y, width: w, height: h } = event.nativeEvent.layout;
              setBoxes((prev) => {
                const was = prev[opt.value];
                return was &&
                  was.x === x &&
                  was.y === y &&
                  was.width === w &&
                  was.height === h
                  ? prev
                  : { ...prev, [opt.value]: { x, y, width: w, height: h } };
              });
            }}
            onPress={() => {
              if (!selected) haptic.selection();
              onChange(opt.value);
            }}
            style={[
              opt.icon ? styles.segmentWithIcon : styles.segment,
              selected && !active && raised,
            ]}
          >
            {opt.icon ? (
              <NIcon
                name={opt.icon}
                size={18}
                color={selected ? colors.accentStrong : colors.textTertiary}
              />
            ) : null}
            <NText
              variant="label"
              color={selected ? colors.textPrimary : colors.textTertiary}
              numberOfLines={1}
            >
              {opt.label}
            </NText>
          </Pressable>
        );
      })}
    </View>
  );
}

export function Divider({
  style,
}: {
  style?: StyleProp<ViewStyle>;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View
      style={[{ height: 1, backgroundColor: colors.borderDefault }, style]}
    />
  );
}

export function Skeleton({
  width,
  height = 14,
  radius: r = "xs",
  style,
}: {
  width?: number | `${number}%`;
  height?: number;
  /** A radius token, or a number for a shape that follows its content. */
  radius?: RadiusToken | number;
  style?: StyleProp<ViewStyle>;
}): React.JSX.Element {
  const { colors } = useTheme();
  const reduced = useReducedMotion();
  const pulse = useSharedValue(1);
  useEffect(() => {
    if (reduced) {
      cancelAnimation(pulse);
      pulse.value = 1;
      return;
    }
    pulse.value = withRepeat(
      withSequence(
        withTiming(0.55, { duration: 700, easing: effectEasing }),
        withTiming(1, { duration: 700, easing: effectEasing }),
      ),
      -1,
    );
    return () => cancelAnimation(pulse);
  }, [reduced, pulse]);
  const pulseStyle = useAnimatedStyle(() => ({ opacity: pulse.value }));
  return (
    <Animated.View
      style={[
        {
          width: width ?? "100%",
          height,
          borderRadius: typeof r === "number" ? r : radiusTokens[r],
          backgroundColor: colors.surfaceSecondary,
        },
        pulseStyle,
        style,
      ]}
    />
  );
}

export function Spinner({
  size = "small" as const,
}: {
  size?: "small" | "large";
}) {
  const { colors } = useTheme();
  return <ActivityIndicator size={size} color={colors.accentDefault} />;
}

export interface SurfaceProps extends ViewProps {
  tone?: "primary" | "secondary" | "elevated";
  /** A radius token, or a number for a shape that follows its content. */
  radius?: RadiusToken | number;
  bordered?: boolean;
}

export function Surface({
  tone = "primary",
  radius: r = "card",
  bordered = false,
  style,
  children,
  ...props
}: SurfaceProps): React.JSX.Element {
  const { colors } = useTheme();
  const bg =
    tone === "primary"
      ? colors.surfacePrimary
      : tone === "secondary"
        ? colors.surfaceSecondary
        : colors.surfaceElevated;
  return (
    <View
      style={[
        {
          backgroundColor: bg,
          borderRadius: typeof r === "number" ? r : radiusTokens[r],
          borderWidth: bordered ? 1 : 0,
          borderColor: colors.borderDefault,
        },
        style,
      ]}
      {...props}
    >
      {children}
    </View>
  );
}

export function Card({
  style,
  children,
}: {
  style?: StyleProp<ViewStyle>;
  children: React.ReactNode;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <Surface
      tone="primary"
      bordered
      style={[
        {
          padding: 16,
          shadowColor: "#000000",
          shadowOpacity: 0.05,
          shadowRadius: 10,
          shadowOffset: { width: 0, height: 2 },
          elevation: 1,
        },
        { borderColor: colors.borderDefault },
        style,
      ]}
    >
      {children}
    </Surface>
  );
}

const styles = StyleSheet.create({
  button: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "center",
    gap: 8,
    borderRadius: radiusTokens.control,
    borderWidth: 1,
  },
  field: {
    height: sizing.input,
    borderRadius: radiusTokens.control,
    borderWidth: 1,
    paddingHorizontal: 16,
  },
  // Less than a pill, so wrapped text clears the curve.
  multiline: { borderRadius: radiusTokens.lg, paddingVertical: 10 },
  searchWrap: {
    height: sizing.input,
    borderRadius: radiusTokens.control,
    flexDirection: "row",
    alignItems: "center",
    gap: 8,
    paddingHorizontal: 16,
    borderWidth: 1,
    borderColor: "transparent",
  },
  searchInput: { flex: 1, fontSize: 16, padding: 0 },
  badge: {
    alignSelf: "flex-start",
    paddingHorizontal: 8,
    paddingVertical: 2,
    borderRadius: radiusTokens.full,
  },
  segmented: {
    flexDirection: "row",
    flexWrap: "wrap",
    borderRadius: radiusTokens.card,
    padding: 3,
    gap: 2,
  },
  segmentThumb: {
    position: "absolute",
    left: 0,
    top: 0,
    borderRadius: radiusTokens.card - 3,
  },
  segment: {
    flexGrow: 1,
    flexBasis: "30%",
    minHeight: 28,
    borderRadius: radiusTokens.card - 3,
    alignItems: "center",
    justifyContent: "center",
    paddingVertical: 4,
  },
  segmentWithIcon: {
    flexGrow: 1,
    flexBasis: "30%",
    minHeight: 28,
    borderRadius: radiusTokens.card - 3,
    alignItems: "center",
    justifyContent: "center",
    paddingVertical: 8,
    gap: 4,
  },
});
