import { Illustration } from "./illustration";
import type { IllustrationName } from "@finops/icons";
import React from "react";
import {
  Pressable,
  StyleSheet,
  View,
  type StyleProp,
  type ViewStyle,
} from "react-native";
import type { IconName } from "@finops/icons";

import {
  Avatar,
  Badge,
  MoneyText,
  NIcon,
  NText,
  Skeleton,
  type BadgeTone,
} from "./atoms";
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
  style,
}: {
  label: string;
  value: string;
  footer?: string;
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
      <NText variant="small" color={colors.textSecondary} numberOfLines={1}>
        {label}
      </NText>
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
  return (
    <Pressable
      accessibilityRole={onPress ? "button" : undefined}
      onPress={onPress}
      style={({ pressed }) => [
        styles.row,
        { opacity: onPress && pressed ? 0.75 : 1 },
        style,
      ]}
    >
      {icon || initials ? (
        <View
          style={[
            styles.rowBadge,
            { backgroundColor: colors.surfaceSecondary },
          ]}
        >
          {initials ? (
            <NText
              variant="caption"
              color={colors.textSecondary}
              style={{ fontWeight: "600" }}
            >
              {initials}
            </NText>
          ) : (
            <NIcon name={icon!} size={16} color={colors.textSecondary} />
          )}
        </View>
      ) : null}
      <View style={{ flex: 1, minWidth: 0 }}>
        <NText variant="strong" color={colors.textPrimary} numberOfLines={1}>
          {title}
        </NText>
        {subtitle ? (
          <NText
            variant="small"
            color={colors.textTertiary}
            numberOfLines={1}
            style={{ marginTop: 2 }}
          >
            {subtitle}
          </NText>
        ) : null}
      </View>
      {status ? <Badge tone={status.tone}>{status.label}</Badge> : null}
      {amount || trailingTop || trailingBottom ? (
        <View style={{ alignItems: "flex-end", marginLeft: 8 }}>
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
        </View>
      ) : null}
    </Pressable>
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
        <View
          style={[
            styles.emptyIcon,
            { backgroundColor: colors.surfaceSecondary },
          ]}
        >
          <NIcon name={icon} size={20} color={colors.textTertiary} />
        </View>
      )}
      <NText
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
        <Pressable onPress={onRetry} style={{ marginTop: 10 }}>
          <NText variant="label" color={colors.accentStrong}>
            Try again
          </NText>
        </Pressable>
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
      {children}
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
      <Skeleton width={36} height={36} radius={10} />
      <View style={{ flex: 1 }}>
        <Skeleton height={12} width="55%" />
        <Skeleton height={10} width="35%" style={{ marginTop: 5 }} />
      </View>
      <Skeleton height={12} width={70} />
    </View>
  );
}

/* ── v2.0.1 molecules (Figma `LM / Components`, file ow2pqKhjHANUgc2VLe4C7g) ── */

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
      {status ? <Badge tone={status.tone}>{status.label}</Badge> : null}
      {amount ? (
        <MoneyText
          amount={amount}
          variant="strong"
          color={colors.textPrimary}
        />
      ) : (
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
      {status ? <Badge tone={status.tone}>{status.label}</Badge> : null}
      <MoneyText amount={amount} variant="strong" color={colors.textPrimary} />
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
            borderRadius: 10,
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
      {status ? <Badge tone={status.tone}>{status.label}</Badge> : null}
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
  return (
    <View style={[styles.notice, { backgroundColor: bg }, style]}>
      <NIcon
        name={icon ?? defaultIcon}
        size={16}
        color={fg}
        style={{ marginTop: 2 }}
      />
      <View style={{ flex: 1, minWidth: 0 }}>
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
  stacked = false,
  style,
}: {
  label: string;
  value: React.ReactNode;
  stacked?: boolean;
  style?: StyleProp<ViewStyle>;
}): React.JSX.Element {
  const { colors } = useTheme();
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
          <NIcon name="check" size={14} color={ring.fg} />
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
  title,
  subtitle,
  selected = false,
  onPress,
  style,
}: {
  icon?: IconName;
  title: string;
  subtitle?: string;
  selected?: boolean;
  onPress?: () => void;
  style?: StyleProp<ViewStyle>;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityState={{ selected }}
      onPress={onPress}
      style={({ pressed }) => [
        styles.choice,
        {
          borderColor: selected ? colors.accentStrong : colors.borderDefault,
          backgroundColor: selected
            ? colors.accentSubtle
            : colors.surfacePrimary,
          opacity: pressed ? 0.92 : 1,
        },
        style,
      ]}
    >
      {icon ? (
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
        <NText variant="strong" color={colors.textPrimary} numberOfLines={1}>
          {title}
        </NText>
        {subtitle ? (
          <NText variant="small" color={colors.textSecondary} numberOfLines={1}>
            {subtitle}
          </NText>
        ) : null}
      </View>
      <View
        style={{
          width: 20,
          height: 20,
          borderRadius: 10,
          borderWidth: selected ? 6 : 2,
          borderColor: selected ? colors.accentStrong : colors.borderStrong,
        }}
      />
    </Pressable>
  );
}

const styles = StyleSheet.create({
  navItem: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    height: 44,
    borderRadius: 12,
    paddingHorizontal: 12,
    marginBottom: 2,
  },
  navRail: {
    width: 48,
    height: 48,
    borderRadius: 12,
    alignItems: "center",
    justifyContent: "center",
    marginBottom: 4,
  },
  navTab: {
    alignItems: "center",
    justifyContent: "center",
    gap: 2,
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
    borderRadius: 14,
    borderWidth: 1,
    padding: 10,
    marginBottom: 6,
  },
  metricCard: {
    flex: 1,
    minWidth: "46%",
    borderRadius: 16,
    borderWidth: 1,
    padding: 14,
  },
  row: {
    flexDirection: "row",
    alignItems: "center",
    gap: 10,
    minHeight: 56,
    paddingHorizontal: 4,
    paddingVertical: 6,
  },
  rowBadge: {
    width: 36,
    height: 36,
    borderRadius: 10,
    alignItems: "center",
    justifyContent: "center",
  },
  empty: {
    alignItems: "center",
    paddingVertical: 28,
    paddingHorizontal: 20,
  },
  emptyIcon: {
    width: 44,
    height: 44,
    borderRadius: 14,
    alignItems: "center",
    justifyContent: "center",
  },
  chip: {
    flexDirection: "row",
    alignItems: "center",
    gap: 6,
    height: 30,
    borderRadius: 999,
    paddingHorizontal: 10,
  },
  taskRow: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    minHeight: 80,
    paddingVertical: 12,
    paddingHorizontal: 16,
    borderRadius: 16,
    borderWidth: 1,
  },
  taskTile: {
    width: 40,
    height: 40,
    borderRadius: 12,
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
    borderRadius: 12,
  },
  choice: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    minHeight: 64,
    paddingVertical: 12,
    paddingHorizontal: 16,
    borderRadius: 16,
    borderWidth: 1,
  },
});
