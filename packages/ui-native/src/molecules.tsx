import { Illustration } from "./illustration";
import type { IllustrationName } from "@finops/icons";
import React, { useEffect } from "react";
import {
  AccessibilityInfo,
  Platform,
  Pressable,
  ScrollView,
  StyleSheet,
  View,
  type StyleProp,
  type ViewStyle,
} from "react-native";
import type { IconName } from "@finops/icons";
import { radius } from "@finops/design-tokens";

import {
  Avatar,
  Badge,
  Button,
  MoneyText,
  NIcon,
  NText,
  Skeleton,
  type BadgeTone,
} from "./atoms";
import { FieldNameProvider, slopFor, useLargeText } from "./access";
import { PressableScale } from "./motion";
import { Symbol } from "./native/symbol";
import { SuccessMark } from "./success-mark";
import { useTheme } from "./theme";

export interface NavItemSpec {
  id: string;
  label: string;
  icon: IconName;
  badge?: string;
}

export type NavItemLayout = "row" | "rail" | "tab";

export function NavItem({
  item,
  active,
  onPress,
  layout = "row",
}: {
  item: NavItemSpec;
  active: boolean;
  onPress?: () => void;
  /** `row` = wide sidebar, `rail` = 88px medium rail (icon-only),
   * `tab` = compact bottom tab — Figma `molecule.nav-item` v2.0.1. */
  layout?: NavItemLayout;
}): React.JSX.Element {
  const { colors } = useTheme();
  if (layout === "rail") {
    return (
      <Pressable
        accessibilityRole="button"
        accessibilityLabel={item.label}
        accessibilityState={{ selected: active }}
        onPress={onPress}
        style={({ pressed }) => [
          styles.navRail,
          {
            backgroundColor: active
              ? colors.accentSubtle
              : pressed
                ? colors.surfaceSecondary
                : "transparent",
          },
        ]}
      >
        <NIcon
          name={item.icon}
          size={20}
          color={active ? colors.accentStrong : colors.textTertiary}
        />
      </Pressable>
    );
  }
  if (layout === "tab") {
    return (
      <Pressable
        accessibilityRole="button"
        accessibilityState={{ selected: active }}
        onPress={onPress}
        style={({ pressed }) => [styles.navTab, { opacity: pressed ? 0.8 : 1 }]}
      >
        <NIcon
          name={item.icon}
          size={20}
          color={active ? colors.accentStrong : colors.textTertiary}
        />
        <NText
          variant="overline"
          color={active ? colors.accentStrong : colors.textTertiary}
          numberOfLines={1}
        >
          {item.label}
        </NText>
      </Pressable>
    );
  }
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityState={{ selected: active }}
      onPress={onPress}
      style={({ pressed }) => [
        styles.navItem,
        {
          backgroundColor: active
            ? colors.accentSubtle
            : pressed
              ? colors.surfaceSecondary
              : "transparent",
        },
      ]}
    >
      <NIcon
        name={item.icon}
        size={18}
        color={active ? colors.accentStrong : colors.textTertiary}
      />
      <NText
        variant="label"
        color={active ? colors.accentStrong : colors.textSecondary}
        style={{ flex: 1 }}
        numberOfLines={1}
      >
        {item.label}
      </NText>
      {item.badge ? <Badge tone="neutral">{item.badge}</Badge> : null}
    </Pressable>
  );
}

export function NavSection({
  label,
  children,
}: {
  label?: string;
  children: React.ReactNode;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View style={{ marginBottom: 0 }}>
      {label ? (
        <NText
          variant="overline"
          color={colors.textTertiary}
          style={styles.navSectionLabel}
        >
          {label.toUpperCase()}
        </NText>
      ) : null}
      {children}
    </View>
  );
}

// Pictures first: they are how a place is found, so they are drawn large.
const CHIP_SIZES = {
  sm: [40, 22],
  md: [48, 26],
  lg: [56, 30],
  xl: [80, 42],
} as const;

export type ChipTone = "accent" | "solid" | "muted" | "success" | "danger";

/** A rounded square that leads a row, heading or tile. Decorative: the text
 * beside it carries the meaning. */
