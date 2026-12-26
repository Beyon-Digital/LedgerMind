//! What the Items and Contacts screens share: the states around a native list
//! and an inline error line.

import React from "react";
import { RefreshControl, ScrollView, StyleSheet, View } from "react-native";
import {
  EmptyState,
  ErrorState,
  FormField,
  NativeHost,
  NativeList,
  NText,
  RowSkeleton,
  TextField,
  useTheme,
  type NTextFieldProps,
} from "@finops/ui-native";
import type { IconName } from "@finops/icons";

import { queryError } from "../../lib/ui-hooks";

export function Loading(): React.JSX.Element {
  return (
    <View accessibilityLabel="Loading" style={styles.padded}>
      <RowSkeleton />
      <RowSkeleton />
      <RowSkeleton />
    </View>
  );
}

/** A native list with its loading, error, empty and refresh states. The
 * children are native rows; the states are drawn outside the host. */
export function ListBody({
  loading,
  error,
  errorTitle,
  onRefresh,
  empty,
  bare = false,
  children,
}: {
  loading: boolean;
  error: unknown;
  errorTitle: string;
  onRefresh: () => Promise<unknown>;
  /** Set when there is nothing to list. */
  empty?: { icon: IconName; title: string; action?: React.ReactNode } | null;
  /** The children bring their own list, for example `RecordRows`. */
  bare?: boolean;
  children: React.ReactNode;
}): React.JSX.Element {
  const refresh = async () => {
    await onRefresh();
  };
  if (loading) return <Loading />;
  if (error) {
    return (
      <ErrorState
        title={errorTitle}
        body={queryError(error)}
        onRetry={() => void refresh()}
      />
    );
  }
  if (empty) {
    return (
      <ScrollView
        refreshControl={
          <RefreshControl refreshing={false} onRefresh={() => void refresh()} />
        }
      >
        <EmptyState {...empty} />
      </ScrollView>
    );
  }
  if (bare) return <>{children}</>;
  return (
    <NativeHost>
      <NativeList onRefresh={refresh}>{children}</NativeList>
    </NativeHost>
  );
}

/** A labelled text field whose problem shows under it. */
export function Field({
  label,
  hint,
  error,
  ...props
}: NTextFieldProps & {
  label: string;
  hint?: string;
  error?: string | null;
}): React.JSX.Element {
  return (
    <FormField label={label} hint={hint}>
      <TextField accessibilityLabel={label} invalid={!!error} {...props} />
      <InlineError message={error} />
    </FormField>
  );
}

export function InlineError({
  message,
}: {
  message: string | null | undefined;
}): React.JSX.Element | null {
  const { colors } = useTheme();
  if (!message) return null;
  return (
    <NText
      accessibilityRole="alert"
      variant="small"
      color={colors.dangerDefault}
      style={styles.error}
    >
      {message}
    </NText>
  );
}

export const styles = StyleSheet.create({
  padded: { paddingHorizontal: 16, gap: 10 },
  error: { marginBottom: 8 },
});
