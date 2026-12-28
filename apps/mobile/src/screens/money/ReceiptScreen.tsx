//! `screen.receipt` — record money received (native), a question at a time:
//! the open receivable, what landed and where, then all of it. Then
//! `payments.receipt.record` books the receipt AND applies the allocation in
//! one command. Success reads the settlement_id off the receipt and opens
//! `receipt-recorded`.

import React, { useEffect, useMemo, useState } from "react";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  EmptyState,
  ErrorState,
  FormField,
  Kv,
  Notice,
  TextField,
  haptic,
  toast,
} from "@finops/ui-native";

import { listBookAccounts, usePrimaryBook } from "../../lib/finance";
import { invalidateMoneyInWrites, stale, workspaceKeys } from "../../lib/query";
import { salesRefusal } from "../../lib/sales";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { DateField } from "../../components/date-field";
import { SearchPicker } from "../../components/search-picker";
import { ScreenShell } from "../../components/shell";
import { RowsSkeleton } from "../../components/skeletons";
import {
  Choices,
  Wizard,
  WizardReview,
  type WizardStep,
} from "../../components/wizard";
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
import { partyName } from "./shared";
import { formatMoney } from "@finops/api-client";
import { Refused, answered, useEntryKey } from "../../lib/attempt-key";

/** As many invoices as can be read at a glance; more are searched. */
const FEW = 7;