export function IconChip({
  icon,
  initials,
  size = "md",
  tone = "accent",
}: {
  icon?: IconName;
  initials?: string;
  size?: keyof typeof CHIP_SIZES;
  /** `solid` is the one emphasised chip a screen may have. */
  tone?: ChipTone;
}): React.JSX.Element {
  const { colors } = useTheme();
  const [box, glyph] = CHIP_SIZES[size];
  const color = {
    accent: colors.accentStrong,
    solid: colors.textInverse,
    muted: colors.textSecondary,
    success: colors.positiveDefault,
    danger: colors.dangerDefault,
  }[tone];
  return (
    <View
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
      style={[
        styles.iconChip,
        {
          width: box,
          height: box,
          borderRadius: size === "sm" ? radius.sm : radius.md,
          backgroundColor:
            tone === "solid" ? colors.accentDefault : colors.surfaceSecondary,
        },
      ]}
    >
      {initials ? (
        <NText variant="caption" color={color} style={{ fontWeight: "600" }}>
          {initials.slice(0, 2).toUpperCase()}
        </NText>
      ) : icon ? (
        <Symbol name={icon} size={glyph} color={color} />
      ) : null}
    </View>
  );
}

/** A section heading with its picture. */
export function SectionTitle({
  icon,
  title,
  aside,
}: {
  icon: IconName;
  title: string;
  aside?: React.ReactNode;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View style={styles.sectionTitle}>
      <IconChip icon={icon} size="sm" />
      <NText
        accessibilityRole="header"
        variant="strong"
        color={colors.textPrimary}
        style={{ flex: 1 }}
      >
        {title}
      </NText>
      {aside}
    </View>
  );
}

const TileColumns = React.createContext<2 | 3>(3);

/** A grid of `NavTile`s, three across unless there are only two or four. */
export function TileGrid({
  children,
  columns = 3,
}: {
  children: React.ReactNode;
  columns?: 2 | 3;
}): React.JSX.Element {
  return (
    <TileColumns.Provider value={columns}>
      <View style={styles.tileGrid}>{children}</View>
    </TileColumns.Provider>
  );
}

/** A destination or action as a large icon over its label, found by sight. */
export function NavTile({
  icon,
  label,
  onPress,
  featured = false,
  disabled = false,
}: {
  icon: IconName;
  label: string;
  onPress: () => void;
  /** The screen's usual way in: its chip is filled with the accent. */
  featured?: boolean;
  /** Not on offer yet: dimmed and announced as disabled. */
  disabled?: boolean;
}): React.JSX.Element {
  const { colors } = useTheme();
  const columns = React.useContext(TileColumns);
  return (
    <View style={[styles.tileCell, columns === 2 ? styles.tileHalf : null]}>
      <PressableScale
        accessibilityRole="button"
        accessibilityLabel={label}
        accessibilityState={{ disabled }}
        disabled={disabled}
        onPress={onPress}
        style={[styles.tile, { opacity: disabled ? 0.5 : 1 }]}
      >
        <IconChip icon={icon} size="xl" tone={featured ? "solid" : "accent"} />
        <NText
          variant="small"
          color={colors.textPrimary}
          numberOfLines={2}
          style={styles.tileLabel}
        >
          {label}
        </NText>
      </PressableScale>
    </View>
  );
}

export interface FilterChip<T extends string> {
  value: T;
  label: string;
  icon: IconName;
  /** Exact totals or a count under the label, one per line. */
  details?: string[];
}

/** A scrolling row of filters, each with its picture, its words and what it
 * adds up to. The chosen one is marked by its border and by its state, not by
 * colour alone. */
export function FilterChips<T extends string>({
  options,
  value,
  onChange,
}: {
  options: FilterChip<T>[];
  value: T;
  onChange: (value: T) => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <ScrollView
      horizontal
      showsHorizontalScrollIndicator={false}
      contentContainerStyle={styles.filterChips}
    >
      {options.map((option) => {
        const selected = option.value === value;
        return (
          <PressableScale
            key={option.value}
            accessibilityRole="button"
            accessibilityState={{ selected }}
            accessibilityLabel={[option.label, ...(option.details ?? [])].join(
              ", ",
            )}
            onPress={() => onChange(option.value)}
            style={[
              styles.filterChip,
              {
                backgroundColor: selected
                  ? colors.accentSubtle
                  : colors.surfacePrimary,
                borderColor: selected
                  ? colors.accentDefault
                  : colors.borderDefault,
                borderWidth: selected ? 2 : 1,
              },
            ]}
          >
            <View style={styles.filterChipHead}>
              <NIcon
                name={selected ? "check" : option.icon}
                size={14}
                color={selected ? colors.accentStrong : colors.textTertiary}
              />
              <NText variant="label" color={colors.textPrimary}>
                {option.label}
              </NText>
            </View>
            {option.details?.map((detail) => (
              <NText
                key={detail}
                variant="caption"
                color={colors.textSecondary}
              >
                {detail}
              </NText>
            ))}
          </PressableScale>
        );
      })}
    </ScrollView>
  );
}

