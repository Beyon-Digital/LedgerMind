//! Pieces the purchases screens share: a labelled field with its error, a
//! one-line confirmation, and the loading rows.

import React from "react";
import { Alert, View } from "react-native";
import { FormField, NText, RowSkeleton, useTheme } from "@finops/ui-native";

export function Field({
  label,
  error,
  disabled = false,
  children,
}: {
  label: string;
  error?: string | null;
  /** The field is saved: it stays readable and takes no touches. */
  disabled?: boolean;
  children: React.ReactNode;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <FormField label={label}>
      <View
        pointerEvents={disabled ? "none" : "auto"}
        style={disabled ? { opacity: 0.5 } : undefined}
      >
        {children}
      </View>
      {error ? (
        <NText
          variant="small"
          color={colors.dangerDefault}
          accessibilityRole="alert"
          style={{ marginTop: 4 }}
        >
          {error}
        </NText>
      ) : null}
    </FormField>
  );
}

/** The platform's own confirmation, one line, before money moves or something
 * cannot be undone. */
export function confirm(
  title: string,
  action: string,
  onConfirm: () => void,
  message?: string,
): void {
  Alert.alert(title, message, [
    { text: "Not now", style: "cancel" },
    { text: action, onPress: onConfirm },
  ]);
}

export function Loading(): React.JSX.Element {
  return (
    <View style={{ paddingHorizontal: 16 }}>
      <RowSkeleton />
      <RowSkeleton />
      <RowSkeleton />
    </View>
  );
}
