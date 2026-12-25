//! `screen.receipt` — record money received (native): pick the open
//! receivable, enter the landed amount + source reference + funding account,
//! then `payments.receipt.record` books the receipt AND applies the
//! allocation in one command. Success reads the settlement_id off the
//! receipt and opens `receipt-recorded`.

import React, { useEffect, useMemo, useState } from "react";
import { ScrollView, StyleSheet, View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  DataCard,
  EmptyState,
  ErrorState,
  FormField,
  TextField,
  haptic,
  toast,
  useTheme,
} from "@finops/ui-native";

import { listBookAccounts, usePrimaryBook } from "../../lib/finance";
import { invalidateMoneyInWrites, stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { DateField } from "../../components/date-field";
import { ScreenShell } from "../../components/shell";
import {
  getOpenItem,
  listCommercialContacts,
  listOpenItems,
  receiptError,
  receiptResultField,
  receiptSucceeded,
  recordReceipt,
} from "./api";
import { isZeroMoney, todayIsoDate, validateReceiptInput } from "./model";
import {
  DecisionBar,
  Fact,
  FieldPicker,
  LaneLoading,
  LaneNotice,
  Money,
  partyName,
} from "./shared";
import { formatMoney } from "@finops/api-client";
import { useEntryKey } from "../../lib/attempt-key";

export function ReceiptScreen(): React.JSX.Element {
  const params = useLocalSearchParams<{ openItemId?: string }>();
  const openItemId = params.openItemId;
  const router = useRouter();
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  useTheme();

  const itemsQuery = useQuery({
    queryKey: workspaceKeys.moneyOpenItems(null, tenant),
    staleTime: stale.feed,
    queryFn: ({ signal }) => listOpenItems({ lifecycle: "OPEN" }, { signal }),
  });
  const contactsQuery = useQuery({
    queryKey: workspaceKeys.moneyCustomers(tenant),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listCommercialContacts("CUSTOMER", { signal }),
  });
  const accountsQuery = useQuery({
    queryKey: [
      ...workspaceKeys.accounts(tenant, bookId ?? undefined),
      "funding",
    ],
    staleTime: stale.accounts,
    enabled: bookId != null,
    queryFn: ({ signal }) => listBookAccounts(bookId ?? "", { signal }),
  });
  const selectedItemQuery = useQuery({
    queryKey: workspaceKeys.moneyOpenItem(openItemId ?? "none", tenant),
    staleTime: stale.feed,
    enabled: openItemId != null,
    queryFn: ({ signal }) => getOpenItem(openItemId ?? "", { signal }),
  });

  const [selectedItemId, setSelectedItemId] = useState(openItemId ?? "");
  const [amount, setAmount] = useState("");
  const [sourceRef, setSourceRef] = useState("");
  const [fundingAccountId, setFundingAccountId] = useState("");
  const [accountingDate, setAccountingDate] = useState(todayIsoDate());
  const [error, setError] = useState("");
  const queryClient = useQueryClient();

  const openItems = useMemo(
    () => (itemsQuery.data ?? []).filter((i) => !isZeroMoney(i.open_amount)),
    [itemsQuery.data],
  );
  const selectedItem =
    openItems.find((i) => i.open_item_id === selectedItemId) ??
    selectedItemQuery.data ??
    null;

  // Prefill amount with the open amount verbatim when the item resolves.
  useEffect(() => {
    if (selectedItem)
      setAmount((current) => current || selectedItem.open_amount);
  }, [selectedItem]);

  const entry = useEntryKey("payments.receipt");
  const record = useMutation({
    mutationFn: () =>
      recordReceipt(
        {
          source_ref: sourceRef.trim(),
          amount: amount.trim(),
          currency: selectedItem?.currency ?? "",
          party_id: selectedItem?.party_id ?? "",
          book_id: selectedItem?.book_id ?? bookId ?? "",
          funding_account_id: fundingAccountId,
          accounting_date: accountingDate,
          targets: [
            {
              open_item_id: selectedItem?.open_item_id ?? "",
              amount: amount.trim(),
            },
          ],
        },
        entry.key(),
      ),
    onSuccess: () => {
      entry.settle();
      void invalidateMoneyInWrites(queryClient, tenant);
    },
    onError: (reason) => entry.settle(reason),
  });

  const submit = async () => {
    setError("");
    const invalid = validateReceiptInput({
      open_item_id: selectedItem?.open_item_id ?? null,
      amount,
      source_ref: sourceRef,
      funding_account_id: fundingAccountId || null,
      accounting_date: accountingDate,
    });
    if (invalid) {
      setError(invalid);
      return;
    }
    try {
      const result = await record.mutateAsync();
      if (!receiptSucceeded(result)) {
        setError(receiptError(result));
        return;
      }
      const settlementId = receiptResultField(result, "settlement_id");
      if (settlementId) {
        // The recorded-receipt page is the confirmation.
        router.replace(`/money/receipts/${settlementId}` as never);
      } else {
        haptic.success();
        toast.success("Receipt recorded");
        router.push("/money/incoming" as never);
      }
    } catch (reason) {
      setError(queryError(reason));
    }
  };

  const fundingAccounts = accountsQuery.data ?? [];
  const loading =
    itemsQuery.isLoading ||
    contactsQuery.isLoading ||
    (bookId != null && accountsQuery.isLoading) ||
    (openItemId != null && selectedItemQuery.isLoading && !selectedItem);

  return (
    <ScreenShell route="/money/incoming" title="Receive payment" scroll={false}>
      <View style={{ flex: 1 }}>
        <ScrollView
          contentContainerStyle={styles.body}
          keyboardShouldPersistTaps="handled"
        >
          {loading ? (
            <LaneLoading />
          ) : itemsQuery.isError ? (
            <ErrorState
              title="Open invoices unavailable"
              body={queryError(itemsQuery.error)}
              onRetry={() => void itemsQuery.refetch()}
            />
          ) : openItems.length === 0 && !selectedItem ? (
            <EmptyState
              icon="receipt"
              title="Nothing owed"
              body="No open invoices — issue an invoice first."
              action={
                <Button
                  variant="secondary"
                  icon="plus"
                  onPress={() => router.push("/money/invoices/new" as never)}
                >
                  New invoice
                </Button>
              }
            />
          ) : (
            <>
              <DataCard icon="receipt" title="Apply to">
                <FormField label="Invoice">
                  <FieldPicker
                    value={selectedItemId}
                    placeholder="Choose an invoice…"
                    options={openItems.map((i) => ({
                      value: i.open_item_id,
                      label: `${i.document_number} · ${partyName(contactsQuery.data, i.party_id)}`,
                      subtitle: `${formatMoney(i.open_amount, i.currency)} open`,
                    }))}
                    onChange={(v) => {
                      setSelectedItemId(v);
                      setAmount("");
                    }}
                  />
                </FormField>
                {selectedItem ? (
                  <View style={styles.facts}>
                    <Fact label="Invoice total">
                      <Money
                        amount={selectedItem.original_amount}
                        currency={selectedItem.currency}
                      />
                    </Fact>
                    <Fact label="Already received">
                      <Money
                        amount={selectedItem.allocated_total}
                        currency={selectedItem.currency}
                      />
                    </Fact>
                    <Fact label="Still owed">
                      <Money
                        amount={selectedItem.open_amount}
                        currency={selectedItem.currency}
                        variant="heading"
                      />
                    </Fact>
                    <Fact label="Due">{shortDate(selectedItem.due_date)}</Fact>
                  </View>
                ) : null}
              </DataCard>

              <DataCard icon="wallet" title="Receipt details">
                <FormField
                  label={`Amount received (${selectedItem?.currency ?? "—"})`}
                  hint="Full or partial — what actually landed."
                >
                  <TextField
                    value={amount}
                    onChangeText={setAmount}
                    keyboardType="decimal-pad"
                    placeholder="0.0000"
                  />
                </FormField>
                <FormField
                  label="Reference"
                  hint="Bank/transfer reference, e.g. REC-040"
                >
                  <TextField
                    value={sourceRef}
                    onChangeText={setSourceRef}
                    placeholder="REC-040"
                    autoCapitalize="characters"
                  />
                </FormField>
                <FormField label="Received into">
                  <FieldPicker
                    value={fundingAccountId}
                    placeholder={
                      accountsQuery.isLoading
                        ? "Loading accounts…"
                        : "Choose the account…"
                    }
                    disabled={accountsQuery.isLoading}
                    options={fundingAccounts.map((a) => ({
                      value: a.id,
                      label: `${a.account_number} · ${a.account_name}`,
                    }))}
                    onChange={setFundingAccountId}
                  />
                </FormField>
                <FormField label="Receipt date">
                  <DateField
                    value={accountingDate}
                    placeholder="Pick the receipt date"
                    onChange={setAccountingDate}
                  />
                </FormField>
                {accountsQuery.isError ? (
                  <LaneNotice tone="warning">
                    Chart of accounts unavailable —{" "}
                    {queryError(accountsQuery.error)}
                  </LaneNotice>
                ) : null}
              </DataCard>

              {error ? <LaneNotice tone="warning">{error}</LaneNotice> : null}
            </>
          )}
          {openItems.length === 0 && !selectedItem && error ? (
            <LaneNotice tone="warning">{error}</LaneNotice>
          ) : null}
        </ScrollView>

        <DecisionBar note="Books the receipt and applies it to the invoice — retrying is safe.">
          <Button variant="ghost" onPress={() => router.back()}>
            Cancel
          </Button>
          <Button
            icon="check"
            style={{ flex: 1 }}
            onPress={() => void submit()}
            loading={record.isPending}
            disabled={openItems.length === 0 && !selectedItem}
          >
            Receive payment
          </Button>
        </DecisionBar>
      </View>
    </ScreenShell>
  );
}

const styles = StyleSheet.create({
  body: { paddingBottom: 20, gap: 14 },
  facts: { flexDirection: "row", flexWrap: "wrap" },
});
