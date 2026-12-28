//! Banking (requirement 4.1): what is waiting to be sorted, the way to add a
//! statement, and each account's balance. Every action says what it does.

import React, { useState } from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { formatAmount } from "@finops/api-client";
import {
  Button,
  Card,
  DataCard,
  ListRow,
  NText,
  useTheme,
} from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import { useCan } from "../../lib/items";
import { useBankSummaries } from "../../lib/standard-hooks";
import { queryError } from "../../lib/ui-hooks";
import { OpenAccountSheet } from "./OpenAccountSheet";

export function BankingScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const accounts = useBankSummaries();
  const can = useCan();
  const [opening, setOpening] = useState(false);
  const waiting = (accounts.data ?? []).reduce(
    (sum, account) => sum + account.to_review_count,
    0,
  );
  const add = (
    <Button
      block
      size="lg"
      icon="upload"
      variant={waiting > 0 ? "secondary" : "primary"}
      onPress={() => router.push("/banking/import" as never)}
    >
      Add a bank statement
    </Button>
  );

  return (
    <ScreenShell route="/banking" title="Banking">
      {waiting > 0 ? (
        <Card>
          <View style={{ gap: 14 }}>
            <NText
              variant="title"
              accessibilityRole="header"
              color={colors.textPrimary}
            >
              {waiting === 1
                ? "1 payment to sort"
                : `${waiting} payments to sort`}
            </NText>
            <Button
              block
              size="lg"
              onPress={() => router.push("/banking/review" as never)}
            >
              Sort payments
            </Button>
          </View>
        </Card>
      ) : null}
      {add}
      {accounts.data?.length === 0 ? null : (
        <DataCard
          icon="bank"
          title="Accounts"
          loading={accounts.isLoading}
          error={
            accounts.error ? { message: queryError(accounts.error) } : null
          }
          onRetry={() => void accounts.refetch()}
        >
          {(accounts.data ?? []).map((account) => (
            <ListRow
              key={account.bank_account_id}
              icon="bank"
              title={account.display_name}
              subtitle={
                account.to_review_count > 0
                  ? `${account.to_review_count} to sort`
                  : "All sorted"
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
      )}
      <Card style={{ paddingVertical: 4 }}>
        <ListRow
          icon="link"
          title="Check a statement’s balance"
          subtitle="Reconcile"
          onPress={() => router.push("/banking/session" as never)}
        />
        {can("banking.account.open") ? (
          <ListRow
            icon="plus"
            title="Add a bank account"
            onPress={() => setOpening(true)}
          />
        ) : null}
      </Card>
      <OpenAccountSheet open={opening} onClose={() => setOpening(false)} />
    </ScreenShell>
  );
}
