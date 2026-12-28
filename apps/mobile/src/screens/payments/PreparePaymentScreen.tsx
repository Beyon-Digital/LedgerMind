//! screen.payment-prepare (native) — "Prepare a payment" (decision, preparer
//! role), one question a step: vendor, bills, how (to which account, or by
//! what), the account it leaves and the day, then all of it to check. A bank
//! file needs a payee whose details are stored; a person paying it themselves
//! needs none, and says how.
//! Submits `payments.prepare` (book-scoped via x-book-id) then hands off to
//! the approver's queue — a preparer can never approve their own payment.

import React, { useState } from "react";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ApiError, formatAmount } from "@finops/api-client";
import {
  Button,
  Choice,
  EmptyState,
  FormField,
  Kv,
  NText,
  Notice,
  TextField,
  useTheme,
} from "@finops/ui-native";

import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { listBeneficiaries, type Beneficiary } from "../../lib/contacts";
import {
  PAID_BY_WORDS,
  WAY_WORDS,
  WIRE_WAY,
  referenceLabel,
  stepRefusal,
  type PayWay,
} from "../../lib/payment-words";
import { getEntityProfile } from "../../lib/preferences";
import { today } from "../../components/command-sheet";
import { usePrimaryBook } from "../../lib/finance";
import {
  listCashAccounts,
  listContacts,
  listOpenItems,
  preparePayload,
  runV2Command,
  type OpenItem,
} from "../../lib/payments";
import { DateField } from "../../components/date-field";
import { SearchPicker } from "../../components/search-picker";
import { ScreenShell } from "../../components/shell";
import { RecordSkeleton, RowsSkeleton } from "../../components/skeletons";
import { Choices, Wizard, WizardReview } from "../../components/wizard";
import { answered, useEntryKey } from "../../lib/attempt-key";
import {
  HandFields,
  NO_HAND,
  handLacks,
  handReference,
  type Hand,
} from "../paying/HandFields";

const MONEY_RE = /^-?\d+(\.\d{1,4})?$/;

type StepKey = "who" | "what" | "how" | "from" | "check";

/** The step a refusal is about, when it names one. */
function stepOf(error: unknown): StepKey | null {
  const text = `${error instanceof ApiError ? (error.code ?? "") : ""} ${
    error instanceof Error ? error.message : ""
  }`;
  if (/item_open_amount|item_not_open|currency_mismatch/.test(text))
    return "what";
  if (/paid_by|cheque_number|paid_reference|beneficiary|payee_/.test(text))
    return "how";
  if (/period_closed/i.test(text)) return "from";
  return null;
}

/** A few to see at once; more are searched. */
const A_FEW = 7;

/** One of a list that may be short or long. */
function OneOf({
  label,
  placeholder,
  options,
  value,
  onChange,
}: {
  label: string;
  placeholder: string;
  options: { value: string; label: string; detail?: string }[];
  value: string;
  onChange: (value: string) => void;
}): React.JSX.Element {
  return options.length <= A_FEW ? (
    <Choices options={options} value={value} onChange={onChange} />
  ) : (
    <SearchPicker
      label={label}
      placeholder={placeholder}
      value={value}
      options={options.map(({ detail, ...option }) => ({
        ...option,
        subtitle: detail,
      }))}
      onChange={onChange}
    />
  );
}

/** The bills ticked, and an amount once one is typed: all that is open until
 * then. */
type Picked = Record<string, { amount?: string; picked: boolean }>;
const amountOf = (item: OpenItem, picked: Picked): string =>
  picked[item.open_item_id]?.amount ?? item.open_amount;

/** The account a bank file would pay, or why it cannot: the one the bills name,
 * else the only one the vendor has whose number is stored. */
function filePayee(
  bills: readonly OpenItem[],
  payees: { data?: Beneficiary[]; isLoading: boolean; error: Error | null },
): { payee: Beneficiary | null; problem: string | null; canAdd: boolean } {
  const no = (problem: string | null, canAdd = false) => ({
    payee: null,
    problem,
    canAdd,
  });
  if (payees.isLoading) return no(null);
  if (payees.error) return no("Couldn’t check the bank details");
  const named = [
    ...new Set(bills.flatMap((bill) => bill.beneficiary_id ?? [])),
  ];
  if (named.length > 1) return no("These bills name different accounts");
  const all = payees.data ?? [];
  const own = all.find((each) => each.beneficiary_id === named[0]);
  if (own && own.details_stored !== false)
    return { payee: own, problem: null, canAdd: false };
  const stored = all.filter(
    (each) =>
      each.details_stored !== false && each.currency === bills[0]?.currency,
  );
  if (stored.length === 1)
    return { payee: stored[0]!, problem: null, canAdd: false };
  if (stored.length > 1) return no("The bill names no account");
  return own
    ? no("Account number not stored", true)
    : no("No bank details", true);
}