export function ReceiptScreen(): React.JSX.Element {
  const params = useLocalSearchParams<{ openItemId?: string }>();
  const openItemId = params.openItemId;
  const router = useRouter();
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;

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
  /** The last try may have been recorded: its error is a caution. */
  const [unsure, setUnsure] = useState(false);
  // Opened from an invoice, it is known which one was paid.
  const [step, setStep] = useState(openItemId ? "money" : "invoice");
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

  const problem = () => {
    const invalid = validateReceiptInput({
      open_item_id: selectedItem?.open_item_id ?? null,
      amount,
      source_ref: sourceRef,
      funding_account_id: fundingAccountId || null,
      accounting_date: accountingDate,
    });
    return invalid ? { at: selectedItem ? "money" : "invoice", invalid } : null;
  };

  const submit = async () => {
    setError("");
    setUnsure(false);
    const found = problem();
    if (found) {
      setStep(found.at);
      setError(found.invalid);
      return;
    }
    try {
      const result = await record.mutateAsync();
      if (!receiptSucceeded(result)) {
        const reason = receiptError(result);
        if (
          /funding_account|amount|source_ref|accounting_date|period/i.test(
            reason,
          )
        )
          setStep("money");
        setError(salesRefusal(new Refused(reason), reason));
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
      setUnsure(!answered(reason));
      setError(queryError(reason));
    }
  };

  const loading =
    itemsQuery.isLoading ||
    contactsQuery.isLoading ||
    (bookId != null && accountsQuery.isLoading) ||
    (openItemId != null && selectedItemQuery.isLoading && !selectedItem);

  if (
    loading ||
    itemsQuery.isError ||
    (openItems.length === 0 && !selectedItem)
  ) {
    return (
      <ScreenShell title="Receive payment">
        {loading ? (
          <RowsSkeleton label="Loading" />
        ) : itemsQuery.isError ? (
          <ErrorState
            title="Open invoices unavailable"
            body={queryError(itemsQuery.error)}
            onRetry={() => void itemsQuery.refetch()}
          />
        ) : (
          <>
            {error ? (
              <Notice tone={unsure ? "warning" : "danger"}>{error}</Notice>
            ) : null}
            <EmptyState
              icon="receipt"
              title="Nothing owed"
              action={
                <Button
                  icon="plus"
                  onPress={() => router.push("/money/invoices/new" as never)}
                >
                  New invoice
                </Button>
              }
            />
          </>
        )}
      </ScreenShell>
    );
  }

  const choose = (id: string) => {
    setSelectedItemId(id);
    // The next one fills in what it is owed.
    if (id !== selectedItemId) setAmount("");
    setError("");
  };
  const accounts = (accountsQuery.data ?? []).map((a) => ({
    value: a.id,
    label: `${a.account_number} · ${a.account_name}`,
  }));
  const account = accounts.find((a) => a.value === fundingAccountId);
  const customer = selectedItem
    ? partyName(contactsQuery.data, selectedItem.party_id)
    : "";
  const money = (value: string) => formatMoney(value, selectedItem?.currency);
  // One reached by its own link may not be among the open ones listed.
  const items =
    selectedItem &&
    !openItems.some((i) => i.open_item_id === selectedItem.open_item_id)
      ? [selectedItem, ...openItems]
      : openItems;

  const steps: WizardStep[] = [
    {
      key: "invoice",
      title: "Which invoice was paid?",
      content: (
        <>
          {items.length <= FEW ? (
            <Choices
              value={selectedItem?.open_item_id ?? null}
              onChange={choose}
              options={items.map((i) => ({
                value: i.open_item_id,
                label: `${i.document_number} · ${partyName(contactsQuery.data, i.party_id)}`,
                detail: `${formatMoney(i.open_amount, i.currency)} open`,
              }))}
            />
          ) : (
            <FormField label="Invoice">
              <SearchPicker
                label="Invoice"
                value={selectedItem?.open_item_id ?? ""}
                placeholder="Choose an invoice"
                options={items.map((i) => ({
                  value: i.open_item_id,
                  label: `${i.document_number} · ${partyName(contactsQuery.data, i.party_id)}`,
                  subtitle: `${formatMoney(i.open_amount, i.currency)} open`,
                }))}
                onChange={choose}
              />
            </FormField>
          )}
          {selectedItem ? (
            <View>
              <Kv
                label="Invoice total"
                value={money(selectedItem.original_amount)}
              />
              {isZeroMoney(selectedItem.allocated_total) ? null : (
                <Kv
                  label="Already received"
                  value={money(selectedItem.allocated_total)}
                />
              )}
              <Kv label="Still owed" value={money(selectedItem.open_amount)} />
              <Kv label="Due" value={shortDate(selectedItem.due_date)} />
            </View>
          ) : null}
        </>
      ),
    },
    {
      key: "money",
      title: "What did you receive?",
      content: (
        <>
          <View>
            <FormField
              label={
                selectedItem ? `Amount (${selectedItem.currency})` : "Amount"
              }
              hint={
                selectedItem
                  ? `${money(selectedItem.open_amount)} owed on ${selectedItem.document_number}`
                  : undefined
              }
            >
              <TextField
                value={amount}
                onChangeText={setAmount}
                keyboardType="decimal-pad"
              />
            </FormField>
            <FormField label="Received into">
              <SearchPicker
                label="Received into"
                value={fundingAccountId}
                placeholder="Choose an account"
                options={accounts}
                onChange={setFundingAccountId}
              />
            </FormField>
            <FormField label="Date received">
              <DateField
                label="Date received"
                value={accountingDate}
                onChange={setAccountingDate}
              />
            </FormField>
            <FormField label="Reference">
              <TextField
                value={sourceRef}
                onChangeText={setSourceRef}
                placeholder="REC-040"
                autoCapitalize="characters"
              />
            </FormField>
          </View>
          {accountsQuery.isError ? (
            <Notice
              tone="warning"
              action={
                <Button
                  variant="ghost"
                  size="sm"
                  onPress={() => void accountsQuery.refetch()}
                >
                  Try again
                </Button>
              }
            >
              {`Couldn’t load the accounts. ${queryError(accountsQuery.error)}`}
            </Notice>
          ) : null}
        </>
      ),
    },
    {
      key: "check",
      title: "All correct?",
      content: (
        <WizardReview
          disabled={record.isPending}
          onEdit={(key) => {
            setError("");
            setStep(key);
          }}
          groups={[
            {
              step: "invoice",
              title: "Invoice",
              rows: [
                { label: "Customer", value: customer },
                { label: "Number", value: selectedItem?.document_number },
                {
                  label: "Still owed",
                  value: selectedItem && money(selectedItem.open_amount),
                },
              ],
            },
            {
              step: "money",
              title: "Payment",
              rows: [
                { label: "Amount", value: amount && money(amount) },
                { label: "Into", value: account?.label },
                {
                  label: "Date",
                  value: accountingDate && shortDate(accountingDate),
                },
                { label: "Reference", value: sourceRef.trim() },
              ],
            },
          ]}
        />
      ),
    },
  ];

  return (
    <Wizard
      title="Receive payment"
      steps={steps}
      step={step}
      onStep={(key) => {
        setError("");
        setStep(key);
      }}
      onNext={(from) => {
        setError("");
        setUnsure(false);
        const found = problem();
        if (!found || (found.at !== from && found.at !== "invoice"))
          return true;
        // Without its invoice a payment has no customer and no currency.
        setStep(found.at);
        setError(found.invalid);
        return false;
      }}
      finish={{ label: "Receive payment", onPress: () => void submit() }}
      pending={record.isPending}
      error={error}
      errorTone={unsure ? "warning" : "danger"}
    />
  );
}
