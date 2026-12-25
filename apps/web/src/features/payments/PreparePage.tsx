//! screen.payment-prepare (decision, role=preparer) — "Prepare a payment".
//!
//! Creates a payments intent via `payments.prepare` (flat payload, `x-book-id`
//! scope). The intent carries a bound approval — a
//! DIFFERENT principal approves it later (`requester_neq_approver` SoD is
//! enforced server-side); this screen only prepares, it never approves.
//!
//! The person says how it will be paid. A bank file is offered first; it needs a
//! payee whose details are stored, a bank account and the books' own currency,
//! or no payment run would ever take it. A payment made by hand goes to no
//! account we know: it names no payee and says how it is paid instead.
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
import { PAID_BY, type JsonRecord, type PaidBy } from "@finops/api-client";
import {
  ChoiceTiles,
  Field,
  Input,
  RadioGroup,
  RadioOption,
  SectionTitle,
} from "@finops/ui/primitives";

import { useAttempt } from "../../lib/attempt";
import { useBaseCurrency } from "../../lib/base-currency";
import { formatDate } from "../../lib/dates";
import { navigate } from "../../lib/router";
import { displayMoney, usePrimaryBook } from "../../lib/finance";
import { lastPayWay, rememberPayWay, type PayWay } from "../../lib/pay-way";
import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { Card, ErrorState } from "../common/States";
import { reasonWords } from "../payment-runs/words";
import { listBankAccounts, listBeneficiaries, suiteKeys, type BankAccount } from "../suite/api";
import { payeeOption, PayeePicker, type PayeeOption } from "../suite/PayeePicker";
import {
  MAX_REFERENCE,
  PAID_BY_WORDS,
  referenceLabel,
  stepRefusal,
  WAY_WORDS,
} from "../paying/paymentWords";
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

/** The account a payment from this bank account is posted to, as the server
 * matches it when it looks for payments a file can hold. */
const postsTo = (bank: BankAccount) =>
  bank.posting_role === "CLEARING"
    ? (bank.clearing_account_id ?? bank.ledger_account_id)
    : (bank.ledger_account_id ?? bank.clearing_account_id);

/** The bills ticked, and the amount typed for one: all that is open until then. */
type Picked = Record<string, { amount?: string; picked: boolean }>;
const amountOf = (item: OpenItem, picked: Picked): string =>
  (picked[item.open_item_id]?.amount ?? item.open_amount).trim();

/** Today on the person's own clock: a run refuses a day that has passed. */
function today(): string {
  const now = new Date();
  const two = (part: number) => String(part).padStart(2, "0");
  return `${now.getFullYear()}-${two(now.getMonth() + 1)}-${two(now.getDate())}`;
}

