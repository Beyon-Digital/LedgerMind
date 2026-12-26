//! `screen.receipt` — record money received (`payments.receipt.record`
//! with `targets` = the open item(s) it settles). Decision layout: choose
//! the invoice, the funding account, the reference + date. On success the
//! settlement id from the receipt routes to `receipt-recorded`.

import { useEffect, useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import { Plus } from "@finops/ui/icons";
import { PageHeader } from "@finops/ui";
import {
  Button,
  DatePicker,
  Disclosure,
  EmptyState,
  EntityPicker,
  Field,
  InlineError,
  Input,
  Select,
  type PickerItem,
} from "@finops/ui/primitives";

import { useAttempt } from "../../lib/attempt";
import { navigate } from "../../lib/router";
import { listBookAccounts, usePrimaryBook } from "../../lib/finance";
import { invalidateMoneyInWrites, stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate } from "../../lib/ui-hooks";
import {
  getOpenItem,
  listCommercialContacts,
  listOpenItems,
  receiptError,
  receiptResultField,
  receiptSucceeded,
  recordReceipt,
  type OpenItem,
} from "./api";
import { hasReceiptErrors, isZeroMoney, receiptErrors, todayIsoDate } from "./model";
import { DecisionBar, Facts, LaneLoading, LoadFailed, Money, partyName } from "./shared";
import { formatAmount, indiaTaxRefusal, sumMoney } from "@finops/api-client";
import { positiveDecimalError } from "../money-out/billEntry";
import { sectionOptions, useWithholdingSections } from "../suite/WithholdingSection";

const NOTHING = "none";

export function ReceiptPage({
  tenant,
  openItemId,
}: {
  tenant: string;
  /** Optional pre-selected open item (from invoice detail / issued page). */
  openItemId?: string;
}): React.JSX.Element {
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
    queryKey: [...workspaceKeys.accounts(tenant, bookId ?? undefined), "funding"],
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
  const [submitted, setSubmitted] = useState(false);
  // Tax the customer kept back and pays to the government instead.
  const { sections } = useWithholdingSections("CUSTOMER_RECEIPT", accountingDate);
  const [section, setSection] = useState(NOTHING);
  const [withheld, setWithheld] = useState("");
  const [certificate, setCertificate] = useState("");
  const [amountTyped, setAmountTyped] = useState(false);
  const attempt = useAttempt("payments.receipt.record");
  /** A save found a problem with the date, which starts folded: open it and keep it open. */
  const [detailsOpen, setDetailsOpen] = useState(false);
  const queryClient = useQueryClient();

  const openItems = useMemo(
    () => (itemsQuery.data ?? []).filter((i) => !isZeroMoney(i.open_amount)),
    [itemsQuery.data],
  );
  // From an invoice row the address names the invoice, not its open item.
  const [invoiceId] = useState(() => new URLSearchParams(window.location.search).get("invoice"));
  const asked = invoiceId ? openItems.find((i) => i.origin_header_id === invoiceId) : undefined;
  const [applied, setApplied] = useState(false);
  if (asked && !applied) {
    setApplied(true);
    setSelectedItemId(asked.open_item_id);
  }
  const selectedItem =
    openItems.find((i) => i.open_item_id === selectedItemId) ?? selectedItemQuery.data ?? null;

  // Prefill amount with the open amount verbatim when the item resolves.
  useEffect(() => {
    if (selectedItem) setAmount((current) => current || selectedItem.open_amount);
  }, [selectedItem]);

  const deducted = sections.length > 0 && section !== NOTHING;
  const record = useMutation({
    mutationFn: () => {
      const input = {
        source_ref: sourceRef.trim(),
        amount: amount.trim(),
        currency: selectedItem?.currency ?? "",
        party_id: selectedItem?.party_id ?? "",
        book_id: selectedItem?.book_id ?? bookId ?? "",
        funding_account_id: fundingAccountId,
        accounting_date: accountingDate,
        targets: [{ open_item_id: selectedItem?.open_item_id ?? "", amount: amount.trim() }],
        ...(deducted
          ? {
              withholding: {
                section,
                withheld_amount: withheld.trim(),
                ...(certificate.trim() ? { certificate_ref: certificate.trim() } : {}),
              },
            }
          : {}),
      };
      return attempt.hold(input, (key) => recordReceipt(input, key));
    },
    onSuccess: () => void invalidateMoneyInWrites(queryClient, tenant),
  });

  const errors = receiptErrors({
    open_item_id: selectedItem?.open_item_id ?? null,
    amount,
    source_ref: sourceRef,
    funding_account_id: fundingAccountId || null,
    accounting_date: accountingDate,
  });
  const shown = submitted ? errors : {};
  const withheldError = deducted ? positiveDecimalError(withheld, "tax deducted") : null;
  /** The cash is what is owed less the tax kept back, until someone types it. */
  const lessTax = (open: string, tax: string) =>
    positiveDecimalError(tax, "tax") ? open : sumMoney([open, `-${tax.trim()}`]).replace(/,/g, "");

  const submit = async () => {
    setError("");
    setSubmitted(true);
    if (withheldError) return;
    if (hasReceiptErrors(errors)) {
      if (errors.date) setDetailsOpen(true);
      return;
    }
    try {
      const result = await record.mutateAsync();
      if (!receiptSucceeded(result)) {
        const text = receiptError(result);
        setError(indiaTaxRefusal(text) ?? text);
        return;
      }
      const settlementId = receiptResultField(result, "settlement_id");
      if (settlementId) navigate(`/app/money/receipts/${settlementId}`);
      else navigate("/app/money/incoming");
    } catch (reason) {
      setError(
        indiaTaxRefusal(reason instanceof Error ? reason.message : null) ?? queryError(reason),
      );
    }
  };

  const fundingAccounts = accountsQuery.data ?? [];
  const loading =
    itemsQuery.isLoading ||
    contactsQuery.isLoading ||
    (bookId != null && accountsQuery.isLoading) ||
    (openItemId != null && selectedItemQuery.isLoading && !selectedItem);

  const contains = (query: string) => (choice: PickerItem) =>
    `${choice.label} ${choice.detail ?? ""}`.toLowerCase().includes(query.trim().toLowerCase());
  const invoiceChoice = (i: OpenItem): PickerItem => ({
    id: i.open_item_id,
    label: `${i.document_number} · ${partyName(contactsQuery.data, i.party_id)}`,
    detail: `${formatAmount(i.open_amount, i.currency)} open`,
  });
  const accountChoices: PickerItem[] = fundingAccounts.map((a) => ({
    id: a.id,
    label: `${a.account_number} ${a.account_name}`,
  }));

  return (
    <div className="mx-auto flex w-full max-w-reading flex-col gap-6">
      <PageHeader title="Receive payment" />

      {loading ? (
        <LaneLoading />
      ) : itemsQuery.isError ? (
        <LoadFailed
          what="the open invoices"
          error={queryError(itemsQuery.error)}
          onRetry={() => void itemsQuery.refetch()}
        />
      ) : openItems.length === 0 && !selectedItem ? (
        <EmptyState
          icon="receipt"
          message="Nothing owed"
          action={
            <Button onClick={() => navigate("/app/money/invoices/new")}>
              <Plus aria-hidden="true" />
              New invoice
            </Button>
          }
        />
      ) : (
        <>
          <div className="flex flex-col gap-4">
            <Field label="Invoice" required error={shown.invoice}>
              {(control) => (
                <EntityPicker<PickerItem>
                  {...control}
                  value={selectedItem ? invoiceChoice(selectedItem) : null}
                  onChange={(choice) => {
                    setSelectedItemId(choice?.id ?? "");
                    setAmount("");
                  }}
                  search={async (query) => openItems.map(invoiceChoice).filter(contains(query))}
                  placeholder="Choose an invoice"
                  searchPlaceholder="Search by number or customer"
                  emptyText="No invoices found"
                />
              )}
            </Field>
            {selectedItem ? (
              <Facts
                items={[
                  !isZeroMoney(selectedItem.allocated_total) && [
                    "Invoice total",
                    <Money
                      amount={selectedItem.original_amount}
                      currency={selectedItem.currency}
                    />,
                  ],
                  !isZeroMoney(selectedItem.allocated_total) && [
                    "Already received",
                    <Money
                      amount={selectedItem.allocated_total}
                      currency={selectedItem.currency}
                    />,
                  ],
                  [
                    "Still owed",
                    <Money
                      amount={selectedItem.open_amount}
                      currency={selectedItem.currency}
                      variant="heading"
                    />,
                  ],
                  ["Due", shortDate(selectedItem.due_date)],
                ]}
              />
            ) : null}
            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
              <Field
                label={`Amount received${selectedItem ? ` (${selectedItem.currency})` : ""}`}
                required
                error={shown.amount}
              >
                {(control) => (
                  <Input
                    {...control}
                    inputMode="decimal"
                    value={amount}
                    autoComplete="off"
                    className="tabular-nums"
                    onChange={(event) => {
                      setAmountTyped(true);
                      setAmount(event.target.value);
                    }}
                  />
                )}
              </Field>
              <Field label="Reference" required error={shown.reference}>
                {(control) => (
                  <Input
                    {...control}
                    value={sourceRef}
                    autoComplete="off"
                    onChange={(event) => setSourceRef(event.target.value)}
                  />
                )}
              </Field>
            </div>
            {sections.length > 0 ? (
              <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                <Field label="Tax deducted by the customer">
                  {(control) => (
                    <Select
                      id={control.id}
                      aria-describedby={control["aria-describedby"]}
                      value={section}
                      onValueChange={(next) => {
                        setSection(next);
                        if (next === NOTHING) {
                          setWithheld("");
                          if (!amountTyped && selectedItem) setAmount(selectedItem.open_amount);
                        }
                      }}
                      options={[{ value: NOTHING, label: "None" }, ...sectionOptions(sections)]}
                    />
                  )}
                </Field>
                {deducted ? (
                  <>
                    <Field
                      label={`Amount deducted${selectedItem ? ` (${selectedItem.currency})` : ""}`}
                      required
                      error={submitted ? withheldError : null}
                    >
                      {(control) => (
                        <Input
                          {...control}
                          inputMode="decimal"
                          autoComplete="off"
                          className="tabular-nums"
                          value={withheld}
                          onChange={(event) => {
                            setWithheld(event.target.value);
                            if (!amountTyped && selectedItem)
                              setAmount(lessTax(selectedItem.open_amount, event.target.value));
                          }}
                        />
                      )}
                    </Field>
                    <Field label="Certificate number">
                      {(control) => (
                        <Input
                          {...control}
                          autoComplete="off"
                          maxLength={63}
                          value={certificate}
                          onChange={(event) => setCertificate(event.target.value)}
                        />
                      )}
                    </Field>
                  </>
                ) : null}
              </div>
            ) : null}
            <Field label="Received into" required error={shown.account}>
              {(control) => (
                <EntityPicker<PickerItem>
                  {...control}
                  value={accountChoices.find((a) => a.id === fundingAccountId) ?? null}
                  onChange={(account) => setFundingAccountId(account?.id ?? "")}
                  search={async (query) => accountChoices.filter(contains(query))}
                  placeholder="Choose the account"
                  searchPlaceholder="Search accounts"
                  emptyText="No accounts found"
                />
              )}
            </Field>
            {accountsQuery.isError ? (
              <LoadFailed
                what="your accounts"
                error={queryError(accountsQuery.error)}
                onRetry={() => void accountsQuery.refetch()}
              />
            ) : null}
            <Disclosure
              key={detailsOpen ? "open" : "folded"}
              summary="More details"
              defaultOpen={detailsOpen}
            >
              <Field label="Payment date" required error={shown.date}>
                {(control) => (
                  <DatePicker
                    {...control}
                    value={accountingDate || null}
                    onValueChange={(next) => setAccountingDate(next ?? "")}
                  />
                )}
              </Field>
            </Disclosure>
          </div>

          {error ? <InlineError message={error} /> : null}

          <DecisionBar>
            <Button
              variant="ghost"
              disabled={record.isPending}
              onClick={() => navigate("/app/money/incoming")}
            >
              Cancel
            </Button>
            <Button variant="primary" pending={record.isPending} onClick={() => void submit()}>
              Receive payment
            </Button>
          </DecisionBar>
        </>
      )}
    </div>
  );
}
