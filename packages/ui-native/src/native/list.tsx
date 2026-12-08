//! Native lists. `NativeList` holds record rows (pull to refresh);
//! `NativeForm` holds grouped sections, as settings and detail screens do.

import React from "react";
import { Column, FieldGroup, List, ListItem, Text } from "@expo/ui";

import { useTheme } from "../theme";
import { NativeAmount } from "./amount";

export function NativeList({
  children,
  onRefresh,
}: {
  children: React.ReactNode;
  onRefresh?: () => Promise<void>;
}): React.JSX.Element {
  return <List onRefresh={onRefresh}>{children}</List>;
}

export function NativeForm({
  children,
}: {
  children: React.ReactNode;
}): React.JSX.Element {
  return <FieldGroup>{children}</FieldGroup>;
}

export function NativeSection({
  title,
  children,
}: {
  title?: string;
  children: React.ReactNode;
}): React.JSX.Element {
  return <FieldGroup.Section title={title}>{children}</FieldGroup.Section>;
}

export interface NativeRowProps {
  title: string;
  subtitle?: string;
  /** A money figure, already formatted. */
  amount?: string;
  /** A status or plain value, in words, under the amount. */
  value?: string;
  /** Colour of `value`; the word itself always carries the meaning. */
  tone?: "neutral" | "success" | "danger";
  onPress?: () => void;
  testID?: string;
}

export function NativeRow({
  title,
  subtitle,
  amount,
  value,
  tone = "neutral",
  onPress,
  testID,
}: NativeRowProps): React.JSX.Element {
  const { colors } = useTheme();
  const toneColor = {
    neutral: colors.textSecondary,
    success: colors.positiveDefault,
    danger: colors.dangerDefault,
  }[tone];
  const trailing =
    amount || value ? (
      <Column alignment="end" spacing={2}>
        {amount ? (
          <NativeAmount color={colors.textPrimary}>{amount}</NativeAmount>
        ) : null}
        {value ? (
          <Text textStyle={{ color: toneColor, fontSize: 13 }}>{value}</Text>
        ) : null}
      </Column>
    ) : undefined;
  return (
    <ListItem
      onPress={onPress}
      supportingText={subtitle}
      trailing={trailing}
      testID={testID}
    >
      {title}
    </ListItem>
  );
}