export function PreparePaymentScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const qc = useQueryClient();
  const params = useLocalSearchParams<{ party?: string; open_item?: string }>();
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;

  const [partyId, setPartyId] = useState<string | null>(params.party ?? null);
  const [picked, setPicked] = useState<Picked>(
    params.open_item ? { [params.open_item]: { picked: true } } : {},
  );
  // From a bill the vendor is known: that question is only gone back to.
  const [step, setStep] = useState<StepKey>(params.party ? "what" : "who");
  const [chosenFunding, setFundingAccountId] = useState("");
  const [valueDate, setValueDate] = useState(() => today());
  const [chosenWay, setWay] = useState<PayWay | null>(null);
  const [hand, setHand] = useState<Hand>(NO_HAND);

  const contacts = useQuery({
    queryKey: [...workspaceKeys.contacts(tenant), "VENDOR"],
    queryFn: ({ signal }) => listContacts("VENDOR", { signal }),
    staleTime: stale.accounts,
  });
  const vendors = (contacts.data?.items ?? []).filter((c) => c.party_id);

  const openItems = useQuery({
    queryKey: [
      ...workspaceKeys.payments(tenant),
      "open-items",
      partyId ?? "none",
    ],
    enabled: !!partyId,
    queryFn: ({ signal }) =>
      listOpenItems(
        { party_id: partyId, lifecycle: "OPEN", bookId },
        { signal },
      ),
    staleTime: stale.feed,
  });
  const items = (openItems.data?.items ?? []).filter(
    (i) => i.hold_state.toUpperCase() === "NONE",
  );

  const pickedItems = items.filter((i) => picked[i.open_item_id]?.picked);
  const targets = pickedItems
    .map((i) => ({
      open_item_id: i.open_item_id,
      amount: amountOf(i, picked).trim(),
    }))
    .filter((target) => MONEY_RE.test(target.amount));
  const cashAccounts = useQuery({
    queryKey: workspaceKeys.cashAccounts(tenant, bookId),
    queryFn: ({ signal }) => listCashAccounts(bookId, { signal }),
    staleTime: stale.accounts,
  });
  const funding = cashAccounts.data ?? [];
  // With one account to pay from there is nothing to choose.
  const fundingAccountId =
    chosenFunding || (funding.length === 1 ? funding[0]!.account_id : "");

  // Only a file sends money to an account.
  const payees = useQuery({
    queryKey: [...workspaceKeys.contacts(tenant), "payees", partyId ?? "none"],
    enabled: !!partyId,
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listBeneficiaries(partyId!, { signal }),
  });
  const profile = useQuery({
    queryKey: workspaceKeys.entityProfile(tenant),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getEntityProfile({ signal }),
  });
  const currency = pickedItems[0]?.currency ?? null;
  const { payee, problem, canAdd } = filePayee(pickedItems, payees);
  // A bank file holds only the books' own currency.
  const fileFits =
    !currency ||
    !profile.data?.functional_currency ||
    profile.data.functional_currency === currency;
  const way: PayWay | null = !fileFits
    ? "self"
    : payees.isLoading
      ? null
      : payee
        ? (chosenWay ?? "file")
        : "self";
  const lacks = way === "self" ? handLacks(hand) : null;

  const canSubmit =
    !!partyId &&
    !!bookId &&
    !!fundingAccountId &&
    !!valueDate &&
    way !== null &&
    lacks === null &&
    targets.length === pickedItems.length &&
    targets.length > 0;

  const entry = useEntryKey("payments.prepare");
  const submit = useMutation({
    mutationFn: async () =>
      runV2Command(
        "payments.prepare",
        preparePayload({
          party_id: partyId!,
          book_id: bookId!,
          targets,
          funding_account_id: fundingAccountId,
          value_date: valueDate,
          pay:
            way === "file"
              ? {
                  connector: WIRE_WAY.file,
                  beneficiary_id: payee!.beneficiary_id,
                }
              : {
                  connector: WIRE_WAY.self,
                  paid_by: hand.paidBy!,
                  paid_reference: handReference(hand),
                },
        }),
        {
          bookId,
          entry: entry.key(),
          recovery: {
            back: "/payments/prepare",
            open: (route) => router.push(route as never),
          },
        },
      ),
    onSuccess: (out) => {
      entry.settle();
      void qc.invalidateQueries({ queryKey: workspaceKeys.payments(tenant) });
      void qc.invalidateQueries({
        queryKey: [...workspaceKeys.tenant(tenant), "approvals"],
      });
      void qc.invalidateQueries({ queryKey: workspaceKeys.needsYou(tenant) });
      const intentId =
        typeof out.result.intent_id === "string" ? out.result.intent_id : null;
      router.replace(
        (intentId
          ? `/payments/approve?intent=${intentId}`
          : "/payments") as never,
      );
    },
    onError: (e) => {
      entry.settle(e);
      const about = stepOf(e);
      if (about) setStep(about);
    },
  });

  if (!bookId)
    return (
      <ScreenShell title="Prepare a payment">
        {book.isLoading ? (
          <RecordSkeleton label="Opening the books" />
        ) : (
          <EmptyState icon="book" title="No active book" />
        )}
      </ScreenShell>
    );

  const failed = (error: Error | null) =>
    error ? <Notice tone="danger">{queryError(error)}</Notice> : null;

  const who = contacts.isLoading ? (
    <RowsSkeleton label="Loading vendors" />
  ) : contacts.error ? (
    failed(contacts.error)
  ) : vendors.length === 0 ? (
    <EmptyState icon="vendors" title="No vendors yet" />
  ) : (
    <OneOf
      label="Vendor"
      placeholder="Choose a vendor"
      options={vendors.map((v) => ({ value: v.party_id!, label: v.name }))}
      value={partyId ?? ""}
      onChange={(next) => {
        if (next === partyId) return;
        setPartyId(next);
        setPicked({});
        setWay(null);
      }}
    />
  );

  const what = openItems.isLoading ? (
    <RowsSkeleton label="Loading bills" />
  ) : openItems.error ? (
    failed(openItems.error)
  ) : items.length === 0 ? (
    <EmptyState icon="receipt" title="Nothing open" />
  ) : (
    <View style={{ gap: 10 }}>
      {items.map((item) => {
        const sel = picked[item.open_item_id];
        const on = sel?.picked ?? false;
        const amount = amountOf(item, picked);
        return (
          <View key={item.open_item_id} style={{ gap: 10 }}>
            <Choice
              icon="receipt"
              title={item.document_number}
              subtitle={[
                formatAmount(item.open_amount, item.currency),
                item.due_date ? `Due ${shortDate(item.due_date)}` : null,
              ]
                .filter(Boolean)
                .join(" · ")}
              selected={on}
              onPress={() =>
                setPicked((p) => ({
                  ...p,
                  [item.open_item_id]: { ...sel, picked: !on },
                }))
              }
            />
            {on ? (
              <FormField label={`Amount to pay (${item.currency})`}>
                <TextField
                  accessibilityLabel={`Amount for ${item.document_number ?? "this bill"}`}
                  inputMode="decimal"
                  placeholder="0.0000"
                  value={amount}
                  invalid={!MONEY_RE.test(amount.trim())}
                  onChangeText={(v) =>
                    setPicked((p) => ({
                      ...p,
                      [item.open_item_id]: { amount: v, picked: true },
                    }))
                  }
                />
              </FormField>
            ) : null}
          </View>
        );
      })}
    </View>
  );

  const how =
    fileFits && payees.isLoading ? (
      <RowsSkeleton label="Checking the bank details" rows={2} />
    ) : (
      <>
        <View style={{ gap: 10 }}>
          {fileFits ? (
            <Choice
              icon="documents"
              title={WAY_WORDS.file.title}
              subtitle={problem ?? WAY_WORDS.file.next}
              disabled={!payee}
              selected={way === "file"}
              onPress={() => setWay("file")}
            />
          ) : null}
          {fileFits && canAdd ? (
            <Button
              variant="ghost"
              size="sm"
              icon="plus"
              onPress={() => router.push(`/contacts/${partyId}` as never)}
            >
              Add bank details
            </Button>
          ) : null}
          <Choice
            icon="wallet"
            title={WAY_WORDS.self.title}
            subtitle={WAY_WORDS.self.next}
            selected={way === "self"}
            onPress={() => setWay("self")}
          />
        </View>
        {way === "self" ? (
          <View>
            <HandFields value={hand} onChange={setHand} />
            {lacks ? (
              <NText variant="small" color={colors.textSecondary}>
                Still needed: {lacks}
              </NText>
            ) : null}
          </View>
        ) : way === "file" && payee ? (
          <Kv
            label="Pay to"
            value={`${payee.label} · ${payee.account_display}`}
          />
        ) : null}
      </>
    );

  const account = funding.find((a) => a.account_id === fundingAccountId);
  const from = (
    <>
      {cashAccounts.isLoading ? (
        <RowsSkeleton label="Loading accounts" rows={2} />
      ) : cashAccounts.error ? (
        failed(cashAccounts.error)
      ) : funding.length === 0 ? (
        <EmptyState icon="bank" title="No account to pay from yet" />
      ) : funding.length === 1 ? (
        <Kv label="Account" value={funding[0]!.cash_key} />
      ) : (
        <OneOf
          label="Account"
          placeholder="Choose an account"
          options={funding.map((a) => ({
            value: a.account_id,
            label: a.cash_key,
            detail: a.currency,
          }))}
          value={fundingAccountId}
          onChange={setFundingAccountId}
        />
      )}
      <FormField label="Pay date">
        <DateField
          value={valueDate}
          placeholder="Pick a date"
          onChange={setValueDate}
        />
      </FormField>
    </>
  );

  return (
    <Wizard
      title="Prepare a payment"
      step={step}
      onStep={(next) => {
        // What was refused has been read, and may be put right by now.
        submit.reset();
        setStep(next as StepKey);
      }}
      finish={{ label: "Prepare payment", onPress: () => submit.mutate() }}
      pending={submit.isPending}
      error={submit.error ? stepRefusal(submit.error) : null}
      errorTone={answered(submit.error) ? "danger" : "warning"}
      steps={[
        {
          key: "who",
          title: "Who are you paying?",
          content: who,
          ready: !!partyId,
        },
        {
          key: "what",
          title: "Which bills?",
          content: what,
          ready: targets.length > 0 && targets.length === pickedItems.length,
        },
        {
          key: "how",
          title: "How will it be paid?",
          content: how,
          ready: way !== null && lacks === null,
        },
        {
          key: "from",
          title:
            funding.length === 1
              ? "When will it be paid?"
              : "From which account, and when?",
          content: from,
          ready: !!fundingAccountId && !!valueDate,
        },
        {
          key: "check",
          title: "Is this right?",
          ready: canSubmit,
          content: (
            <WizardReview
              onEdit={(next) => setStep(next as StepKey)}
              disabled={submit.isPending}
              groups={[
                {
                  step: "who",
                  title: "Vendor",
                  rows: [
                    {
                      label: "Name",
                      value:
                        vendors.find((v) => v.party_id === partyId)?.name ??
                        // One the list does not reach: its bill brought it.
                        (partyId ? "The vendor of these bills" : null),
                    },
                  ],
                },
                {
                  step: "what",
                  title: "Bills",
                  rows: pickedItems.map((item) => ({
                    label: item.document_number,
                    value: formatAmount(amountOf(item, picked), item.currency),
                  })),
                },
                {
                  step: "how",
                  title: "How it’s paid",
                  rows:
                    way === "file"
                      ? [
                          { label: "Paid", value: WAY_WORDS.file.fact },
                          {
                            label: "Pay to",
                            value:
                              payee &&
                              `${payee.label} · ${payee.account_display}`,
                          },
                        ]
                      : [
                          {
                            label: "Paid by",
                            value:
                              hand.paidBy && PAID_BY_WORDS[hand.paidBy].label,
                          },
                          {
                            label: referenceLabel(hand.paidBy),
                            value: handReference(hand),
                          },
                        ],
                },
                {
                  step: "from",
                  title: "Pay from",
                  rows: [
                    { label: "Account", value: account?.cash_key },
                    {
                      label: "Pay date",
                      value: valueDate && shortDate(valueDate),
                    },
                  ],
                },
              ]}
            />
          ),
        },
      ]}
    />
  );
}

export default PreparePaymentScreen;