export function WorkspaceSwitcher({
  name,
  meta,
  initials,
  onPress,
}: {
  name: string;
  meta?: string;
  initials: string;
  onPress?: () => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <Pressable
      accessibilityRole="button"
      onPress={onPress}
      style={({ pressed }) => [
        styles.workspace,
        {
          backgroundColor: colors.surfaceElevated,
          borderColor: colors.borderDefault,
          opacity: pressed ? 0.85 : 1,
        },
      ]}
    >
      <Avatar initials={initials} size={32} />
      <View style={{ flex: 1, minWidth: 0 }}>
        <NText variant="label" color={colors.textPrimary} numberOfLines={1}>
          {name}
        </NText>
        {meta ? (
          <NText variant="small" color={colors.textTertiary} numberOfLines={1}>
            {meta}
          </NText>
        ) : null}
      </View>
      <NIcon name="chevron-down" size={14} color={colors.textTertiary} />
    </Pressable>
  );
}

export function MetricCard({
  label,
  value,
  footer,
  tone,
  loading = false,
  icon,
  style,
}: {
  label: string;
  value: string;
  footer?: string;
  icon?: IconName;
  tone?: "accent";
  loading?: boolean;
  style?: StyleProp<ViewStyle>;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View
      style={[
        styles.metricCard,
        {
          backgroundColor:
            tone === "accent" ? colors.accentSubtle : colors.surfacePrimary,
          borderColor: colors.borderDefault,
        },
        style,
      ]}
    >
      <View style={styles.metricLabel}>
        {icon ? <IconChip icon={icon} size="sm" /> : null}
        <NText
          variant="small"
          color={colors.textSecondary}
          numberOfLines={icon ? 2 : 1}
          style={{ flex: 1 }}
        >
          {label}
        </NText>
      </View>
      {loading ? (
        <Skeleton height={26} width="60%" style={{ marginTop: 8 }} />
      ) : (
        <MoneyText
          amount={value}
          variant="title"
          color={tone === "accent" ? colors.accentStrong : colors.textPrimary}
          style={{ marginTop: 6 }}
          numberOfLines={1}
          adjustsFontSizeToFit
        />
      )}
      {footer ? (
        <View
          style={{
            flexDirection: "row",
            alignItems: "center",
            gap: 4,
            marginTop: 8,
          }}
        >
          <NIcon name="arrow" size={12} color={colors.textTertiary} />
          <NText variant="small" color={colors.textTertiary} numberOfLines={1}>
            {footer}
          </NText>
        </View>
      ) : null}
    </View>
  );
}

export interface ListRowProps {
  icon?: IconName;
  initials?: string;
  /** Colour of the leading chip; the icon or the status words carry the
   * meaning, never the colour alone. */
  iconTone?: ChipTone;
  title: string;
  subtitle?: string;
  status?: { label: string; tone: BadgeTone };
  amount?: string;
  trailingTop?: React.ReactNode;
  trailingBottom?: React.ReactNode;
  onPress?: () => void;
  style?: StyleProp<ViewStyle>;
}

