//! `screen.receipt-recorded` — post-receipt confirmation ("recorded, not
//! sent" state, native): the settlement read back from `get_settlement` —
//! declared vs allocated vs residual, each APPLY leg. "Match bank transfer"
//! routes to the banking lane (lane D — placeholder link).

import React from "react";
import { Pressable, StyleSheet, View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import {
  Button,
  DataCard,
  ErrorState,
  NText,
  Surface,
  useTheme,
} from "@finops/ui-native";

import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";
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

  if (detailQuery.isLoading) {
    return (
      <ScreenShell title="Receipt recorded">
        <LaneLoading />
      </ScreenShell>
    );
  }
  const detail = detailQuery.data;
  if (detailQuery.isError || !detail) {
    return (
      <ScreenShell title="Receipt recorded">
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
    <ScreenShell title={`Receipt ${settlement.source_ref} recorded`}>
      <StatusPill label="Recorded" tone="success" />
      <NText variant="small" color={colors.textSecondary}>
        {`${shortDate(settlement.accounting_date)} · ${partyName(contactsQuery.data, settlement.party_id)}`}
      </NText>

      <DataCard title="Settlement">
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
        <DataCard title="Applied to">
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

      <Button
        icon="check"
        block
        onPress={() => router.push("/money/incoming" as never)}
      >
        Done
      </Button>
      <Button
        variant="secondary"
        icon="receipt"
        block
        onPress={() => router.push("/money/receipts/new" as never)}
      >
        Record another
      </Button>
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
  note: { borderRadius: 10, padding: 12 },
});
