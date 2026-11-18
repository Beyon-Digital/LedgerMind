//! screen.payment-prepare (decision, role=preparer) — "Prepare a payment".
//!
//! Creates a payments intent via `payments.prepare` (flat payload, UPPER_SNAKE
//! connector, `x-book-id` scope). The intent carries a bound approval — a
//! DIFFERENT principal approves it later (`requester_neq_approver` SoD is
//! enforced server-side); this screen only prepares, it never approves.
//!
//! Deep-link contract: `?party=<contact-or-party-id>` preselects the vendor;
//! `?open_item=<id>` adds that open item as a payment target (money-out bill
//! detail links here).

import { useEffect, useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  Checkbox,
  EmptyState,
  FormField,
  MoneyText,
  Notice,
  PageHeader,
  RowSkeleton,
  Select,
  Text,
  TextField,
} from "@finops/ui";
import type { JsonRecord } from "@finops/api-client";

import { navigate } from "../../lib/router";
import { displayMoney, usePrimaryBook } from "../../lib/finance";
import { stale, workspaceKeys } from "../../lib/query";
import { Card, ErrorState } from "../common/States";
import {
  commandErrorText,
  listContacts,
  listCashAccounts,
  listOpenItems,
  preparePayload,
  runV2Command,
  type OpenItem,
} from "./paymentsLib";

function params(): URLSearchParams {
  return new URLSearchParams(window.location.search);
}

/** Whole-amount decimal shape — the server enforces the exact 4dp parse;
 * this only rejects obvious garbage before submit. */
const MONEY_RE = /^-?\d+(\.\d{1,4})?$/;

function useVendorContacts(enabled: boolean) {
  return useQuery({
    queryKey: [...workspaceKeys.tenant(), "contacts", "VENDOR"],
    queryFn: ({ signal }) => listContacts("VENDOR", { signal }),
    staleTime: stale.feed,
    enabled,
  });
}

function useVendorOpenItems(partyId: string | null, bookId: string | null, enabled: boolean) {
  return useQuery({
    queryKey: [...workspaceKeys.tenant(), "open-items", "vendor", partyId ?? "*", bookId ?? "-"],
    queryFn: ({ signal }) =>
      listOpenItems({ party_id: partyId, lifecycle: "OPEN", bookId }, { signal }),
    staleTime: stale.feed,
    enabled,
  });
}

