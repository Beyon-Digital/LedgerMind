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
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";

/** Money — separates cash, receivables and payables; entry actions
 * distinguish "record money already received" from "prepare a payment". */
export function MoneyScreen(): React.JSX.Element {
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
    <ScreenShell title="Money">
      {overview.error ? (
        <Notice tone="danger">{queryError(overview.error)}</Notice>
      ) : null}
      <Card>
        <NText variant="small" color={colors.textSecondary}>
          Cash
        </NText>
        <MoneyText
          amount={data?.total_assets ?? "—"}
          variant="money"
          style={{ marginTop: 4 }}
        />
        <Button
          variant="ghost"
          size="sm"
          onPress={() => router.push("/banking" as never)}
          style={{ alignSelf: "flex-start", marginTop: 8 }}
        >
          Bank activity →
        </Button>
      </Card>
      <View style={{ flexDirection: "row", gap: 10 }}>
        <Card style={{ flex: 1 }}>
          <NText variant="small" color={colors.textSecondary}>
            Customers owe you
          </NText>
          <MoneyText
            amount={data?.receivables ?? "—"}
            variant="heading"
            style={{ marginTop: 4 }}
          />
          <NText variant="small" color={colors.textTertiary}>
            {data?.receivable_count ?? 0} open
          </NText>
          <Button
            variant="ghost"
            size="sm"
            onPress={() => router.push("/money/incoming" as never)}
            style={{ alignSelf: "flex-start", marginTop: 8 }}
          >
            Coming in →
          </Button>
        </Card>
        <Card style={{ flex: 1 }}>
          <NText variant="small" color={colors.textSecondary}>
            You owe suppliers
          </NText>
          <MoneyText
            amount={data?.payables ?? "—"}
            variant="heading"
            style={{ marginTop: 4 }}
          />
          <NText variant="small" color={colors.textTertiary}>
            {data?.payable_count ?? 0} open
          </NText>
          <Button
            variant="ghost"
            size="sm"
            onPress={() => router.push("/money/bills" as never)}
            style={{ alignSelf: "flex-start", marginTop: 8 }}
          >
            Going out →
          </Button>
        </Card>
      </View>

      <Card>
        <NText variant="heading" color={colors.textPrimary}>
          What do you want to do?
        </NText>
        <View style={{ gap: 10, marginTop: 12 }}>
          <Button
            variant="secondary"
            size="lg"
            onPress={() => router.push("/money/receipts/new" as never)}
          >
            Record money received
          </Button>
          <Button
            variant="secondary"
            size="lg"
            onPress={() => router.push("/payments/prepare" as never)}
          >
            Prepare a payment
          </Button>
          <Button
            variant="secondary"
            size="lg"
            onPress={() => router.push("/payments" as never)}
          >
            Review payments
          </Button>
          <Button
            variant="secondary"
            size="lg"
            onPress={() => router.push("/money/documents/new" as never)}
          >
            Add a document
          </Button>
        </View>
      </Card>

      <NText variant="heading" color={colors.textPrimary}>
        Recent activity
      </NText>
      <Card>
        {(data?.activity ?? []).length === 0 ? (
          <NText variant="body" color={colors.textSecondary}>
            No posted activity yet.
          </NText>
        ) : (
          <View style={{ gap: 10 }}>
            {data!.activity.slice(0, 5).map((a) => (
              <View
                key={a.id}
                style={{
                  flexDirection: "row",
                  gap: 10,
                  alignItems: "baseline",
                }}
              >
                <NText
                  variant="small"
                  color={colors.textTertiary}
                  style={{ width: 78 }}
                >
                  {shortDate(a.posted_at)}
                </NText>
                <NText
                  variant="label"
                  color={colors.textPrimary}
                  style={{ flex: 1 }}
                  numberOfLines={1}
                >
                  {a.description}
                </NText>
                <MoneyText
                  amount={
                    a.debit_amount !== "0.0000"
                      ? a.debit_amount
                      : a.credit_amount
                  }
                  variant="label"
                />
              </View>
            ))}
          </View>
        )}
      </Card>
    </ScreenShell>
  );
}
