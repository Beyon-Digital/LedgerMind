//! `screen.invoice-issued` — post-issue confirmation ("issued / delivery
//! queued" state, native): the authoritative number + receivable state, read
//! back from `get_header` + `get_open_item_by_header` (never from the
//! command promise alone).

import React from "react";
import { StyleSheet, View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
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

import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";
import {
  getDocumentHeader,
  getOpenItemByHeader,
  listCommercialContacts,
  listDocumentLines,
} from "./api";
import { documentRef } from "./model";
import {
  Fact,
  LaneLoading,
  LaneNotice,
  Money,
  partyName,
  StatusPill,
} from "./shared";

export function InvoiceIssuedScreen(): React.JSX.Element {
  const params = useLocalSearchParams<{ headerId: string }>();
  const headerId = params.headerId ?? "";
  const router = useRouter();
  const tenant = useActiveTenant();
  const { colors } = useTheme();

  const headerQuery = useQuery({
    queryKey: [...workspaceKeys.moneyDocument(headerId, tenant), "header"],
    staleTime: stale.feed,
    queryFn: ({ signal }) => getDocumentHeader(headerId, { signal }),
  });
  const linesQuery = useQuery({
    queryKey: [...workspaceKeys.moneyDocument(headerId, tenant), "lines"],
    staleTime: stale.feed,
    enabled: headerQuery.data != null,
    queryFn: ({ signal }) => listDocumentLines(headerId, { signal }),
  });
  const itemQuery = useQuery({
    queryKey: [...workspaceKeys.moneyDocument(headerId, tenant), "open-item"],
    staleTime: stale.feed,
    enabled: headerQuery.data?.status === "ISSUED",
    queryFn: ({ signal }) => getOpenItemByHeader(headerId, { signal }),
  });
  const contactsQuery = useQuery({
    queryKey: workspaceKeys.moneyCustomers(tenant),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listCommercialContacts("CUSTOMER", { signal }),
  });

  if (headerQuery.isLoading) {
    return (
      <ScreenShell route="/money/incoming" title="Invoice issued">
        <LaneLoading />
      </ScreenShell>
    );
  }
  const header = headerQuery.data;
  if (headerQuery.isError || !header) {
    return (
      <ScreenShell route="/money/incoming" title="Invoice issued">
        <ErrorState
          title="Couldn't confirm the issue"
          body={
            headerQuery.error
              ? queryError(headerQuery.error)
              : "The invoice doesn't exist."
          }
          onRetry={() => void headerQuery.refetch()}
        />
      </ScreenShell>
    );
  }

  const item = itemQuery.data;
  const issued = header.status === "ISSUED";

  return (
    <ScreenShell
      route="/money/incoming"
      title={issued ? `Invoice ${documentRef(header)} issued` : "Invoice"}
    >
      {issued ? (
        <CompletionHero
          title="Invoice issued"
          detail="The customer owes the amount below."
          primaryAction={
            <Button
              block
              onPress={() =>
                router.push(`/money/invoices/${headerId}` as never)
              }
            >
              View invoice
            </Button>
          }
        >
          <StatusPill label="Issued" tone="accent" />
        </CompletionHero>
      ) : (
        <>
          <StatusPill label={header.status} tone="neutral" />
          <NText variant="small" color={colors.textSecondary}>
            Still being finalized…
          </NText>
        </>
      )}

      <DataCard icon="wallet" title="What the customer owes">
        <View style={styles.facts}>
          <Fact label="Customer">
            {partyName(contactsQuery.data, header.party_id)}
          </Fact>
          <Fact label="Invoice number">{header.document_number ?? "—"}</Fact>
          <Fact label="Issued">
            {header.issue_date ? shortDate(header.issue_date) : "—"}
          </Fact>
          <Fact label="Due">
            {header.due_date ? shortDate(header.due_date) : "On receipt"}
          </Fact>
          <Fact label="Amount due">
            <Money
              amount={item?.open_amount ?? header.gross_total}
              currency={header.currency}
              variant="title"
            />
          </Fact>
        </View>
      </DataCard>

      <DataCard icon="tasks" title="Lines" loading={linesQuery.isLoading}>
        {(linesQuery.data ?? []).map((line) => (
          <View key={line.line_id} style={styles.lineRow}>
            <NText
              variant="smallMedium"
              color={colors.textPrimary}
              style={{ flex: 1 }}
              numberOfLines={2}
            >
              {line.description}
            </NText>
            <NText
              variant="small"
              color={colors.textTertiary}
              style={{ maxWidth: 100 }}
            >
              {line.quantity} ×{" "}
            </NText>
            <Money
              amount={line.gross_amount}
              currency={header.currency}
              variant="smallMedium"
            />
          </View>
        ))}
      </DataCard>

      <Surface
        style={[styles.note, { backgroundColor: colors.surfaceSecondary }]}
      >
        <NText variant="small" color={colors.textSecondary}>
          Delivery is queued separately — issuing does not email or collect from
          the customer. When money lands, record the receipt from this invoice.
        </NText>
      </Surface>
      {item == null && issued ? (
        <LaneNotice tone="warning">
          The amount due isn't ready yet — refresh in a moment or open the
          invoice details.
        </LaneNotice>
      ) : null}

      {!issued ? (
        <Button
          block
          onPress={() => router.push(`/money/invoices/${headerId}` as never)}
        >
          View invoice
        </Button>
      ) : null}
      {item ? (
        <Button
          variant="secondary"
          icon="receipt"
          block
          onPress={() =>
            router.push(
              `/money/receipts/new?openItemId=${item.open_item_id}` as never,
            )
          }
        >
          Record payment
        </Button>
      ) : null}
      <Button
        variant="ghost"
        block
        onPress={() => router.push("/money/incoming" as never)}
      >
        Back to money in
      </Button>
    </ScreenShell>
  );
}

const styles = StyleSheet.create({
  facts: { flexDirection: "row", flexWrap: "wrap" },
  lineRow: {
    flexDirection: "row",
    alignItems: "center",
    gap: 8,
    paddingVertical: 6,
  },
  note: { borderRadius: radius.card, padding: 12 },
});
