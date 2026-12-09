//! UX v2 money-in lane — shared screen primitives (ui-native).

import React, { useState } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import {
  Badge,
  ListRow,
  MoneyText,
  NIcon,
  NText,
  RowSkeleton,
  Surface,
  useTheme,
} from "@finops/ui-native";
import { radius } from "@finops/design-tokens";

import { Sheet } from "../../components/sheet";
import type { CommercialContact } from "./api";

/** An amount in its currency — "—" when absent. */
export function Money({
  amount,
  currency,
  variant = "bodyMedium",
  color,
}: {
  amount: string | null | undefined;
  currency?: string | null;
  variant?:
    | "body"
    | "bodyMedium"
    | "small"
    | "smallMedium"
    | "caption"
    | "title"
    | "heading"
    | "display";
  color?: string;
}): React.JSX.Element {
  const { colors } = useTheme();
  if (!amount) {
    return (
      <NText variant={variant} color={color ?? colors.textTertiary}>
        —
      </NText>
    );
  }
  return (
    <MoneyText
      amount={amount}
      currency={currency ?? null}
      variant={variant}
      color={color ?? colors.textPrimary}
    />
  );
}

export function LaneLoading(): React.JSX.Element {
  return (
    <View>
      <RowSkeleton />
      <RowSkeleton />
      <RowSkeleton />
    </View>
  );
}

/** Inline info/warning strip — the mobile LaneNotice. */
export function LaneNotice({
  tone = "accent",
  children,
}: {
  tone?: "accent" | "warning";
  children: React.ReactNode;
}): React.JSX.Element {
  const { colors } = useTheme();
  const fg = tone === "warning" ? colors.warningDefault : colors.accentStrong;
  const bg = tone === "warning" ? colors.warningSubtle : colors.accentSubtle;
  return (
    <Surface style={[styles.notice, { backgroundColor: bg }]}>
      <NIcon name="inbox" size={15} color={fg} />
      <NText variant="small" color={fg} style={{ flex: 1 }}>
        {children}
      </NText>
    </Surface>
  );
}

export function StatusPill({
  label,
  tone,
}: {
  label: string;
  tone: "accent" | "neutral" | "success" | "warning" | "danger" | "info";
}): React.JSX.Element {
  return <Badge tone={tone}>{label}</Badge>;
}

/** Customer display name, or a short party ref when contacts haven't loaded. */
export function partyName(
  contacts: CommercialContact[] | undefined,
  partyId: string | null | undefined,
): string {
  if (!partyId) return "—";
  const hit = contacts?.find((c) => c.party_id === partyId || c.id === partyId);
  return hit?.name ?? `Party ${partyId.slice(0, 8)}`;
}

/** Key/value fact row used by detail cards (the web lm-facts analog). */
export function Fact({
  label,
  children,
}: {
  label: string;
  children: React.ReactNode;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View style={styles.fact}>
      <NText variant="caption" color={colors.textTertiary}>
        {label}
      </NText>
      <NText
        variant="bodyMedium"
        color={colors.textPrimary}
        style={{ marginTop: 2 }}
      >
        {children}
      </NText>
    </View>
  );
}

/** Bottom-pinned primary action area for `decision` layouts — the phone
 * renders the designed "sticky primary action". */
export function DecisionBar({
  note,
  children,
}: {
  note?: string;
  children: React.ReactNode;
}): React.JSX.Element {
  const { colors } = useTheme();
  const insets = useSafeAreaInsets();
  return (
    <View
      style={[
        styles.decisionBar,
        {
          backgroundColor: colors.surfacePrimary,
          borderTopColor: colors.borderDefault,
          paddingBottom: 10 + insets.bottom,
        },
      ]}
    >
      {note ? (
        <NText
          variant="caption"
          color={colors.textTertiary}
          style={styles.decisionNote}
        >
          {note}
        </NText>
      ) : null}
      <View style={styles.decisionRow}>{children}</View>
    </View>
  );
}

export interface PickOption {
  value: string;
  label: string;
  subtitle?: string;
}

/** Native Select: a field-style Pressable that opens a Sheet of options. */
export function FieldPicker({
  value,
  placeholder,
  options,
  onChange,
  disabled,
}: {
  value: string;
  placeholder: string;
  options: PickOption[];
  onChange: (value: string) => void;
  disabled?: boolean;
}): React.JSX.Element {
  const { colors } = useTheme();
  const [open, setOpen] = useState(false);
  const selected = options.find((o) => o.value === value);
  return (
    <>
      <Pressable
        accessibilityRole="button"
        disabled={disabled}
        onPress={() => setOpen(true)}
        style={[
          styles.pickerField,
          {
            backgroundColor: colors.surfaceSecondary,
            opacity: disabled ? 0.5 : 1,
          },
        ]}
      >
        <NText
          variant="body"
          color={selected ? colors.textPrimary : colors.textTertiary}
          style={{ flex: 1 }}
          numberOfLines={1}
        >
          {selected?.label ?? placeholder}
        </NText>
        <NIcon name="chevron-down" size={16} color={colors.textTertiary} />
      </Pressable>
      <Sheet open={open} title={placeholder} onClose={() => setOpen(false)}>
        {options.length === 0 ? (
          <NText
            variant="small"
            color={colors.textTertiary}
            style={{ paddingVertical: 16 }}
          >
            Nothing to choose from.
          </NText>
        ) : null}
        {options.map((o) => (
          <ListRow
            key={o.value}
            title={o.label}
            subtitle={o.subtitle}
            status={
              o.value === value
                ? { label: "Selected", tone: "accent" }
                : undefined
            }
            onPress={() => {
              setOpen(false);
              onChange(o.value);
            }}
          />
        ))}
      </Sheet>
    </>
  );
}

const styles = StyleSheet.create({
  notice: {
    flexDirection: "row",
    alignItems: "flex-start",
    gap: 8,
    padding: 12,
    borderRadius: radius.card,
  },
  fact: { marginBottom: 12, minWidth: "45%" },
  decisionBar: {
    borderTopWidth: 1,
    paddingHorizontal: 16,
    paddingTop: 10,
  },
  decisionNote: { marginBottom: 8 },
  decisionRow: { flexDirection: "row", gap: 10 },
  pickerField: {
    flexDirection: "row",
    alignItems: "center",
    gap: 8,
    borderRadius: radius.control,
    paddingHorizontal: 16,
    height: 44,
  },
});