export function ListRow({
  icon,
  initials,
  iconTone,
  title,
  subtitle,
  status,
  amount,
  trailingTop,
  trailingBottom,
  onPress,
  style,
}: ListRowProps): React.JSX.Element {
  const { colors } = useTheme();
  const badge = status ? (
    <Badge tone={status.tone}>{status.label}</Badge>
  ) : null;
  const trailing = Boolean(amount || trailingTop || trailingBottom);
  // Beside large text there is no room: the figure goes under the name.
  const large = useLargeText();
  const content = (
    <>
      {icon || initials ? (
        <IconChip icon={icon} initials={initials} tone={iconTone} />
      ) : null}
      <View style={{ flex: 1, minWidth: 0 }}>
        <NText variant="strong" color={colors.textPrimary} numberOfLines={1}>
          {title}
        </NText>
        {subtitle ? (
          <NText
            variant="small"
            color={colors.textTertiary}
            numberOfLines={2}
            style={{ marginTop: 2 }}
          >
            {subtitle}
          </NText>
        ) : null}
        {large ? (
          <View style={styles.under}>
            {amount ? (
              <MoneyText
                amount={amount}
                variant="strong"
                color={colors.textPrimary}
              />
            ) : (
              <TrailingNode value={trailingTop} />
            )}
            <TrailingNode value={trailingBottom} />
            {badge}
          </View>
        ) : null}
      </View>
      {/* In a box of its own, or the badge holds to the top of the row. */}
      {trailing || large || !badge ? null : <View>{badge}</View>}
      {trailing && !large ? (
        <View style={styles.trailing}>
          {amount ? (
            <MoneyText
              amount={amount}
              variant="strong"
              color={colors.textPrimary}
            />
          ) : (
            <TrailingNode value={trailingTop} />
          )}
          <TrailingNode value={trailingBottom} />
          {/* Under the amount: beside it, the two left no room for the name. */}
          {badge ? <View>{badge}</View> : null}
        </View>
      ) : null}
    </>
  );
  if (!onPress) return <View style={[styles.row, style]}>{content}</View>;
  return (
    <PressableScale
      scale="row"
      accessibilityRole="button"
      onPress={onPress}
      style={[styles.row, style]}
    >
      {content}
    </PressableScale>
  );
}

/** A raw string/number child inside <View> violates the native text
 * invariant — wrap primitives in NText, pass elements through untouched. */
function TrailingNode({
  value,
}: {
  value: React.ReactNode;
}): React.JSX.Element | null {
  const { colors } = useTheme();
  if (value === null || value === undefined || value === false) return null;
  if (typeof value === "string" || typeof value === "number") {
    return (
      <NText variant="caption" color={colors.textTertiary} numberOfLines={1}>
        {value}
      </NText>
    );
  }
  return <>{value}</>;
}

export function EmptyState({
  icon = "inbox",
  illustration,
  title,
  body,
  action,
}: {
  icon?: IconName;
  illustration?: IllustrationName;
  title: string;
  body?: string;
  action?: React.ReactNode;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View style={styles.empty}>
      {illustration ? (
        <Illustration name={illustration} width={160} />
      ) : (
        <View style={{ marginBottom: 14 }}>
          <IconChip icon={icon} size="xl" tone="muted" />
        </View>
      )}
      <NText
        accessibilityRole="header"
        variant="heading"
        color={colors.textPrimary}
        style={{ marginTop: 10, textAlign: "center" }}
      >
        {title}
      </NText>
      {body ? (
        <NText
          variant="small"
          color={colors.textSecondary}
          style={{ marginTop: 4, textAlign: "center" }}
        >
          {body}
        </NText>
      ) : null}
      {action ? <View style={{ marginTop: 10 }}>{action}</View> : null}
    </View>
  );
}

export function ErrorState({
  title,
  body,
  onRetry,
}: {
  title: string;
  body?: string;
  onRetry?: () => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View style={styles.empty}>
      <View
        style={[styles.emptyIcon, { backgroundColor: colors.dangerSubtle }]}
      >
        <NIcon name="close" size={20} color={colors.dangerDefault} />
      </View>
      <NText
        accessibilityRole="header"
        variant="heading"
        color={colors.textPrimary}
        style={{ marginTop: 10, textAlign: "center" }}
      >
        {title}
      </NText>
      {body ? (
        <NText
          variant="small"
          color={colors.textSecondary}
          style={{ marginTop: 4, textAlign: "center" }}
        >
          {body}
        </NText>
      ) : null}
      {onRetry ? (
        <Button
          variant="secondary"
          onPress={onRetry}
          style={{ marginTop: 10, alignSelf: "center" }}
        >
          Try again
        </Button>
      ) : null}
    </View>
  );
}

export function FormField({
  label,
  hint,
  children,
}: {
  label: string;
  hint?: string;
  children: React.ReactNode;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View style={{ marginBottom: 14 }}>
      <NText
        variant="label"
        color={colors.textSecondary}
        style={{ marginBottom: 6 }}
      >
        {label}
      </NText>
      <FieldNameProvider value={{ label, hint }}>{children}</FieldNameProvider>
      {hint ? (
        <NText
          variant="small"
          color={colors.textTertiary}
          style={{ marginTop: 4 }}
        >
          {hint}
        </NText>
      ) : null}
    </View>
  );
}

