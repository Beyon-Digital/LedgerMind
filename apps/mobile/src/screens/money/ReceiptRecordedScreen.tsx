//! `screen.receipt-recorded` — post-receipt confirmation ("recorded, not
//! sent" state, native): the settlement read back from `get_settlement` —
//! declared vs allocated vs residual, each APPLY leg. "Match bank transfer"
//! routes to the banking lane (lane D — placeholder link).

import React, { useState } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  CompletionHero,
  DataCard,
  ErrorState,
  NText,
  Surface,
  useTheme,
} from "@finops/ui-native";
import { radius } from "@finops/design-tokens";

import {
  CommandSheet,
  ReasonAndDate,
  today,
} from "../../components/command-sheet";
import { paymentOfSettlement, reversePayment } from "../../lib/changes";
import { useCan } from "../../lib/items";
import { invalidateMoneyInWrites, stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";
import { useSalesCommand } from "../sales/parts";
import { getSettlementDetail, listCommercialContacts } from "./api";
import { isZeroMoney } from "./model";
import {
  Fact,
  LaneLoading,
  LaneNotice,
  Money,
  partyName,
  StatusPill,
} from "./shared";

export function ReceiptRecordedScreen(): React.JSX.Element {
  const params = useLocalSearchParams<{ settlementId: string }>();
  const settlementId = params.settlementId ?? "";
  const router = useRouter();
  const tenant = useActiveTenant();
  const { colors } = useTheme();

  const detailQuery = useQuery({
    queryKey: workspaceKeys.moneySettlement(settlementId, tenant),
    staleTime: stale.feed,
    queryFn: ({ signal }) => getSettlementDetail(settlementId, { signal }),
  });
  const contactsQuery = useQuery({
    queryKey: workspaceKeys.moneyCustomers(tenant),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listCommercialContacts("CUSTOMER", { signal }),
  });

  const queryClient = useQueryClient();
  const can = useCan();
  const [reversing, setReversing] = useState(false);
  const [reason, setReason] = useState("");
  const [date, setDate] = useState(() => today());
  const payment = useQuery({
    queryKey: [
      ...workspaceKeys.moneySettlement(settlementId, tenant),
      "payment",
    ],
    staleTime: stale.feed,
    enabled: can("corrections.payment.reverse"),
    queryFn: ({ signal }) => paymentOfSettlement(settlementId, { signal }),
  });
  const reverse = useSalesCommand({
    prefix: "receipt-reverse",
    run: (key) =>
      reversePayment(
        payment.data!,
        { reason: reason.trim() || null, accounting_date: date },
        key,
      ),
    fallback: "The payment was not reversed.",
    success: "Payment reversed",
    onDone: () => {
      setReversing(false);
      return Promise.all([
        payment.refetch(),
        invalidateMoneyInWrites(queryClient, tenant),
      ]);
    },
  });
  const reversed = payment.data?.lifecycle === "REVERSED";

  if (detailQuery.isLoading) {
    return (
      <ScreenShell route="/money/incoming" title="Receipt recorded">
        <LaneLoading />
      </ScreenShell>
    );
  }
  const detail = detailQuery.data;
  if (detailQuery.isError || !detail) {
    return (
      <ScreenShell route="/money/incoming" title="Receipt recorded">
        <ErrorState
          title="Couldn't confirm the receipt"
          body={
            detailQuery.error
              ? queryError(detailQuery.error)
              : "The settlement doesn't exist."
          }
          onRetry={() => void detailQuery.refetch()}
        />
      </ScreenShell>
    );
  }

  const { settlement, allocations } = detail;
  const applied = allocations.filter((a) => a.kind === "APPLY");

  return (
    <ScreenShell
      route="/money/incoming"
      title={`Receipt ${settlement.source_ref} recorded`}
    >
      <CompletionHero
        title="Receipt recorded"
        detail={`${shortDate(settlement.accounting_date)} · ${partyName(contactsQuery.data, settlement.party_id)}`}
        primaryAction={
          <Button block onPress={() => router.push("/money/incoming" as never)}>
            Done
          </Button>
        }
        secondaryAction={
          <Button
            variant="secondary"
            icon="receipt"
            block
            onPress={() => router.push("/money/receipts/new" as never)}
          >
            Record another
          </Button>
        }
      >
        <StatusPill
          label={reversed ? "Reversed" : "Recorded"}
          tone={reversed ? "neutral" : "success"}
        />
      </CompletionHero>

      <DataCard icon="money-in" title="Settlement">
        <View style={styles.facts}>
          <Fact label="Reference">{settlement.source_ref}</Fact>
          <Fact label="Received">
            <Money
              amount={settlement.declared_total}
              currency={settlement.currency}
              variant="heading"
            />
          </Fact>
          <Fact label="Applied to invoices">
            <Money
              amount={settlement.allocated_total}
              currency={settlement.currency}
            />
          </Fact>
          {!isZeroMoney(settlement.residual) ? (
            <Fact label="Unapplied">
              <Money
                amount={settlement.residual}
                currency={settlement.currency}
              />
            </Fact>
          ) : null}
        </View>
      </DataCard>

      {applied.length ? (
        <DataCard icon="link" title="Applied to">
          {applied.map((a) => (
            <View key={a.allocation_id} style={styles.allocRow}>
              <NText variant="small" color={colors.textSecondary}>
                Invoice allocation · {shortDate(a.accounting_date)}
              </NText>
              <Money amount={a.amount} currency={a.currency} />
            </View>
          ))}
        </DataCard>
      ) : null}

      <Surface
        style={[styles.note, { backgroundColor: colors.surfaceSecondary }]}
      >
        <NText variant="small" color={colors.textSecondary}>
          The receipt is booked and applied — nothing is sent to the customer,
          and the bank feed match happens separately in Banking.
        </NText>
      </Surface>

      <LaneNotice>Bank matching lives in the Banking workspace.</LaneNotice>
      <Pressable
        accessibilityRole="link"
        onPress={() => router.push("/banking" as never)}
        style={{ alignSelf: "flex-start" }}
      >
        <NText variant="smallMedium" color={colors.accentStrong}>
          Open Banking to match this transfer
        </NText>
      </Pressable>
      {payment.data && !reversed ? (
        <Button
          variant="ghost"
          style={{ alignSelf: "center" }}
          onPress={() => setReversing(true)}
        >
          Reverse this payment
        </Button>
      ) : null}
      <CommandSheet
        open={reversing}
        title={`Reverse payment ${settlement.source_ref}`}
        detail="What it paid becomes owed again."
        confirm="Reverse payment"
        destructive
        command={reverse}
        onClose={() => setReversing(false)}
      >
        {(locked) => (
          <ReasonAndDate
            reason={reason}
            onReason={setReason}
            date={date}
            onDate={setDate}
            locked={locked}
            optionalReason
          />
        )}
      </CommandSheet>
    </ScreenShell>
  );
}

const styles = StyleSheet.create({
  facts: { flexDirection: "row", flexWrap: "wrap" },
  allocRow: {
    flexDirection: "row",
    justifyContent: "space-between",
    alignItems: "center",
    paddingVertical: 8,
  },
  note: { borderRadius: radius.card, padding: 12 },
});
