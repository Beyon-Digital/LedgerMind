import React from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import {
  Button,
  Card,
  EmptyState,
  NIcon,
  Skeleton,
  MoneyText,
  NText,
  Notice,
  useTheme,
} from "@finops/ui-native";

import { rollupJournalLines, scaledMoney } from "@finops/api-client";

import { accountingApi, type Overview } from "../../lib/api";
import { usePrimaryBook } from "../../lib/finance";
import { listOpenItems as listPayableOpenItems } from "../../lib/payments";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { listOpenItems as listReceivableOpenItems } from "./api";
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
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  // overview's *_count fields count ledger ACCOUNTS, not open items — the
  // real open counts come from the open-items reads.
  const openReceivables = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "open-receivable-count"],
    queryFn: ({ signal }) =>
      listReceivableOpenItems({ lifecycle: "OPEN" }, { signal }),
    staleTime: stale.feed,
  });
  const openPayables = useQuery({
    queryKey: [
      ...workspaceKeys.tenant(tenant),
      "open-payable-count",
      bookId ?? "none",
    ],
    enabled: bookId != null,
    queryFn: ({ signal }) =>
      listPayableOpenItems({ lifecycle: "OPEN", bookId }, { signal }),
    staleTime: stale.feed,
  });
  const data = overview.data;
  const activity = rollupJournalLines(data?.activity ?? []);
  // lifecycle OPEN includes fully-settled items — count what still owes.
  const receivableCount = (openReceivables.data ?? []).filter(
    (i) => scaledMoney(i.open_amount) !== 0n,
  ).length;
  const payableCount = (openPayables.data?.items ?? []).filter(
    (i) => scaledMoney(i.open_amount) !== 0n,
  ).length;

  return (
    <ScreenShell title="Money">
      {overview.error ? (
        <Notice tone="danger">{queryError(overview.error)}</Notice>
      ) : null}
      <Card>
        <View
          style={{
            flexDirection: "row",
            gap: 8,
            alignItems: "center",
            marginBottom: 8,
          }}
        >
          <NIcon name="bank" size={20} color={colors.accentStrong} />
          <NText variant="small" color={colors.textSecondary}>
            Cash
          </NText>
        </View>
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
            {receivableCount} open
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
            {payableCount} open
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
        {overview.isPending ? (
          <Skeleton height={60} />
        ) : activity.length === 0 && !overview.error ? (
          <EmptyState
            illustration="banking"
            title="Your money story starts here"
            body="Posted activity appears here with its source. Add your first invoice or document to begin."
            action={
              <Button
                variant="secondary"
                onPress={() => router.push("/money/documents/new" as never)}
              >
                Add a document
              </Button>
            }
          />
        ) : (
          <View style={{ gap: 10 }}>
            {activity.slice(0, 5).map((a) => (
              <View
                key={a.journal_entry_id}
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
                <MoneyText amount={a.amount} variant="label" />
              </View>
            ))}
          </View>
        )}
      </Card>
    </ScreenShell>
  );
}