export function PreparePaymentPage(): React.JSX.Element {
  const qc = useQueryClient();
  const tenant = useActiveTenant();
  const baseCurrency = useBaseCurrency();
  const bookQuery = usePrimaryBook();
  const bookId = bookQuery.data ?? null;
  const bookLoading = bookQuery.isLoading;
  const initial = params();
  const [partyId, setPartyId] = useState<string | null>(initial.get("party"));
  const [picked, setPicked] = useState<Picked>(() => {
    const oi = initial.get("open_item");
    return oi ? { [oi]: { picked: true } } : {};
  });
  const [chosenFundingAccountId, setFundingAccountId] = useState("");
  const [valueDate, setValueDate] = useState(today);
  /** The account chosen here. Until one is, the bills' own is paid. */
  const [chosenPayee, setChosenPayee] = useState<PayeeOption | null>(null);
  const [chosenWay, setChosenWay] = useState<PayWay | null>(null);
  const [paidBy, setPaidBy] = useState<PaidBy | null>(null);
  const [reference, setReference] = useState("");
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

  const payees = useQuery({
    queryKey: suiteKeys.beneficiaries(partyId ?? "none"),
    queryFn: ({ signal }) => listBeneficiaries(partyId!, { signal }),
    staleTime: stale.feed,
    enabled: !!partyId,
  });
  const banks = useQuery({
    queryKey: suiteKeys.bankAccounts(),
    queryFn: ({ signal }) => listBankAccounts({ signal }),
    staleTime: stale.feed,
    retry: false,
  });

  // With one account to pay from there is nothing to choose.
  const fundingAccountId =
    chosenFundingAccountId ||
    (cashAccounts.data?.length === 1 ? cashAccounts.data[0]!.account_id : "");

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
  const billsPayee = beneficiaryIds.length === 1 ? (beneficiaryIds[0] ?? null) : null;
  const known = payees.data?.find((one) => one.beneficiary_id === billsPayee);
  const payee: PayeeOption | null =
    chosenPayee ??
    (known
      ? payeeOption(known)
      : // Only when the vendor's accounts can't be read; the server checks it.
        billsPayee && payees.isError
        ? { id: billsPayee, label: "The account on the bill", currency: "" }
        : null);

  const currency = pickedItems[0]?.currency ?? items[0]?.currency ?? null;
  const targets = pickedItems
    .filter((i) => {
      return MONEY_RE.test(amountOf(i, picked));
    })
    .map((i) => ({ open_item_id: i.open_item_id, amount: amountOf(i, picked) }));

  // Unknown never blocks: the server decides.
  const fileBlocked =
    currency && baseCurrency && currency !== baseCurrency
      ? reasonWords("foreign_currency_not_supported")
      : fundingAccountId &&
          banks.data &&
          !banks.data.some(
            (bank) =>
              bank.status === "ACTIVE" &&
              bank.currency === currency &&
              postsTo(bank) === fundingAccountId,
          )
        ? "The account you pay from isn’t one of your bank accounts."
        : null;
  // Whether a file could pay as things stand. Unknown counts as yes.
  const detailsMissing = payee?.stored === false;
  const payable = payee !== null && !detailsMissing;
  const way: PayWay = fileBlocked
    ? "self"
    : (chosenWay ?? (payable ? (lastPayWay(tenant) ?? "file") : "self"));
  const datePassed = way === "file" && !!valueDate && valueDate < today();

  const canSubmit =
    !!partyId &&
    !!bookId &&
    (way === "file" ? payable : paidBy !== null && (paidBy !== "CHEQUE" || !!reference.trim())) &&
    !!fundingAccountId &&
    !!valueDate &&
    !datePassed &&
    targets.length === pickedItems.length &&
    targets.length > 0;

  const attempt = useAttempt("PreparePage");
  const submit = useMutation({
    mutationFn: async () => {
      const payload: JsonRecord = preparePayload({
        party_id: partyId!,
        book_id: bookId!,
        targets,
        funding_account_id: fundingAccountId,
        value_date: valueDate,
        pay:
          way === "file"
            ? { way, beneficiary_id: payee!.id }
            : { way, paid_by: paidBy!, paid_reference: reference.trim() || null },
      });
      return runV2Command("payments.prepare", payload, attempt, {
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
    onError: (e) => setSubmitError(stepRefusal(e)),
  });

  if (!bookLoading && !bookId) {
    return (
      <div className="lm-page">
        <PageHeader title="Prepare a payment" />
        <Card>
          <EmptyState icon="book" title="No active book" />
        </Card>
      </div>
    );
  }

  return (
    <div className="lm-page">
      <PageHeader title="Prepare a payment" />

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
            onChange={(e) => {
              setPartyId(e.target.value || null);
              setChosenPayee(null);
            }}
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
            No vendors yet
          </Text>
        ) : null}
      </Card>

      {partyId ? (
        <Card style={{ marginTop: 12 }}>
          <SectionTitle icon="receipt" className="mb-3">
            Bills to pay
          </SectionTitle>
          {openItems.isLoading ? <RowSkeleton /> : null}
          {openItems.error ? (
            <ErrorState error={openItems.error} onRetry={() => openItems.refetch()} />
          ) : null}
          {!openItems.isLoading && !openItems.error && items.length === 0 ? (
            <EmptyState icon="receipt" title="Nothing open for this vendor" />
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
                        ...p[item.open_item_id],
                        picked: e.target.checked,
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
                    Due {formatDate(item.due_date, { dateStyle: "medium" })} · open{" "}
                    <MoneyText amount={item.open_amount} currency={item.currency} variant="small" />
                    {item.hold_state.toUpperCase() === "ON_HOLD" ? " · on hold" : ""}
                  </Text>
                </div>
                {sel?.picked ? (
                  <TextField
                    size="sm"
                    inputMode="decimal"
                    aria-label={`Amount for ${item.document_number}`}
                    value={sel.amount ?? item.open_amount}
                    onChange={(e) =>
                      setPicked((p) => ({
                        ...p,
                        [item.open_item_id]: {
                          amount: e.target.value,
                          picked: p[item.open_item_id]?.picked ?? true,
                        },
                      }))
                    }
                    error={!MONEY_RE.test(amountOf(item, picked))}
                    style={{ width: 200 }}
                  />
                ) : null}
              </div>
            );
          })}
        </Card>
      ) : null}

      <Card style={{ marginTop: 12 }}>
        {pickedItems.length > 0 && payees.isLoading ? <RowSkeleton /> : null}
        {pickedItems.length > 0 && !payees.isLoading ? (
          <div className="mb-4 flex flex-col gap-4">
            <fieldset className="m-0 min-w-0 border-0 p-0">
              <legend className="mb-2 p-0 text-sm font-medium text-text">How it’s paid</legend>
              <RadioGroup
                value={way}
                onValueChange={(next) => {
                  setChosenWay(next as PayWay);
                  rememberPayWay(tenant, next as PayWay);
                }}
                className="sm:grid sm:grid-cols-2"
              >
                <RadioOption
                  value="file"
                  title={WAY_WORDS.file.title}
                  description={fileBlocked ?? WAY_WORDS.file.description}
                  disabled={fileBlocked !== null}
                />
                <RadioOption
                  value="self"
                  title={WAY_WORDS.self.title}
                  description={WAY_WORDS.self.description}
                />
              </RadioGroup>
            </fieldset>
            {way === "file" ? (
              <PayeePicker
                label="Pay to"
                partyId={partyId}
                currency={currency ?? undefined}
                value={payee}
                onChange={setChosenPayee}
                error={
                  detailsMissing
                    ? "This account’s number is not stored. Add the bank details again."
                    : payee
                      ? null
                      : beneficiaryIds.length > 1
                        ? "These bills name different accounts. Choose the one to pay."
                        : "Choose or add the vendor’s bank account."
                }
              />
            ) : (
              <>
                <ChoiceTiles<PaidBy | "">
                  layout="bar"
                  label="Paid by"
                  value={paidBy ?? ""}
                  options={PAID_BY.map((value) => ({ value, ...PAID_BY_WORDS[value] }))}
                  onChange={(next) => next && setPaidBy(next)}
                />
                {paidBy ? (
                  <Field label={referenceLabel(paidBy)} required={paidBy === "CHEQUE"}>
                    {(control) => (
                      <Input
                        {...control}
                        value={reference}
                        maxLength={MAX_REFERENCE}
                        autoComplete="off"
                        onChange={(event) => setReference(event.target.value)}
                      />
                    )}
                  </Field>
                ) : null}
              </>
            )}
          </div>
        ) : null}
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
            hint={cashAccounts.error ? commandErrorText(cashAccounts.error) : undefined}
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
          <FormField
            label="Pay on"
            required
            hint={datePassed ? "A bank file needs today or a later day." : undefined}
          >
            <TextField
              type="date"
              size="lg"
              value={valueDate}
              onChange={(e) => setValueDate(e.target.value)}
              error={datePassed}
              aria-label="Pay on"
            />
          </FormField>
        </div>
        {pickedItems.length ? (
          <div style={{ marginTop: 14 }}>
            <Text variant="small" color="tertiary" style={{ display: "block" }}>
              {pickedItems.length} bill{pickedItems.length === 1 ? "" : "s"} · total{" "}
            </Text>
            <MoneyText
              amount={displayMoney(targets.length ? itemsTotalString(pickedItems, picked) : "0")}
              currency={currency ?? null}
              variant="money"
              color="primary"
            />
          </div>
        ) : null}
        <div style={{ display: "flex", gap: 8, justifyContent: "flex-end", marginTop: 16 }}>
          <Button variant="ghost" size="md" onClick={() => navigate("/app/tools/payments")}>
            Cancel
          </Button>
          <Button
            size="md"
            icon="payments"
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
function itemsTotalString(items: OpenItem[], picked: Picked): string {
  let total = 0n;
  for (const i of items) {
    const a = amountOf(i, picked);
    if (!MONEY_RE.test(a)) continue;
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
