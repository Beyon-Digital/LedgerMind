//! `screen.receipt` — record money received (`payments.receipt.record`
//! with `targets` = the open item(s) it settles). Decision layout: choose
//! the invoice, the funding account, the reference + date. On success the
//! settlement id from the receipt routes to `receipt-recorded`.

import { useEffect, useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import {
  Button,
  EmptyState,
  ErrorState,
  FormField,
  PageHeader,
  Select,
  TextField,
} from "@finops/ui";
import { Disclosure } from "@finops/ui/primitives";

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
} from "./api";
import { isZeroMoney, todayIsoDate, validateReceiptInput } from "./model";
import { DecisionBar, LaneLoading, LaneNotice, Money, partyName } from "./shared";
import { formatAmount } from "@finops/api-client";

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

  const record = useMutation({
    mutationFn: () =>
      recordReceipt(tenant, {
        source_ref: sourceRef.trim(),
        amount: amount.trim(),
        currency: selectedItem?.currency ?? "",
        party_id: selectedItem?.party_id ?? "",
        book_id: selectedItem?.book_id ?? bookId ?? "",
        funding_account_id: fundingAccountId,
        accounting_date: accountingDate,
        targets: [{ open_item_id: selectedItem?.open_item_id ?? "", amount: amount.trim() }],
      }),
    onSuccess: () => void invalidateMoneyInWrites(queryClient, tenant),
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
      if (/^Payment date/.test(invalid)) setDetailsOpen(true);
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
      if (settlementId) navigate(`/app/money/receipts/${settlementId}`);
      else navigate("/app/money/incoming");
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
    <div className="lm-page">
      <PageHeader title="Receive payment" />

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
          action={
            <Button
              variant="secondary"
              icon="plus"
              onClick={() => navigate("/app/money/invoices/new")}
            >
              New invoice
            </Button>
          }
        />
      ) : (
        <>
          <div className="lm-form">
            <div className="lm-form">
              <FormField label="Invoice" required>
                <Select
                  value={selectedItemId}
                  onChange={(e) => {
                    setSelectedItemId(e.currentTarget.value);
                    setAmount("");
                  }}
                >
                  <option value="">Choose an invoice…</option>
                  {openItems.map((i) => (
                    <option key={i.open_item_id} value={i.open_item_id}>
                      {`${i.document_number} · ${partyName(contactsQuery.data, i.party_id)} · ${formatAmount(i.open_amount, i.currency)} open`}
                    </option>
                  ))}
                </Select>
              </FormField>
              {selectedItem ? (
                <div className="lm-facts">
                  {!isZeroMoney(selectedItem.allocated_total) ? (
                    <>
                      <div>
                        <div className="lm-fact-label">Invoice total</div>
                        <div className="lm-fact-value">
                          <Money
                            amount={selectedItem.original_amount}
                            currency={selectedItem.currency}
                          />
                        </div>
                      </div>
                      <div>
                        <div className="lm-fact-label">Already received</div>
                        <div className="lm-fact-value">
                          <Money
                            amount={selectedItem.allocated_total}
                            currency={selectedItem.currency}
                          />
                        </div>
                      </div>
                    </>
                  ) : null}
                  <div>
                    <div className="lm-fact-label">Still owed</div>
                    <div className="lm-fact-value">
                      <Money
                        amount={selectedItem.open_amount}
                        currency={selectedItem.currency}
                        variant="heading"
                      />
                    </div>
                  </div>
                  <div>
                    <div className="lm-fact-label">Due</div>
                    <div className="lm-fact-value">{shortDate(selectedItem.due_date)}</div>
                  </div>
                </div>
              ) : null}
            </div>
            <div className="lm-form">
              <div className="lm-form-grid">
                <FormField label={`Amount received (${selectedItem?.currency ?? "—"})`} required>
                  <TextField
                    value={amount}
                    onChange={(e) => setAmount(e.currentTarget.value)}
                    inputMode="decimal"
                    placeholder="0.0000"
                  />
                </FormField>
                <FormField label="Reference" required>
                  <TextField
                    value={sourceRef}
                    onChange={(e) => setSourceRef(e.currentTarget.value)}
                    placeholder="REC-040"
                  />
                </FormField>
              </div>
              <FormField label="Received into" required>
                <Select
                  value={fundingAccountId}
                  onChange={(e) => setFundingAccountId(e.currentTarget.value)}
                  disabled={accountsQuery.isLoading}
                >
                  <option value="">
                    {accountsQuery.isLoading ? "Loading accounts…" : "Choose the account…"}
                  </option>
                  {fundingAccounts.map((a) => (
                    <option key={a.id} value={a.id}>
                      {a.account_number} · {a.account_name}
                    </option>
                  ))}
                </Select>
              </FormField>
              <Disclosure
                key={detailsOpen ? "open" : "folded"}
                summary="More details"
                defaultOpen={detailsOpen}
              >
                <FormField label="Payment date" required>
                  <TextField
                    value={accountingDate}
                    onChange={(e) => setAccountingDate(e.currentTarget.value)}
                    placeholder={todayIsoDate()}
                  />
                </FormField>
              </Disclosure>
              {accountsQuery.isError ? (
                <LaneNotice tone="warning">
                  Chart of accounts unavailable — {queryError(accountsQuery.error)}
                </LaneNotice>
              ) : null}
            </div>
          </div>

          {error ? <LaneNotice>{error}</LaneNotice> : null}

          <DecisionBar>
            <Button variant="ghost" onClick={() => navigate("/app/money/incoming")}>
              Cancel
            </Button>
            <Button icon="check" onClick={() => void submit()} loading={record.isPending}>
              Receive payment
            </Button>
          </DecisionBar>
        </>
      )}
    </div>
  );
}
