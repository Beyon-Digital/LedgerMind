import React from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import {
  Button,
  Card,
  MoneyText,
  NText,
  Notice,
  useTheme,
} from "@finops/ui-native";

import { accountingApi, type Overview } from "../../lib/api";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";
import { ComingUp } from "./ComingUp";
import { DoneForYou } from "./DoneForYou";
import { NeedsYou } from "./NeedsYou";

/** Home — "what money is visible, what needs me, what did Copilot do, what is
 * coming?" One prominent money summary first (phone scale), then quick actions
 * and the three lists of the AI-first surface: Needs you, Done for you and
 * Coming up (requirement 9.2). Amounts are Monetary_Strings verbatim. */
export function HomeScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const tenant = useActiveTenant();
  const overview = useQuery<Overview>({
    queryKey: workspaceKeys.overview(tenant),
    queryFn: ({ signal }) => accountingApi.overview({ signal }),
    staleTime: stale.overview,
  });

  const data = overview.data;

  return (
    <ScreenShell title="Home">
      <Card>
        <NText variant="small" color={colors.textSecondary}>
          Money you can see
        </NText>
        <MoneyText
          amount={data?.total_assets ?? "—"}
          variant="money"
          style={{ marginTop: 4 }}
        />
        <NText
          variant="small"
          color={colors.textTertiary}
          style={{ marginTop: 2 }}
        >
          Total assets across the active book
        </NText>
        <View style={{ flexDirection: "row", gap: 24, marginTop: 14 }}>
          <View>
            <NText variant="small" color={colors.textSecondary}>
              Coming in
            </NText>
            <MoneyText amount={data?.receivables ?? "—"} variant="label" />
          </View>
          <View>
            <NText variant="small" color={colors.textSecondary}>
              Going out
            </NText>
            <MoneyText amount={data?.payables ?? "—"} variant="label" />
          </View>
        </View>
      </Card>
      {overview.error ? (
        <Notice tone="danger">{queryError(overview.error)}</Notice>
      ) : null}

      <View style={{ gap: 10 }}>
        <Button
          variant="primary"
          icon="receipt"
          size="lg"
          onPress={() => router.push("/money/invoices/new" as never)}
        >
          Create an invoice
        </Button>
        <Button
          variant="secondary"
          size="lg"
          icon="money"
          onPress={() => router.push("/money/receipts/new" as never)}
        >
          Record money received
        </Button>
        <Button
          variant="secondary"
          size="lg"
          icon="upload"
          onPress={() => router.push("/money/documents/new" as never)}
        >
          Add a document
        </Button>
      </View>

      <NeedsYou />
      <DoneForYou />
      <ComingUp />
    </ScreenShell>
  );
}
