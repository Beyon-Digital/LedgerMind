import React from "react";
import {
  ActivityIndicator,
  Pressable,
  StyleSheet,
  Text as RNText,
  TextInput as RNTextInput,
  View,
  type PressableProps,
  type StyleProp,
  type TextInputProps,
  type TextStyle,
  type ViewProps,
  type ViewStyle,
} from "react-native";
import Svg, { Path } from "react-native-svg";
import { glyphFor, type IconName } from "@finops/icons";
import { sizing } from "@finops/design-tokens";

import { useTheme } from "./theme";

type Variant = keyof ReturnType<typeof useTheme>["typography"];

export function NIcon({
  name,
  size = 18,
  color,
  style,
}: {
  name: IconName;
  size?: number;
  color?: string;
  style?: StyleProp<ViewStyle>;
}): React.JSX.Element {
  const { colors } = useTheme();
  const glyph = glyphFor(name);
  const resolved = color ?? colors.textSecondary;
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
  return <RNText style={[themed, style]} {...props} />;
}

export function MoneyText({
  amount,
  variant = "strong",
  color,
  style,
  ...props
}: { amount: string } & Omit<NTextProps, "children">): React.JSX.Element {
  // Signed zero arrives from the wire for rows that are exactly zero —
  // display the unsigned form (a nonzero sign is preserved verbatim).
  const display = amount.replace(/^-(?=0+(\.0+)?$)/, "");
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
  loading?: boolean;
  style?: StyleProp<ViewStyle>;
  children: React.ReactNode;
}

export function Button({
  variant = "primary",
  size = "md",
  icon,
  block = false,
  loading = false,
  disabled,
  style,
  children,
  ...props
}: NButtonProps): React.JSX.Element {
  const { colors } = useTheme();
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
      pressedBg: colors.dangerDefault,
      border: "transparent",
    },
  };
  const p = palette[variant];
  const isDisabled = disabled || loading;
  return (
    <Pressable
      accessibilityRole="button"
      disabled={isDisabled}
      style={({ pressed }) => [
        styles.button,
        {
          height: heights[size],
          paddingHorizontal: size === "sm" ? 12 : 16,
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
              : pressed && variant !== "primary"
                ? 0.88
                : 1,
          alignSelf: block ? "stretch" : "flex-start",
        },
        style,
      ]}
      {...props}
    >
      {loading ? (
        <ActivityIndicator size="small" color={p.fg} />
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
            style={{ includeFontPadding: false }}
          >
            {children}
          </NText>
        </>
      )}
    </Pressable>
  );
}

export interface NIconButtonProps
  extends Omit<PressableProps, "style" | "children"> {
  icon: IconName;
  size?: number;
  variant?: "default" | "ghost";
  color?: string;
  style?: StyleProp<ViewStyle>;
}

export function IconButton({
  icon,
  size = 36,
  variant = "default",
  color,
  disabled,
  style,
  ...props
}: NIconButtonProps): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <Pressable
      accessibilityRole="button"
      disabled={disabled}
      style={({ pressed }) => [
        {
          width: size,
          height: size,
          borderRadius: 12,
          alignItems: "center",
          justifyContent: "center",
          backgroundColor:
            variant === "ghost" ? "transparent" : colors.surfaceSecondary,
          opacity: disabled ? 0.5 : pressed ? 0.7 : 1,
        },
        style,
      ]}
      {...props}
    >
      <NIcon name={icon} size={16} color={color ?? colors.textSecondary} />
    </Pressable>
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
        {
          backgroundColor: colors.surfacePrimary,
          borderColor: invalid ? colors.dangerDefault : colors.borderStrong,
          color: colors.textPrimary,
          fontSize: typography.body.fontSize,
          lineHeight: typography.body.lineHeight,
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

export function NSwitch({
  value,
  onValueChange,
}: {
  value: boolean;
  onValueChange: (next: boolean) => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  /** The off track is outlined in the tertiary text colour and the thumb takes
   * it too, so both clear 3:1 against the page in either theme; the specification's
   * border tones are decorative and do not. The thumb's side carries the state
   * as well as the colours. */
  const track = value ? colors.accentDefault : colors.textTertiary;
  return (
    <Pressable
      accessibilityRole="switch"
      accessibilityState={{ checked: value }}
      onPress={() => onValueChange(!value)}
      style={{
        width: 44,
        height: 26,
        borderRadius: 13,
        borderWidth: 2,
        borderColor: track,
        backgroundColor: value ? colors.accentDefault : colors.surfaceSecondary,
        padding: 1,
        justifyContent: "center",
      }}
    >
      <View
        style={{
          width: 18,
          height: 18,
          borderRadius: 9,
          backgroundColor: value ? colors.textInverse : colors.textTertiary,
          alignSelf: value ? "flex-end" : "flex-start",
        }}
      />
    </Pressable>
  );
}

export function Segmented<T extends string>({
  options,
  value,
  onChange,
  style,
}: {
  options: Array<{ value: T; label: string }>;
  value: T;
  onChange: (value: T) => void;
  style?: StyleProp<ViewStyle>;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View
      style={[
        styles.segmented,
        { backgroundColor: colors.surfaceSecondary },
        style,
      ]}
    >
      {options.map((opt) => {
        const active = opt.value === value;
        return (
          <Pressable
            key={opt.value}
            accessibilityRole="button"
            accessibilityState={{ selected: active }}
            onPress={() => onChange(opt.value)}
            style={[
              styles.segment,
              active && {
                backgroundColor: colors.surfaceElevated,
                shadowColor: "#000",
                shadowOpacity: 0.06,
                shadowRadius: 4,
                shadowOffset: { width: 0, height: 1 },
              },
            ]}
          >
            <NText
              variant="label"
              color={active ? colors.textPrimary : colors.textTertiary}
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
  radius: r = 6,
  style,
}: {
  width?: number | `${number}%`;
  height?: number;
  radius?: number;
  style?: StyleProp<ViewStyle>;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View
      style={[
        {
          width: width ?? "100%",
          height,
          borderRadius: r,
          backgroundColor: colors.surfaceSecondary,
        },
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
  radius?: number;
  bordered?: boolean;
}

export function Surface({
  tone = "primary",
  radius: r = 16,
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
          borderRadius: r,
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
      radius={20}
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
    borderRadius: 12,
    borderWidth: 1,
  },
  field: {
    height: sizing.input,
    borderRadius: 12,
    borderWidth: 1,
    paddingHorizontal: 12,
  },
  searchWrap: {
    height: sizing.input,
    borderRadius: 12,
    flexDirection: "row",
    alignItems: "center",
    gap: 8,
    paddingHorizontal: 12,
    borderWidth: 1,
    borderColor: "transparent",
  },
  searchInput: { flex: 1, fontSize: 16, padding: 0 },
  badge: {
    alignSelf: "flex-start",
    paddingHorizontal: 8,
    paddingVertical: 2,
    borderRadius: 999,
  },
  segmented: {
    flexDirection: "row",
    flexWrap: "wrap",
    borderRadius: 12,
    padding: 3,
    gap: 2,
  },
  segment: {
    flexGrow: 1,
    flexBasis: "30%",
    minHeight: 28,
    borderRadius: 8,
    alignItems: "center",
    justifyContent: "center",
    paddingVertical: 4,
  },
});
