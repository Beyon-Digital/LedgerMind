//! Payments the bank was told to make and nobody has recorded yet, under Needs
//! you. One is recorded by naming the statement line that shows it, which posts
//! the payment, so the person sees both before saying yes.

import React, { useState } from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import {
  useInfiniteQuery,
  useQueryClient,
  type InfiniteData,
} from "@tanstack/react-query";
import {
  formatAmount,
  paymentRuns,
  type WaitingBankLine,
  type WaitingPayment,
  type WaitingPaymentsPage,
} from "@finops/api-client";
import {
  Beside,
  Button,
  Card,
  Choice,
  IconChip,
  MoneyText,
  NText,
  PaginationLoadMore,
  SectionTitle,
  useTheme,
} from "@finops/ui-native";

import { CommandSheet } from "../../components/command-sheet";
import { useCan } from "../../lib/items";
import { confirmPayment, paymentRefusal } from "../../lib/payment-confirm";
import { invalidateLedgerWrites, workspaceKeys } from "../../lib/query";
import { shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { useSalesCommand } from "../sales/parts";

const PAGE_SIZE = 20;

export interface WaitingState {
  items: WaitingPayment[];
  loading: boolean;
  more: boolean;
  loadingMore: boolean;
  loadMore: () => void;
}

/** Read again on every visit, and empty while it is read or when it cannot be:
 * a list of work never waits on this. */
export function useWaitingPayments(): WaitingState {
  const tenant = useActiveTenant();
  const waiting = useInfiniteQuery<
    WaitingPaymentsPage,
    Error,
    InfiniteData<WaitingPaymentsPage>,
    readonly unknown[],
    string
  >({
    queryKey: [...workspaceKeys.banking(tenant), "waiting-payments"],
    staleTime: 0,
    retry: false,
    initialPageParam: "",
    queryFn: ({ pageParam, signal }) =>
      paymentRuns.waiting(
        { cursor: pageParam || undefined, limit: PAGE_SIZE },
        { signal },
      ),
    getNextPageParam: (page) => page.next_cursor ?? undefined,
  });
  return {
    items: waiting.data?.pages.flatMap((page) => page.items) ?? [],
    loading: waiting.isLoading,
    more: waiting.hasNextPage,
    loadingMore: waiting.isFetchingNextPage,
    loadMore: () => void waiting.fetchNextPage(),
  };
}

const lineName = (line: WaitingBankLine): string =>
  line.description ?? line.payee ?? line.reference ?? "Statement line";

function RecordSheet({
  payment,
  onClose,
}: {
  payment: WaitingPayment;
  onClose: () => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const lines = payment.bank_lines ?? [];
  // Chosen for the person only when the line itself names the payment, or when
  // there is nothing else it could be.
  const [chosen, setChosen] = useState(() => {
    const named = lines.filter((line) => line.by_reference);
    return named.length === 1
      ? named[0]!.bank_line_id
      : lines.length === 1
        ? lines[0]!.bank_line_id
        : "";
  });
  const command = useSalesCommand({
    prefix: "payment-run-confirm",
    run: (key) =>
      confirmPayment(
        {
          bank_line_id: chosen,
          book_id: payment.book_id,
          payment_run_line_id: payment.payment_run_line_id,
        },
        key,
      ),
    fallback: "The payment was not recorded.",
    words: paymentRefusal,
    success: "Payment recorded",
    onDone: async () => {
      onClose();
      await Promise.all([
        client.invalidateQueries({ queryKey: workspaceKeys.banking(tenant) }),
        client.invalidateQueries({
          queryKey: [...workspaceKeys.tenant(tenant), "money-out"],
        }),
        invalidateLedgerWrites(client, tenant),
      ]);
    },
  });
  return (
    <CommandSheet
      open
      title={`Record the payment to ${payment.party_name}?`}
      detail={`${formatAmount(payment.amount, payment.currency)} from ${payment.bank_account_name}`}
      confirm="Record"
      command={command}
      ready={chosen !== ""}
      onClose={onClose}
    >
      {(locked) => (
        <View style={{ gap: 6 }}>
          {lines.map((line) => (
            <Choice
              key={line.bank_line_id}
              title={lineName(line)}
              subtitle={[
                shortDate(line.booking_date),
                line.by_reference ? "Names this payment" : null,
              ]
                .filter(Boolean)
                .join(" · ")}
              selected={chosen === line.bank_line_id}
              onPress={locked ? undefined : () => setChosen(line.bank_line_id)}
            />
          ))}
        </View>
      )}
    </CommandSheet>
  );
}

export function WaitingPayments({
  state,
}: {
  state: WaitingState;
}): React.JSX.Element | null {
  const { colors } = useTheme();
  const router = useRouter();
  const can = useCan();
  const [recording, setRecording] = useState<WaitingPayment | null>(null);
  if (state.items.length === 0) return null;
  return (
    <View style={{ gap: 10 }}>
      <SectionTitle icon="payments" title="Payments to record" />
      {state.items.map((payment) => {
        const lines = payment.bank_lines;
        const found = (lines?.length ?? 0) > 0;
        return (
          <Card key={payment.payment_run_line_id}>
            <View style={{ gap: 10 }}>
              <View style={{ flexDirection: "row", gap: 12 }}>
                <IconChip icon="payments" />
                <Beside
                  end={
                    <MoneyText
                      amount={payment.amount}
                      currency={payment.currency}
                      color={colors.textPrimary}
                    />
                  }
                >
                  <NText
                    variant="strong"
                    color={colors.textPrimary}
                    accessibilityRole="header"
                  >
                    {`Record the payment to ${payment.party_name}`}
                  </NText>
                  <NText variant="small" color={colors.textSecondary}>
                    {[
                      `Pay date ${shortDate(payment.pay_date)}`,
                      payment.bank_account_name,
                    ].join(" · ")}
                  </NText>
                  <NText variant="small" color={colors.textTertiary}>
                    {found
                      ? lines!.length === 1
                        ? "On the statement"
                        : `${lines!.length} statement lines could be it`
                      : lines
                        ? "Not on a statement yet"
                        : "Someone with access to bank lines records it"}
                  </NText>
                </Beside>
              </View>
              {found && can("banking.line.categorize") ? (
                <Button
                  variant="secondary"
                  accessibilityLabel={`Record: payment to ${payment.party_name}`}
                  onPress={() => setRecording(payment)}
                >
                  Record
                </Button>
              ) : lines && !found ? (
                <Button
                  variant="secondary"
                  icon="upload"
                  accessibilityLabel={`Import a statement for ${payment.party_name}`}
                  onPress={() => router.push("/banking/import" as never)}
                >
                  Import a statement
                </Button>
              ) : null}
            </View>
          </Card>
        );
      })}
      <PaginationLoadMore
        hasMore={state.more}
        pending={state.loadingMore}
        label="Show more payments"
        onLoadMore={state.loadMore}
      />
      {recording ? (
        <RecordSheet
          key={recording.payment_run_line_id}
          payment={recording}
          onClose={() => setRecording(null)}
        />
      ) : null}
    </View>
  );
}
