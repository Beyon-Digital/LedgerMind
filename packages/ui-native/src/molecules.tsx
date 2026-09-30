import React from "react";
import { Pressable, StyleSheet, View, type StyleProp, type ViewStyle } from "react-native";
import type { IconName } from "@finops/icons";

import {
  Avatar,
  Badge,
  IconButton,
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

export function NavItem({
  item,
  active,
  onPress,
}: {
  item: NavItemSpec;
  active: boolean;
  onPress?: () => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityState={{ selected: active }}
      onPress={onPress}
      style={({ pressed }) => [
        styles.navItem,
        {
          backgroundColor: active
            ? colors.surfaceSelected
            : pressed
              ? colors.surfaceSecondary
              : "transparent",
        },
      ]}
    >
      <NIcon
        name={item.icon}
        size={17}
        color={active ? colors.accentStrong : colors.textTertiary}
      />
      <NText
        variant="bodyMedium"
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
    <View style={{ marginBottom: 4 }}>
      {label ? (
        <NText
          variant="caption"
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
        <NText variant="smallMedium" color={colors.textPrimary} numberOfLines={1}>
          {name}
        </NText>
        {meta ? (
          <NText variant="caption" color={colors.textTertiary} numberOfLines={1}>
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
        <View style={{ flexDirection: "row", alignItems: "center", gap: 4, marginTop: 8 }}>
          <NIcon name="arrow-up-right" size={12} color={colors.textTertiary} />
          <NText variant="caption" color={colors.textTertiary} numberOfLines={1}>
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
            <NText variant="caption" color={colors.textSecondary} style={{ fontWeight: "600" }}>
              {initials}
            </NText>
          ) : (
            <NIcon name={icon!} size={16} color={colors.textSecondary} />
          )}
        </View>
      ) : null}
      <View style={{ flex: 1, minWidth: 0 }}>
        <NText variant="smallMedium" color={colors.textPrimary} numberOfLines={1}>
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
            <MoneyText amount={amount} variant="smallMedium" color={colors.textPrimary} />
          ) : (
            (trailingTop as React.ReactNode)
          )}
          {trailingBottom}
        </View>
      ) : null}
    </Pressable>
  );
}

export function EmptyState({
  icon = "inbox",
  title,
  body,
  action,
}: {
  icon?: IconName;
  title: string;
  body?: string;
  action?: React.ReactNode;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View style={styles.empty}>
      <View
        style={[
          styles.emptyIcon,
          { backgroundColor: colors.surfaceSecondary },
        ]}
      >
        <NIcon name={icon} size={20} color={colors.textTertiary} />
      </View>
      <NText variant="headingSm" color={colors.textPrimary} style={{ marginTop: 10, textAlign: "center" }}>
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
      <View style={[styles.emptyIcon, { backgroundColor: colors.dangerSubtle }]}>
        <NIcon name="close" size={20} color={colors.dangerDefault} />
      </View>
      <NText variant="headingSm" color={colors.textPrimary} style={{ marginTop: 10, textAlign: "center" }}>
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
          <NText variant="smallMedium" color={colors.accentStrong}>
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
      <NText variant="smallMedium" color={colors.textSecondary} style={{ marginBottom: 6 }}>
        {label}
      </NText>
      {children}
      {hint ? (
        <NText variant="caption" color={colors.textTertiary} style={{ marginTop: 4 }}>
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
        { backgroundColor: colors.surfaceSecondary, opacity: pressed ? 0.8 : 1 },
      ]}
    >
      <NIcon name="sparkles" size={13} color={colors.accentStrong} />
      <NText variant="caption" color={colors.textSecondary} numberOfLines={1}>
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

const styles = StyleSheet.create({
  navItem: {
    flexDirection: "row",
    alignItems: "center",
    gap: 12,
    height: 40,
    borderRadius: 10,
    paddingHorizontal: 10,
    marginBottom: 2,
  },
  navSectionLabel: {
    marginTop: 12,
    marginBottom: 6,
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
});
