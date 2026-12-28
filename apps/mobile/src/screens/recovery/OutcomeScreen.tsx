//! "Checking the outcome": a command whose answer was lost. The receipt is read
//! by (operation, idempotency key) until the recorded outcome is definitive,
//! then shown as recorded. The command is never sent again from here.

import React from "react";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import {
  Button,
  EmptyState,
  NText,
  IconChip,
  useTheme,
} from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import { workspaceKeys } from "../../lib/query";
import { backRoute, readReceipt } from "../../lib/settings";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";

const TERMINAL = new Set(["SUCCEEDED", "FAILED", "DENIED"]);

export function OutcomeScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const tenant = useActiveTenant();
  const { op, key, back } = useLocalSearchParams<{
    op?: string;
    key?: string;
    back?: string;
  }>();
  const read = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "command-receipt", op, key],
    enabled: !!op && !!key,
    queryFn: ({ signal }) => readReceipt(op!, key!, { signal }),
    refetchInterval: (query) =>
      TERMINAL.has(query.state.data?.state ?? "") ? false : 3000,
  });
  const state = read.data?.state ?? "";
  const failed = state === "FAILED" || state === "DENIED";
  const leave = (
    <Button
      variant="secondary"
      onPress={() => router.replace(backRoute(back) as never)}
    >
      Back
    </Button>
  );

  return (
    <ScreenShell route="/recovery/unknown" title="Checking the outcome">
      {!op || !key ? (
        <EmptyState icon="warning" title="Nothing to check" action={leave} />
      ) : state === "SUCCEEDED" ? (
        <EmptyState
          icon="check"
          title="The action is recorded"
          action={leave}
        />
      ) : failed ? (
        <EmptyState
          icon="warning"
          title={
            state === "DENIED"
              ? "The action was not allowed"
              : "The action did not complete"
          }
          body={
            read.data?.error_reason ??
            read.data?.error_code ??
            "The recorded result says the command did not take effect."
          }
          action={leave}
        />
      ) : read.isError ? (
        <EmptyState
          icon="warning"
          title="Couldn't read the receipt"
          body={`${queryError(read.error)}. The action was not repeated.`}
          action={
            <View style={{ gap: 8 }}>
              <Button onPress={() => void read.refetch()}>Try again</Button>
              {leave}
            </View>
          }
        />
      ) : (
        <View style={{ gap: 12, alignItems: "center", paddingVertical: 32 }}>
          <IconChip icon="clock" size="xl" tone="muted" />
          <NText variant="heading" color={colors.textPrimary}>
            Still checking
          </NText>
          <NText variant="small" color={colors.textSecondary}>
            {op}
          </NText>
          <NText variant="caption" color={colors.textTertiary} selectable>
            {`Idempotency key: ${key}`}
          </NText>
          {leave}
        </View>
      )}
    </ScreenShell>
  );
}
