//! Sections and rows inside `NativeList` and `NativeForm`.

import React from "react";
import { Platform, useWindowDimensions } from "react-native";
import { Column, FieldGroup, ListItem, Text } from "@expo/ui";

import { useLargeText } from "../access";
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
  // Beside large text there is no room: the figures go under the name.
  const large = useLargeText();
  // Android scales a given size with the reader's setting; iOS leaves it as is.
  // Twice is the most at which an amount of crores still fits on one line.
  const { fontScale } = useWindowDimensions();
  const sized = (size: number) =>
    Platform.OS === "ios" ? size * Math.min(fontScale, 2) : size;
  const under = large ? [subtitle, amount, value] : [subtitle];
  const supporting = under.filter(Boolean).join("\n");
  const toneColor = {
    neutral: colors.textSecondary,
    success: colors.positiveDefault,
    danger: colors.dangerDefault,
  }[tone];
  const trailing =
    !large && (amount || value) ? (
      <Column alignment="end" spacing={2}>
        {amount ? (
          <NativeAmount color={colors.textPrimary}>{amount}</NativeAmount>
        ) : null}
        {value ? (
          <Text textStyle={{ color: toneColor, fontSize: sized(13) }}>
            {value}
          </Text>
        ) : null}
      </Column>
    ) : undefined;
  return (
    <ListItem
      onPress={onPress}
      // Styled here: the library's own secondary colour comes out as the
      // headline's on iOS, leaving the two lines looking the same.
      supportingText={
        supporting ? (
          <Text
            textStyle={{ color: colors.textSecondary, fontSize: sized(15) }}
          >
            {supporting}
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