export function PromptChip({
  label,
  onPress,
}: {
  label: string;
  onPress?: () => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <Pressable
      accessibilityRole="button"
      hitSlop={slopFor(30)}
      onPress={onPress}
      style={({ pressed }) => [
        styles.chip,
        {
          backgroundColor: colors.surfaceSecondary,
          opacity: pressed ? 0.8 : 1,
        },
      ]}
    >
      <NIcon name="ask" size={13} color={colors.accentStrong} />
      <NText variant="small" color={colors.textSecondary} numberOfLines={1}>
        {label}
      </NText>
    </Pressable>
  );
}

export function RowSkeleton(): React.JSX.Element {
  return (
    <View style={styles.row}>
      <Skeleton width={40} height={40} radius="md" />
      <View style={{ flex: 1 }}>
        <Skeleton height={12} width="55%" />
        <Skeleton height={10} width="35%" style={{ marginTop: 5 }} />
      </View>
      <Skeleton height={12} width={70} />
    </View>
  );
}

/* ── v2.0.1 molecules (Figma `LM / Components`, file ow2pqKhjHANUgc2VLe4C7g) ── */

/** The end of a row: its status and its figure, one above the other when text
 * is large so that neither squeezes the name out. */
function RowEnd({
  status,
  amount,
}: {
  status?: { label: string; tone: BadgeTone };
  amount?: string;
}): React.JSX.Element {
  const { colors } = useTheme();
  const large = useLargeText();
  const badge = status ? (
    <Badge tone={status.tone}>{status.label}</Badge>
  ) : null;
  const figure = amount ? (
    <MoneyText amount={amount} variant="strong" color={colors.textPrimary} />
  ) : null;
  return large ? (
    <View style={styles.trailing}>
      {figure}
      {badge}
    </View>
  ) : (
    <>
      {badge}
      {figure}
    </>
  );
}

export function TaskRow({
  title,
  subtitle,
  status,
  icon = "tasks",
  amount,
  urgent = false,
  selected = false,
  onPress,
  style,
}: {
  title: string;
  subtitle?: string;
  status?: { label: string; tone: BadgeTone };
  icon?: IconName;
  amount?: string;
  urgent?: boolean;
  selected?: boolean;
  onPress?: () => void;
  style?: StyleProp<ViewStyle>;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <Pressable
      accessibilityRole="button"
      onPress={onPress}
      style={({ pressed }) => [
        styles.taskRow,
        {
          backgroundColor: selected
            ? colors.surfaceSelected
            : colors.surfacePrimary,
          borderColor: urgent ? colors.warningDefault : colors.borderDefault,
          opacity: pressed ? 0.92 : 1,
        },
        style,
      ]}
    >
      <View
        style={[styles.taskTile, { backgroundColor: colors.surfaceSecondary }]}
      >
        <NIcon name={icon} size={18} color={colors.textSecondary} />
      </View>
      <View style={{ flex: 1, minWidth: 0 }}>
        <NText variant="strong" color={colors.textPrimary} numberOfLines={1}>
          {title}
        </NText>
        {subtitle ? (
          <NText variant="small" color={colors.textSecondary} numberOfLines={1}>
            {subtitle}
          </NText>
        ) : null}
      </View>
      <RowEnd status={status} amount={amount} />
      {amount ? null : (
        <NIcon name="chevron" size={16} color={colors.textTertiary} />
      )}
    </Pressable>
  );
}

