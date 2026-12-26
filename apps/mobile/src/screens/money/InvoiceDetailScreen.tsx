//! `screen.invoice` + `screen.invoice-part-paid` — one detail screen driven
//! by `invoiceScreenState` (native): document facts from `get_header`, the
//! receivable + APPLY allocations from `get_open_item_by_header`, the due
//! schedule from `get_schedule`, and the stored line columns.

import React, { useState } from "react";
import { StyleSheet, View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  DataCard,
  ErrorState,
  NText,
  useTheme,
  Beside,
} from "@finops/ui-native";

import { invalidateMoneyInWrites, stale, workspaceKeys } from "../../lib/query";
import { useCan } from "../../lib/items";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { AskCopilotButton } from "../../components/ask-copilot-button";
import { ScreenShell } from "../../components/shell";
import { ChangeInvoiceSheet } from "./ChangeInvoiceSheet";
import {
  getDocumentHeader,
  getOpenItemDetailByHeader,
  getSchedule,
  listCommercialContacts,
  listDocumentLines,
} from "./api";
import { documentRef, documentWords, invoiceScreenState } from "./model";
import {
  Fact,
  LaneLoading,
  LaneNotice,
  Money,
  partyName,
  StatusPill,
} from "./shared";
import { openDocumentPdf } from "../../lib/documents";
import { sendingRefusal } from "../../lib/sending";
import { useIssuedCharges } from "../../lib/india-tax";
import { TaxCharges } from "./LineTaxCard";

const STATE_TONE = {
  draft: { label: "Draft", tone: "neutral" as const },
  "issued-unpaid": { label: "Awaiting payment", tone: "accent" as const },
  "part-paid": { label: "Part paid", tone: "warning" as const },
  paid: { label: "Paid", tone: "success" as const },
  voided: { label: "Voided", tone: "danger" as const },
  other: { label: "Invoice", tone: "neutral" as const },
};