export function PreparePaymentPage(): React.JSX.Element {
  const qc = useQueryClient();
  const bookQuery = usePrimaryBook();
  const bookId = bookQuery.data ?? null;
  const bookLoading = bookQuery.isLoading;
  const initial = params();
  const [partyId, setPartyId] = useState<string | null>(initial.get("party"));
  const [picked, setPicked] = useState<Record<string, { amount: string; picked: boolean }>>(() => {
    const oi = initial.get("open_item");
    return oi ? { [oi]: { amount: "", picked: true } } : {};
  });
  const [fundingAccountId, setFundingAccountId] = useState("");
  const [valueDate, setValueDate] = useState(() => new Date().toISOString().slice(0, 10));
  const [connector, setConnector] = useState<"SANDBOX" | "LIVE">("SANDBOX");
  const [submitError, setSubmitError] = useState<string | null>(null);

  // Deep-link `?open_item=<id>` without `?party=` needs the unfiltered open
  // list first so the item's own party_id can drive the vendor select.
  const deepLinkedItem = initial.get("open_item");
  const contacts = useVendorContacts(true);
  const openItems = useVendorOpenItems(partyId, bookId, true);
  const cashAccounts = useQuery({
    queryKey: workspaceKeys.cashAccounts(),
    queryFn: ({ signal }) => listCashAccounts(bookId, { signal }),
    staleTime: stale.feed,
  });

  const vendors = useMemo(
    () => (contacts.data?.items ?? []).filter((c) => c.is_active),
    [contacts.data],
  );
  const items: OpenItem[] = useMemo(
    () => (openItems.data?.items ?? []).filter((i) => (partyId ? i.party_id === partyId : true)),
    [openItems.data, partyId],
  );

  useEffect(() => {
    if (!partyId && deepLinkedItem) {
      const hit = openItems.data?.items.find((i) => i.open_item_id === deepLinkedItem);
      if (hit) setPartyId(hit.party_id);
    }
  }, [partyId, deepLinkedItem, openItems.data]);
  const pickedItems = items.filter((i) => picked[i.open_item_id]?.picked);
  const beneficiaryIds = [...new Set(pickedItems.map((i) => i.beneficiary_id))];
  const beneficiaryId = beneficiaryIds.length === 1 ? beneficiaryIds[0] : null;
  const beneficiaryMixed = beneficiaryIds.length > 1;

  const currency = pickedItems[0]?.currency ?? items[0]?.currency ?? null;
  const targets = pickedItems
    .filter((i) => {
      const amount = picked[i.open_item_id]?.amount;
      return amount && MONEY_RE.test(amount.trim());
    })
    .map((i) => ({ open_item_id: i.open_item_id, amount: picked[i.open_item_id]!.amount.trim() }));

  const missingBeneficiary = pickedItems.some((i) => !i.beneficiary_id);
  const canSubmit =
    !!partyId &&
    !!bookId &&
    !!beneficiaryId &&
    !beneficiaryMixed &&
    !missingBeneficiary &&
    !!fundingAccountId &&
    !!valueDate &&
    targets.length === pickedItems.length &&
    targets.length > 0;

  const submit = useMutation({
    mutationFn: async () => {
      const payload: JsonRecord = preparePayload({
        party_id: partyId!,
        book_id: bookId!,
        targets,
        beneficiary_id: beneficiaryId!,
        funding_account_id: fundingAccountId,
        value_date: valueDate,
        connector,
      });
      return runV2Command("payments.prepare", payload, {
        bookId,
        back: "/app/money/payments/prepare",
      });
    },
    onSuccess: async (out) => {
      setSubmitError(null);
      await qc.invalidateQueries({ queryKey: workspaceKeys.books() });
      const intentId = typeof out.result.intent_id === "string" ? out.result.intent_id : null;
      // Preparer hands off: the approval lands in the approver's queue.
      navigate(intentId ? `/app/money/payments/approve?intent=${intentId}` : "/app/tools/payments");
    },
    onError: (e) => setSubmitError(commandErrorText(e)),
  });

  if (!bookLoading && !bookId) {
    return (
      <div className="lm-page">
        <PageHeader title="Prepare a payment" />
        <Card>
          <EmptyState
            title="No active book"
            body="This workspace has no primary finance book, so payments can't be prepared. Open workspace settings to finish setup."
          />
        </Card>
      </div>
    );
  }

  return (
    <div className="lm-page">
      <PageHeader
        title="Prepare a payment"
        subtitle="Pick the bills to pay and where the money leaves from. Someone else approves it — you can't approve your own payment."
      />

      {submitError ? (
        <Notice tone="danger" title="Not submitted">
          {submitError}
        </Notice>
      ) : null}

      <Card style={{ marginTop: 8 }}>
        <FormField label="Vendor" required>
          <Select
            size="lg"
            value={partyId ?? ""}
            onChange={(e) => setPartyId(e.target.value || null)}
            aria-label="Vendor"
          >
            <option value="">Choose a vendor…</option>
            {vendors.map((v) =>
              v.party_id ? (
                <option key={v.party_id} value={v.party_id}>
                  {v.name}
                </option>
              ) : null,
            )}
          </Select>
        </FormField>
        {contacts.isLoading ? <RowSkeleton /> : null}
        {contacts.error ? (
          <ErrorState error={contacts.error} onRetry={() => contacts.refetch()} />
        ) : null}
        {!contacts.isLoading && !contacts.error && vendors.length === 0 ? (
          <Text variant="small" color="tertiary" style={{ display: "block", marginTop: 6 }}>
            No vendors yet — add one under Money going out first.
          </Text>
        ) : null}
      </Card>

      {partyId ? (
        <Card style={{ marginTop: 12 }}>
          <Text variant="label" color="primary" style={{ display: "block", marginBottom: 8 }}>
            Bills to pay
          </Text>
          {openItems.isLoading ? <RowSkeleton /> : null}
          {openItems.error ? (
            <ErrorState error={openItems.error} onRetry={() => openItems.refetch()} />
          ) : null}
          {!openItems.isLoading && !openItems.error && items.length === 0 ? (
            <EmptyState
              title="Nothing open for this vendor"
              body="Every bill for this vendor is already settled, written off or on hold."
            />
          ) : null}
          {items.map((item) => {
            const sel = picked[item.open_item_id];
            return (
              <div
                key={item.open_item_id}
                style={{
                  display: "flex",
                  alignItems: "center",
                  gap: 12,
                  padding: "10px 0",
                  borderTop: "1px solid var(--lm-border-default)",
                  flexWrap: "wrap",
                }}
              >
                <Checkbox
                  checked={!!sel?.picked}
                  onChange={(e) =>
                    setPicked((p) => ({
                      ...p,
                      [item.open_item_id]: {
                        picked: e.target.checked,
                        amount: p[item.open_item_id]?.amount || item.open_amount,
                      },
                    }))
                  }
                  aria-label={`Pay ${item.document_number}`}
                />
                <div style={{ flex: "1 1 200px", minWidth: 160 }}>
                  <Text variant="strong" color="primary" style={{ display: "block" }}>
                    {item.document_number}
                  </Text>
                  <Text variant="small" color="tertiary" style={{ display: "block" }}>
                    Due {item.due_date} · open{" "}
                    <MoneyText amount={item.open_amount} currency={item.currency} variant="small" />
                    {item.hold_state.toUpperCase() === "ON_HOLD" ? " · on hold" : ""}
                    {!item.beneficiary_id ? " · no bank account on file" : ""}
                  </Text>
                </div>
                {sel?.picked ? (
                  <TextField
                    size="sm"
                    inputMode="decimal"
                    aria-label={`Amount for ${item.document_number}`}
                    value={sel.amount}
                    onChange={(e) =>
                      setPicked((p) => ({
                        ...p,
                        [item.open_item_id]: {
                          amount: e.target.value,
                          picked: p[item.open_item_id]?.picked ?? true,
                        },
                      }))
                    }
                    error={!MONEY_RE.test((sel.amount ?? "").trim())}
                    style={{ width: 140 }}
                  />
                ) : null}
              </div>
            );
          })}
          {beneficiaryMixed ? (
            <Notice tone="warning" style={{ marginTop: 10 }}>
              These bills pay into different bank accounts. Split them into separate payments.
            </Notice>
          ) : null}
          {missingBeneficiary ? (
            <Notice
              tone="warning"
              title="This bill can't be paid yet"
              style={{ marginTop: 10 }}
              action={
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() => navigate("/app/money/documents/new")}
                >
                  Add a bill
                </Button>
              }
            >
              It was registered without the vendor&apos;s bank account, so there is nowhere to send
              the money, and a registered bill&apos;s payee can&apos;t be changed. Bills you
              register from now on can include one: add the bank details in the bill form under
              Payee bank account.
            </Notice>
          ) : null}
        </Card>
      ) : null}

      <Card style={{ marginTop: 12 }}>
        <div
          style={{
            display: "grid",
            gridTemplateColumns: "repeat(auto-fit, minmax(200px, 1fr))",
            gap: 14,
          }}
        >
          <FormField
            label="Pay from"
            required
            hint={
              cashAccounts.error
                ? commandErrorText(cashAccounts.error)
                : "Ledger cash accounts mapped to bank"
            }
          >
            <Select
              size="lg"
              value={fundingAccountId}
              onChange={(e) => setFundingAccountId(e.target.value)}
              aria-label="Funding account"
            >
              <option value="">Choose an account…</option>
              {(cashAccounts.data ?? []).map((a) => (
                <option key={a.cash_account_id} value={a.account_id}>
                  {a.cash_key} · {a.currency}
                </option>
              ))}
            </Select>
          </FormField>
          <FormField label="Value date" required>
            <TextField
              type="date"
              size="lg"
              value={valueDate}
              onChange={(e) => setValueDate(e.target.value)}
              aria-label="Value date"
            />
          </FormField>
          <FormField
            label="Connector"
            hint="Sandbox executes end-to-end locally; Live routes to the provider."
          >
            <Select
              size="lg"
              value={connector}
              onChange={(e) => setConnector(e.target.value as "SANDBOX" | "LIVE")}
              aria-label="Connector"
            >
              <option value="SANDBOX">Sandbox</option>
              <option value="LIVE">Live</option>
            </Select>
          </FormField>
        </div>
        {pickedItems.length ? (
          <div style={{ marginTop: 14 }}>
            <Text variant="small" color="tertiary" style={{ display: "block" }}>
              {pickedItems.length} bill{pickedItems.length === 1 ? "" : "s"} · total{" "}
            </Text>
            <MoneyText
              amount={displayMoney(targets.length ? itemsTotalString(pickedItems, picked) : "0")}
              currency={currency ?? undefined}
              variant="money"
              color="primary"
            />
          </div>
        ) : null}
        <div style={{ display: "flex", gap: 8, justifyContent: "flex-end", marginTop: 16 }}>
          <Button variant="secondary" size="md" onClick={() => navigate("/app/tools/payments")}>
            Cancel
          </Button>
          <Button
            size="md"
            onClick={() => submit.mutate()}
            loading={submit.isPending}
            disabled={!canSubmit || submit.isPending}
          >
            Prepare payment
          </Button>
        </div>
      </Card>
    </div>
  );
}

/** String-sum of picked target amounts (bigint, 4dp scale) — display only,
 * the server computes the authoritative total. Never a float. */
function itemsTotalString(
  items: OpenItem[],
  picked: Record<string, { amount: string; picked: boolean }>,
): string {
  let total = 0n;
  for (const i of items) {
    const a = picked[i.open_item_id]?.amount?.trim();
    if (!a || !MONEY_RE.test(a)) continue;
    const neg = a.startsWith("-");
    const [whole = "0", frac = ""] = a.replace(/^-/, "").split(".");
    const scaled = BigInt(whole) * 10000n + BigInt((frac + "0000").slice(0, 4));
    total += neg ? -scaled : scaled;
  }
  const neg = total < 0n;
  const abs = neg ? -total : total;
  const s = `${abs / 10000n}.${(abs % 10000n).toString().padStart(4, "0")}`;
  return neg ? `-${s}` : s;
}