export function MoneyRow({
  title,
  subtitle,
  amount,
  status,
  direction,
  icon,
  onPress,
  style,
}: {
  title: string;
  subtitle?: string;
  amount: string;
  status?: { label: string; tone: BadgeTone };
  direction?: "in" | "out";
  icon?: IconName;
  onPress?: () => void;
  style?: StyleProp<ViewStyle>;
}): React.JSX.Element {
  const { colors } = useTheme();
  const resolvedIcon: IconName =
    icon ?? (direction === "in" ? "arrow" : "money");
  return (
    <Pressable
      accessibilityRole={onPress ? "button" : undefined}
      onPress={onPress}
      style={({ pressed }) => [
        styles.moneyRow,
        { opacity: onPress && pressed ? 0.8 : 1 },
        style,
      ]}
    >
      <View
        style={[
          styles.taskTile,
          {
            backgroundColor:
              direction === "in"
                ? colors.positiveSubtle
                : colors.surfaceSecondary,
          },
        ]}
      >
        <NIcon
          name={resolvedIcon}
          size={18}
          color={
            direction === "in" ? colors.positiveDefault : colors.textSecondary
          }
        />
      </View>
      <View style={{ flex: 1, minWidth: 0 }}>
        <NText variant="strong" color={colors.textPrimary} numberOfLines={1}>
          {title}
        </NText>
        {subtitle ? (
          <NText variant="small" color={colors.textSecondary} numberOfLines={1}>
            {subtitle}
          </NText>
        ) : null}
      </View>
      <RowEnd status={status} amount={amount} />
    </Pressable>
  );
}

export function EvidenceRow({
  title,
  meta,
  status,
  onPress,
  style,
}: {
  title: string;
  meta?: string;
  status?: { label: string; tone: BadgeTone };
  onPress?: () => void;
  style?: StyleProp<ViewStyle>;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <Pressable
      accessibilityRole={onPress ? "button" : undefined}
      onPress={onPress}
      style={({ pressed }) => [
        styles.moneyRow,
        { opacity: onPress && pressed ? 0.8 : 1 },
        style,
      ]}
    >
      <View
        style={[
          styles.taskTile,
          {
            width: 36,
            height: 36,
            borderRadius: radius.sm,
            backgroundColor: colors.infoSubtle,
          },
        ]}
      >
        <NIcon name="document" size={16} color={colors.infoDefault} />
      </View>
      <View style={{ flex: 1, minWidth: 0 }}>
        <NText variant="label" color={colors.textPrimary} numberOfLines={1}>
          {title}
        </NText>
        {meta ? (
          <NText variant="small" color={colors.textTertiary} numberOfLines={1}>
            {meta}
          </NText>
        ) : null}
      </View>
      <RowEnd status={status} />
      <NIcon name="chevron" size={14} color={colors.textTertiary} />
    </Pressable>
  );
}

export type NoticeTone = "info" | "positive" | "warning" | "danger" | "neutral";

export function Notice({
  tone = "info",
  title,
  children,
  action,
  icon,
  style,
}: {
  tone?: NoticeTone;
  title?: string;
  children: React.ReactNode;
  action?: React.ReactNode;
  icon?: IconName;
  style?: StyleProp<ViewStyle>;
}): React.JSX.Element {
  const { colors } = useTheme();
  const palette: Record<NoticeTone, [string, string, IconName]> = {
    info: [colors.infoSubtle, colors.infoDefault, "shield"],
    positive: [colors.positiveSubtle, colors.positiveDefault, "check"],
    warning: [colors.warningSubtle, colors.warningDefault, "warning"],
    danger: [colors.dangerSubtle, colors.dangerDefault, "warning"],
    neutral: [colors.surfaceSecondary, colors.textSecondary, "document"],
  };
  const [bg, fg, defaultIcon] = palette[tone];
  const large = useLargeText();
  const wrong = tone === "danger" || tone === "warning";
  const said = [title, typeof children === "string" ? children : null]
    .filter(Boolean)
    .join(". ");
  // Android speaks a live region; iOS has to be told. What went wrong is said
  // as it appears, wherever the person's finger is.
  useEffect(() => {
    if (tone === "danger" && said && Platform.OS === "ios")
      AccessibilityInfo.announceForAccessibility(said);
  }, [tone, said]);
  return (
    <View
      accessibilityLiveRegion={wrong ? "polite" : undefined}
      style={[
        styles.notice,
        // Beside large text a button would leave the words no width.
        large && action ? styles.noticeStacked : null,
        { backgroundColor: bg },
        style,
      ]}
    >
      <NIcon
        name={icon ?? defaultIcon}
        size={16}
        color={fg}
        style={{ marginTop: 2 }}
      />
      <View style={large && action ? null : { flex: 1, minWidth: 0 }}>
        {title ? (
          <NText variant="label" color={fg}>
            {title}
          </NText>
        ) : null}
        <NText variant="small" color={fg}>
          {children}
        </NText>
      </View>
      {action}
    </View>
  );
}

