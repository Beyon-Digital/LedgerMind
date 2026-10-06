import React, { useState } from "react";
import { StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  CardShell,
  DataCard,
  ListRow,
  MetricCard,
  NIcon,
  NText,
  useTheme,
} from "@finops/ui-native";

import { accountingApi } from "../../lib/api";
import { listBookAccounts, usePrimaryBook } from "../../lib/finance";
import { pickDocument, uploadDocument } from "../../lib/documents";
import { listCashAccounts } from "../../lib/payments";
import { activeTenantId } from "../../lib/workspace";
import { invalidateMediaWrites, stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";

export function BankingScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const queryClient = useQueryClient();
  const tenant = useActiveTenant();
  const [notice, setNotice] = useState("");
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const accounts = useQuery({
    queryKey: workspaceKeys.accounts(tenant, bookId ?? "none"),
    staleTime: stale.accounts,
    enabled: bookId != null,
    queryFn: ({ signal }) => listBookAccounts(bookId as string, { signal }),
  });
  // Canonical cash-account source — the same treasury read Treasury and
  // payments use — enriched with the GL account for name/number/balance.
  const cashAccounts = useQuery({
    queryKey: workspaceKeys.cashAccounts(tenant, bookId),
    staleTime: stale.accounts,
    enabled: bookId != null,
    queryFn: ({ signal }) => listCashAccounts(bookId, { signal }),
  });
  const stats = useQuery({
    queryKey: workspaceKeys.mediaStats(tenant),
    staleTime: stale.media,
    queryFn: ({ signal }) => accountingApi.mediaStats({ signal }),
  });
  const importMutation = useMutation({
    mutationFn: async () => {
      const picked = await pickDocument();
      if (!picked) return null;
      return uploadDocument(picked);
    },
    onSuccess: () =>
      invalidateMediaWrites(queryClient, activeTenantId() ?? "default"),
  });
  const upload = async () => {
    setNotice("");
    try {
      const result = await importMutation.mutateAsync();
      if (result)
        setNotice(`${result.original_filename ?? "File"} is in the vault.`);
    } catch (reason) {
      setNotice(reason instanceof Error ? reason.message : "Upload failed.");
    }
  };

  const loading =
    book.isLoading ||
    accounts.isLoading ||
    cashAccounts.isLoading ||
    stats.isLoading;
  const error =
    (book.error && queryError(book.error)) ||
    (accounts.error && queryError(accounts.error)) ||
    (cashAccounts.error && queryError(cashAccounts.error)) ||
    (stats.error && queryError(stats.error)) ||
    "";
  const accountsById = new Map(
    (accounts.data ?? []).map((account) => [account.id, account]),
  );
  const cash = (cashAccounts.data ?? []).map((row) => ({
    row,
    account: accountsById.get(row.account_id),
  }));

  return (
    <ScreenShell title="Banking">
      <View style={styles.metricGrid}>
        <MetricCard
          label="Cash accounts"
          value={cashAccounts.data ? String(cash.length) : "—"}
          footer="In the ledger"
          loading={loading}
          style={styles.metric}
        />
        <MetricCard
          label="Documents in vault"
          value={stats.data ? String(stats.data.total_objects) : "—"}
          footer="Uploaded files"
          loading={loading}
          style={styles.metric}
        />
        <MetricCard
          label="Last imported"
          value={
            stats.data?.latest_created_at
              ? shortDate(stats.data.latest_created_at)
              : "—"
          }
          footer="Media vault"
          loading={loading}
          style={styles.metric}
        />
      </View>
      <DataCard
        title="Cash & bank accounts"
        loading={loading}
        error={error ? { message: error } : null}
        onRetry={() => {
          void accounts.refetch();
          void cashAccounts.refetch();
          void stats.refetch();
        }}
        empty={{
          title: "No cash accounts yet",
          body: "Treasury setup registers a ledger account as a cash account — payments can only draw on registered accounts.",
        }}
      >
        {cash.map(({ row, account }) => (
          <ListRow
            key={row.cash_account_id}
            icon="bank"
            title={account?.account_name ?? row.cash_key}
            subtitle={`${account?.account_number ?? row.cash_key} · ${row.role}`}
            status={{
              label: row.status,
              tone: row.status === "ACTIVE" ? "success" : "neutral",
            }}
            amount={account?.balance}
            onPress={
              account
                ? () =>
                    router.push(
                      `/accounting/accounts/${account.account_number}` as never,
                    )
                : undefined
            }
          />
        ))}
      </DataCard>
      <CardShell
        title="Bring in a statement"
        subtitle="Statements are stored in the document vault, ready for matching."
      >
        <View style={{ alignItems: "center", gap: 10, paddingVertical: 14 }}>
          <NIcon name="upload" size={26} color={colors.accentStrong} />
          <Button
            variant="secondary"
            onPress={() => void upload()}
            loading={importMutation.isPending}
          >
            Choose a file
          </Button>
          {notice ? (
            <NText
              variant="small"
              color={colors.textSecondary}
              style={{ textAlign: "center" }}
            >
              {notice}
            </NText>
          ) : null}
        </View>
      </CardShell>
      <DataCard
        title="Transaction inbox"
        subtitle="Open a matching session to reconcile a statement window."
        empty={{
          title: "No open session",
          body: "Imported bank lines appear in a matching session once a statement is parsed.",
        }}
      >
        <Button
          variant="secondary"
          icon="bank"
          onPress={() => router.push("/banking/session" as never)}
        >
          Start a matching session
        </Button>
      </DataCard>
    </ScreenShell>
  );
}

const styles = StyleSheet.create({
  metricGrid: { flexDirection: "row", flexWrap: "wrap", gap: 10 },
  metric: { flexBasis: "47%", flexGrow: 1 },
});