export function InvoiceDetailScreen(): React.JSX.Element {
  const params = useLocalSearchParams<{ headerId: string }>();
  const headerId = params.headerId ?? "";
  const router = useRouter();
  const tenant = useActiveTenant();
  const { colors } = useTheme();
  const queryClient = useQueryClient();
  const can = useCan();
  const [changing, setChanging] = useState<"void" | "replace" | null>(null);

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
    queryFn: ({ signal }) => getOpenItemDetailByHeader(headerId, { signal }),
  });
  const scheduleQuery = useQuery({
    queryKey: [...workspaceKeys.moneyDocument(headerId, tenant), "schedule"],
    staleTime: stale.feed,
    enabled: headerQuery.data?.status === "ISSUED",
    queryFn: ({ signal }) => getSchedule(headerId, { signal }),
  });
  const party = documentWords(headerQuery.data?.kind).party;
  const charges = useIssuedCharges(
    headerId,
    headerQuery.data?.status === "ISSUED",
  );
  const pdf = useMutation({
    mutationFn: () => openDocumentPdf(headerId, documentRef(headerQuery.data!)),
  });
  const contactsQuery = useQuery({
    queryKey:
      party === "CUSTOMER"
        ? workspaceKeys.moneyCustomers(tenant)
        : [...workspaceKeys.contacts(tenant), "document-vendors"],
    staleTime: stale.accounts,
    enabled: headerQuery.data != null,
    queryFn: ({ signal }) => listCommercialContacts(party, { signal }),
  });

  if (headerQuery.isLoading) {
    return (
      <ScreenShell route="/money/incoming" title="Invoice">
        <LaneLoading />
      </ScreenShell>
    );
  }
  const header = headerQuery.data;
  if (headerQuery.isError || !header) {
    return (
      <ScreenShell route="/money/incoming" title="Invoice">
        <ErrorState
          title="Invoice unavailable"
          body={
            headerQuery.error
              ? queryError(headerQuery.error)
              : "This invoice doesn't exist."
          }
          onRetry={() => void headerQuery.refetch()}
        />
      </ScreenShell>
    );
  }

  const item = itemQuery.data?.item ?? null;
  // The server's void status is "VOID"; the shared model knows "VOIDED".
  const state = invoiceScreenState(
    header.status === "VOID" ? { status: "VOIDED" } : header,
    item,
  );
  const words = documentWords(header.kind);
  const isInvoice = words.noun === "invoice";
  const badge =
    !isInvoice && header.status === "ISSUED"
      ? { label: "Issued", tone: "neutral" as const }
      : STATE_TONE[state];
  const allocations = (itemQuery.data?.allocations ?? []).filter(
    (a) => a.kind === "APPLY",
  );

  return (
    <ScreenShell
      route="/money/incoming"
      title={documentRef(header)}
      headerActions={
        words.party === "CUSTOMER" && header.status === "ISSUED"
          ? [
              {
                icon: "file",
                label: "Open the PDF",
                onPress: () => pdf.mutate(),
              },
              {
                icon: "send",
                label: "Send",
                onPress: () =>
                  router.push(`/money/invoices/${headerId}/send` as never),
              },
            ]
          : []
      }
    >
      {pdf.error ? (
        <LaneNotice tone="warning">
          {sendingRefusal(pdf.error) ?? "The PDF could not be opened."}
        </LaneNotice>
      ) : null}
      <View style={styles.statusRow}>
        <StatusPill label={badge.label} tone={badge.tone} />
        <NText
          variant="caption"
          color={colors.textTertiary}
          style={{ flex: 1 }}
        >
          {partyName(contactsQuery.data, header.party_id)} · {header.currency}
        </NText>
      </View>

      {state === "draft" ? (
        <Button
          icon="check"
          block
          onPress={() =>
            router.push(`/money/invoices/${headerId}/review` as never)
          }
        >
          Review & issue
        </Button>
      ) : null}
      {(state === "issued-unpaid" || state === "part-paid") && item ? (
        <Button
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

      {isInvoice && header.status === "ISSUED" ? (
        <Button
          variant="secondary"
          block
          onPress={() =>
            router.push(`/sales/credit-notes/new?invoice=${headerId}` as never)
          }
        >
          Issue credit note
        </Button>
      ) : null}

      {isInvoice && header.status === "ISSUED" ? (
        <View style={styles.changes}>
          {can("commercial.document.cancel_replace") ? (
            <Button
              variant="secondary"
              style={{ flex: 1 }}
              onPress={() => setChanging("replace")}
            >
              Replace
            </Button>
          ) : null}
          {can("commercial.document.void") ? (
            <Button
              variant="secondary"
              style={{ flex: 1 }}
              onPress={() => setChanging("void")}
            >
              Void
            </Button>
          ) : null}
        </View>
      ) : null}
      <ChangeInvoiceSheet
        kind={changing}
        reference={documentRef(header)}
        target={header}
        onClose={() => setChanging(null)}
        onDone={(replacement) => {
          setChanging(null);
          void invalidateMoneyInWrites(queryClient, tenant);
          if (replacement)
            router.replace(`/money/invoices/${replacement}/edit` as never);
        }}
      />

      {isInvoice ? (
        <AskCopilotButton
          record={{
            kind: "invoice",
            id: headerId,
            label: documentRef(header),
          }}
        />
      ) : null}

      <DataCard icon="document" title={words.title}>
        <View style={styles.facts}>
          <Fact label={`${words.title} number`}>
            {header.document_number ?? header.temporary_ref}
          </Fact>
          <Fact label={words.party === "VENDOR" ? "Vendor" : "Customer"}>
            {partyName(contactsQuery.data, header.party_id)}
          </Fact>
          <Fact label="Issued">
            {header.issue_date ? shortDate(header.issue_date) : "—"}
          </Fact>
          <Fact label="Due">
            {header.due_date ? shortDate(header.due_date) : "On receipt"}
          </Fact>
          <Fact label="Net">
            <Money amount={header.net_total} currency={header.currency} />
          </Fact>
          <Fact label="Tax">
            <Money amount={header.tax_total} currency={header.currency} />
          </Fact>
          <Fact label="Total">
            <Money
              amount={header.gross_total}
              currency={header.currency}
              variant="heading"
            />
          </Fact>
          {header.memo ? <Fact label="Memo">{header.memo}</Fact> : null}
        </View>
        {charges.length > 0 ? (
          <TaxCharges charges={charges} currency={header.currency} />
        ) : null}
      </DataCard>

      {item ? (
        <DataCard icon="wallet" title="Payment status">
          <View style={styles.facts}>
            <Fact label="Original amount">
              <Money amount={item.original_amount} currency={item.currency} />
            </Fact>
            <Fact label="Received">
              <Money amount={item.allocated_total} currency={item.currency} />
            </Fact>
            <Fact label="Still owed">
              <Money
                amount={item.open_amount}
                currency={item.currency}
                variant="heading"
              />
            </Fact>
            {scheduleQuery.data ? (
              <Fact label="Schedule">
                {shortDate(scheduleQuery.data.due_date)} ·{" "}
                {scheduleQuery.data.state}
              </Fact>
            ) : null}
            {item.promised_date ? (
              <Fact label="Customer promised">
                {shortDate(item.promised_date)}
              </Fact>
            ) : null}
          </View>
        </DataCard>
      ) : header.status === "ISSUED" && isInvoice ? (
        <LaneNotice tone="warning">
          {itemQuery.isLoading
            ? "Loading payment status…"
            : itemQuery.isError
              ? `Payment status unavailable — ${queryError(itemQuery.error)}`
              : "No amount due found for this invoice yet — try refreshing."}
        </LaneNotice>
      ) : null}

      {allocations.length ? (
        <DataCard icon="money-in" title="Payments received">
          {allocations.map((a) => (
            <View key={a.allocation_id} style={styles.allocRow}>
              <NText variant="small" color={colors.textSecondary}>
                {shortDate(a.accounting_date)}
              </NText>
              <Money amount={a.amount} currency={a.currency} />
            </View>
          ))}
        </DataCard>
      ) : null}

      <DataCard icon="tasks" title="Lines" loading={linesQuery.isLoading}>
        {(linesQuery.data ?? []).map((line) => (
          <View key={line.line_id} style={styles.lineRow}>
            <Beside
              align="center"
              end={
                <Money
                  amount={line.gross_amount}
                  currency={header.currency}
                  variant="smallMedium"
                />
              }
            >
              <NText
                variant="smallMedium"
                color={colors.textPrimary}
                numberOfLines={2}
              >
                {line.description}
              </NText>
              <NText
                variant="caption"
                color={colors.textTertiary}
                style={{ marginTop: 2 }}
              >
                {line.quantity} ×{" "}
                <Money
                  amount={line.unit_price}
                  currency={header.currency}
                  variant="caption"
                />
                {"  ·  tax "}
                <Money
                  amount={line.tax_amount}
                  currency={header.currency}
                  variant="caption"
                />
              </NText>
            </Beside>
          </View>
        ))}
      </DataCard>

      <Button
        variant="ghost"
        block
        onPress={() => router.push(words.list as never)}
      >
        {isInvoice ? "Back to money in" : `Back to ${words.noun}s`}
      </Button>
    </ScreenShell>
  );
}

const styles = StyleSheet.create({
  statusRow: { flexDirection: "row", alignItems: "center", gap: 10 },
  changes: { flexDirection: "row", gap: 10 },
  facts: { flexDirection: "row", flexWrap: "wrap" },
  allocRow: {
    flexDirection: "row",
    justifyContent: "space-between",
    alignItems: "center",
    paddingVertical: 8,
  },
  lineRow: {
    flexDirection: "row",
    alignItems: "center",
    gap: 10,
    paddingVertical: 8,
  },
});