export function Kv({
  label,
  value,
  stacked: asked = false,
  style,
}: {
  label: string;
  value: React.ReactNode;
  stacked?: boolean;
  style?: StyleProp<ViewStyle>;
}): React.JSX.Element {
  const { colors } = useTheme();
  const large = useLargeText();
  const stacked = asked || large;
  return (
    <View
      style={[
        {
          flexDirection: stacked ? "column" : "row",
          justifyContent: "space-between",
          alignItems: stacked ? "flex-start" : "center",
          gap: stacked ? 2 : 16,
          paddingVertical: stacked ? 8 : 6,
        },
        style,
      ]}
    >
      <NText
        variant="small"
        color={colors.textTertiary}
        style={stacked ? undefined : { flex: 2 }}
      >
        {label}
      </NText>
      {typeof value === "string" ? (
        <NText
          variant="strong"
          color={colors.textPrimary}
          style={stacked ? undefined : { flex: 3, textAlign: "right" }}
        >
          {value}
        </NText>
      ) : (
        value
      )}
    </View>
  );
}

export type StepState = "done" | "current" | "todo";

export function Step({
  index,
  title,
  meta,
  state,
  style,
}: {
  index: number;
  title: string;
  meta?: string;
  state: StepState;
  style?: StyleProp<ViewStyle>;
}): React.JSX.Element {
  const { colors } = useTheme();
  const ring =
    state === "done"
      ? { bg: colors.positiveSubtle, fg: colors.positiveDefault }
      : state === "current"
        ? { bg: colors.accentSubtle, fg: colors.accentStrong }
        : { bg: colors.surfaceSecondary, fg: colors.textTertiary };
  const stateLabel =
    state === "done" ? "done" : state === "current" ? "current" : "to do";
  return (
    <View
      accessible
      accessibilityLabel={`Step ${index}, ${title}, ${stateLabel}${meta ? `, ${meta}` : ""}`}
      style={[
        { flexDirection: "row", alignItems: "center", gap: 12, minHeight: 48 },
        style,
      ]}
    >
      <View
        style={{
          width: 32,
          height: 32,
          borderRadius: 16,
          borderWidth: 2,
          borderColor:
            state === "current" ? colors.accentStrong : "transparent",
          backgroundColor: ring.bg,
          alignItems: "center",
          justifyContent: "center",
        }}
      >
        {state === "done" ? (
          <SuccessMark size={18} ring={false} color={ring.fg} />
        ) : (
          <NText variant="small" color={ring.fg} style={{ fontWeight: "600" }}>
            {index}
          </NText>
        )}
      </View>
      <View style={{ flex: 1, minWidth: 0 }}>
        <NText
          variant="strong"
          color={state === "todo" ? colors.textTertiary : colors.textPrimary}
          numberOfLines={1}
        >
          {title}
        </NText>
        {meta ? (
          <NText variant="small" color={colors.textTertiary} numberOfLines={1}>
            {meta}
          </NText>
        ) : null}
      </View>
    </View>
  );
}

export function Choice({
  icon,
  initials,
  title,
  subtitle,
  selected = false,
  disabled = false,
  onPress,
  style,
}: {
  icon?: IconName;
  initials?: string;
  title: string;
  /** Why it is off, when it is. */
  subtitle?: string;
  selected?: boolean;
  disabled?: boolean;
  onPress?: () => void;
  style?: StyleProp<ViewStyle>;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityState={{ selected, disabled }}
      disabled={disabled}
      onPress={onPress}
      style={({ pressed }) => [
        styles.choice,
        {
          borderColor: selected ? colors.accentStrong : colors.borderDefault,
          backgroundColor: selected
            ? colors.accentSubtle
            : disabled
              ? colors.surfaceSecondary
              : colors.surfacePrimary,
          opacity: pressed ? 0.92 : 1,
        },
        style,
      ]}
    >
      {initials ? (
        <IconChip initials={initials} />
      ) : icon ? (
        <View
          style={[
            styles.taskTile,
            {
              backgroundColor: selected
                ? colors.surfacePrimary
                : colors.surfaceSecondary,
            },
          ]}
        >
          <NIcon
            name={icon}
            size={18}
            color={selected ? colors.accentStrong : colors.textSecondary}
          />
        </View>
      ) : null}
      <View style={{ flex: 1, minWidth: 0 }}>
        <NText
          variant="strong"
          color={disabled ? colors.textSecondary : colors.textPrimary}
          numberOfLines={1}
        >
          {title}
        </NText>
        {subtitle ? (
          <NText
            variant="small"
            color={colors.textSecondary}
            numberOfLines={disabled ? undefined : 1}
          >
            {subtitle}
          </NText>
        ) : null}
      </View>
      {disabled ? null : (
        <View
          style={{
            width: 20,
            height: 20,
            borderRadius: 10,
            borderWidth: selected ? 6 : 2,
            borderColor: selected ? colors.accentStrong : colors.borderStrong,
          }}
        />
      )}
    </Pressable>
  );
}

