//! Sections and rows inside `NativeList` and `NativeForm`.

import React from "react";
import { Column, FieldGroup, ListItem, Text } from "@expo/ui";

import { useTheme } from "../theme";
import { NativeAmount } from "./amount";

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
      // Styled here: the library's own secondary colour comes out as the
      // headline's on iOS, leaving the two lines looking the same.
      supportingText={
        subtitle ? (
          <Text textStyle={{ color: colors.textSecondary, fontSize: 15 }}>
            {subtitle}
          </Text>
        ) : undefined
      }
      trailing={trailing}
      testID={testID}
    >
      {title}
    </ListItem>
  );
}
