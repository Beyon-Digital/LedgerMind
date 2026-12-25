//! Banking, Accounts (requirement 4.1): each bank account's book balance and how
//! many lines await review. To review, Reconcile and importing a statement are
//! the page's actions.

import React, { useState } from "react";
import { useRouter } from "expo-router";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { formatAmount } from "@finops/api-client";
import { DataCard, ListRow, Notice } from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import { useDocumentSource } from "../../components/document-source";
import { uploadDocument } from "../../lib/documents";
import { useCan } from "../../lib/items";
import { invalidateMediaWrites } from "../../lib/query";
import { useBankSummaries } from "../../lib/standard-hooks";
import { formatFromName, handStatement } from "../../lib/statement-file";
import { queryError } from "../../lib/ui-hooks";
import { activeTenantId } from "../../lib/workspace";
import { OpenAccountSheet } from "./OpenAccountSheet";

export function BankingScreen(): React.JSX.Element {
  const router = useRouter();
  const queryClient = useQueryClient();
  const accounts = useBankSummaries();
  const can = useCan();
  const [opening, setOpening] = useState(false);
  const source = useDocumentSource("Import statement");
  const statement = useMutation({
    mutationFn: async () => {
      const picked = await source.choose();
      if (!picked) return null;
      // A bank's own file is read here; a photo or a PDF goes to Documents.
      if (formatFromName(picked.name) !== null) {
        handStatement(picked);
        router.push("/banking/import" as never);
        return null;
      }
      return uploadDocument(picked);
    },
    onSuccess: () =>
      invalidateMediaWrites(queryClient, activeTenantId() ?? "default"),
  });

  return (
    <ScreenShell
      route="/banking"
      title="Banking"
      headerActions={[
        ...(can("banking.account.open")
          ? [
              {
                icon: "plus" as const,
                label: "Open a bank account",
                onPress: () => setOpening(true),
              },
            ]
          : []),
        {
          icon: "upload",
          label: "Import statement",
          onPress: () => statement.mutate(),
        },
        {
          icon: "link",
          label: "Reconcile",
          onPress: () => router.push("/banking/session" as never),
        },
        {
          icon: "filter",
          label: "To review",
          onPress: () => router.push("/banking/review" as never),
        },
      ]}
    >
      {statement.error ? (
        <Notice tone="danger">{queryError(statement.error)}</Notice>
      ) : statement.data ? (
        <Notice tone="positive">
          {`${statement.data.original_filename ?? "File"} is in Documents.`}
        </Notice>
      ) : null}
      <DataCard
        icon="bank"
        title="Accounts"
        loading={accounts.isLoading}
        error={accounts.error ? { message: queryError(accounts.error) } : null}
        onRetry={() => void accounts.refetch()}
        empty={{ title: "No bank accounts yet" }}
      >
        {(accounts.data ?? []).map((account) => (
          <ListRow
            key={account.bank_account_id}
            icon="bank"
            title={account.display_name}
            subtitle={
              account.to_review_count > 0
                ? `${account.to_review_count} to review`
                : "Nothing to review"
            }
            status={
              account.status === "ACTIVE"
                ? undefined
                : { label: account.status.toLowerCase(), tone: "neutral" }
            }
            amount={formatAmount(account.book_balance, account.currency)}
            onPress={() =>
              router.push(
                `/banking/review?bank_account_id=${account.bank_account_id}` as never,
              )
            }
          />
        ))}
      </DataCard>
      <OpenAccountSheet open={opening} onClose={() => setOpening(false)} />
      {source.sheet}
    </ScreenShell>
  );
}