const styles = StyleSheet.create({
  filterChips: { gap: 8, alignItems: "stretch" },
  filterChip: {
    minHeight: 48,
    justifyContent: "center",
    gap: 2,
    borderRadius: radius.card,
    paddingHorizontal: 12,
    paddingVertical: 8,
  },
  filterChipHead: { flexDirection: "row", alignItems: "center", gap: 6 },
  navItem: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    minHeight: 44,
    borderRadius: radius.sm,
    paddingHorizontal: 12,
    marginBottom: 2,
  },
  navRail: {
    width: 48,
    height: 48,
    borderRadius: radius.sm,
    alignItems: "center",
    justifyContent: "center",
    marginBottom: 4,
  },
  navTab: {
    alignItems: "center",
    justifyContent: "center",
    gap: 2,
    minHeight: 44,
    minWidth: 64,
    paddingHorizontal: 8,
  },
  navSectionLabel: {
    marginTop: 6,
    marginBottom: 4,
    paddingHorizontal: 10,
    letterSpacing: 0.6,
  },
  workspace: {
    flexDirection: "row",
    alignItems: "center",
    gap: 10,
    borderRadius: radius.card,
    borderWidth: 1,
    padding: 10,
    marginBottom: 6,
  },
  metricCard: {
    flex: 1,
    minWidth: "46%",
    borderRadius: radius.card,
    borderWidth: 1,
    padding: 14,
  },
  metricLabel: { flexDirection: "row", alignItems: "center", gap: 8 },
  row: {
    flexDirection: "row",
    alignItems: "center",
    gap: 10,
    minHeight: 56,
    paddingHorizontal: 4,
    paddingVertical: 6,
  },
  tileGrid: { flexDirection: "row", flexWrap: "wrap", marginHorizontal: -4 },
  tileCell: { width: "33.333%", padding: 4 },
  tileHalf: { width: "50%" },
  tile: {
    flex: 1,
    alignItems: "center",
    gap: 8,
    paddingVertical: 8,
    paddingHorizontal: 4,
  },
  iconChip: { alignItems: "center", justifyContent: "center" },
  sectionTitle: { flexDirection: "row", alignItems: "center", gap: 12 },
  tileLabel: { textAlign: "center", fontWeight: "500" },
  empty: {
    alignItems: "center",
    paddingVertical: 28,
    paddingHorizontal: 20,
  },
  emptyIcon: {
    width: 44,
    height: 44,
    borderRadius: radius.md,
    alignItems: "center",
    justifyContent: "center",
  },
  chip: {
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
    minHeight: 30,
    paddingVertical: 4,
    borderRadius: radius.full,
    paddingHorizontal: 10,
  },
  taskRow: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    minHeight: 80,
    paddingVertical: 12,
    paddingHorizontal: 16,
    borderRadius: radius.card,
    borderWidth: 1,
  },
  taskTile: {
    width: 40,
    height: 40,
    borderRadius: radius.sm,
    alignItems: "center",
    justifyContent: "center",
  },
  moneyRow: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    minHeight: 64,
    paddingVertical: 6,
  },
  notice: {
    flexDirection: "row",
    alignItems: "flex-start",
    gap: 10,
    paddingVertical: 12,
    paddingHorizontal: 14,
    borderRadius: radius.card,
  },
  noticeStacked: { flexDirection: "column" },
  trailing: {
    alignItems: "flex-end",
    marginLeft: 8,
    gap: 2,
    flexShrink: 1,
    maxWidth: "60%",
  },
  under: { alignItems: "flex-start", gap: 4, marginTop: 4 },
  choice: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    minHeight: 64,
    paddingVertical: 12,
    paddingHorizontal: 16,
    borderRadius: radius.card,
    borderWidth: 1,
  },
});
