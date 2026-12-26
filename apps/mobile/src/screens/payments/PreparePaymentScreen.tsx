//! screen.payment-prepare (native) — "Prepare a payment" (decision, preparer
//! role). Vendor → bills → how, and to which account or by what → the account it
//! leaves. A bank file needs a payee whose details are stored; a person paying it
//! themselves needs none, and says how.
//! Submits `payments.prepare` (book-scoped via x-book-id) then hands off to
//! the approver's queue — a preparer can never approve their own payment.

import React, { useState } from "react";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  CardShell,
  Choice,
  EmptyState,
  FormField,
  Kv,
  NText,
  Notice,
  RowSkeleton,
  TextField,
  useTheme,
} from "@finops/ui-native";

import { stale, workspaceKeys } from "../../lib/query";
import { shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { listBeneficiaries, type Beneficiary } from "../../lib/contacts";
import {
  WAY_WORDS,
  WIRE_WAY,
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
import { ScreenShell } from "../../components/shell";
import { useEntryKey } from "../../lib/attempt-key";
import {
  HandFields,
  NO_HAND,
  handLacks,
  handReference,
  type Hand,
} from "../paying/HandFields";

const MONEY_RE = /^-?\d+(\.\d{1,4})?$/;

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
  // From a bill the vendor is known: the others wait until asked for.
  const [anyVendor, setAnyVendor] = useState(!params.party);
  const [chosenFunding, setFundingAccountId] = useState("");
  const [valueDate, setValueDate] = useState(() => today());
  const [chosenWay, setWay] = useState<PayWay | null>(null);
  const [hand, setHand] = useState<Hand>(NO_HAND);
  const [submitError, setSubmitError] = useState<string | null>(null);

  const contacts = useQuery({
    queryKey: [...workspaceKeys.contacts(tenant), "VENDOR"],
    queryFn: ({ signal }) => listContacts("VENDOR", { signal }),
    staleTime: stale.accounts,
  });
  const everyVendor = (contacts.data?.items ?? []).filter((c) => c.party_id);
  const known = everyVendor.filter((c) => c.party_id === partyId);
  const vendors = anyVendor || known.length === 0 ? everyVendor : known;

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
      setSubmitError(null);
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
      setSubmitError(stepRefusal(e));
    },
  });

  const content = (() => {
    if (book.isLoading) return <RowSkeleton />;
    if (!bookId)
      return (
        <CardShell>
          <EmptyState icon="book" title="No active book" />
        </CardShell>
      );
    return (
      <View style={{ gap: 14 }}>
        {submitError ? (
          <Notice tone="danger" title="Not prepared">
            {submitError}
          </Notice>
        ) : null}

        <CardShell icon="vendors" title="Vendor">
          {contacts.isLoading ? <RowSkeleton /> : null}
          {contacts.error ? (
            <NText variant="small" color={colors.dangerDefault}>
              {contacts.error.message}
            </NText>
          ) : null}
          {vendors.map((v) => (
            <Choice
              key={v.party_id!}
              initials={v.name.slice(0, 2)}
              title={v.name}
              selected={partyId === v.party_id}
              onPress={() => {
                if (v.party_id === partyId) return;
                setPartyId(v.party_id!);
                setPicked({});
                setWay(null);
              }}
              style={{ marginTop: 6 }}
            />
          ))}
          {!contacts.isLoading && !contacts.error && vendors.length === 0 ? (
            <EmptyState icon="vendors" title="No vendors yet" />
          ) : null}
          {vendors.length < everyVendor.length ? (
            <Button
              variant="ghost"
              size="sm"
              style={{ marginTop: 6 }}
              onPress={() => setAnyVendor(true)}
            >
              Another vendor
            </Button>
          ) : null}
        </CardShell>

        {partyId ? (
          <CardShell icon="receipt" title="Bills to pay">
            {openItems.isLoading ? <RowSkeleton /> : null}
            {openItems.error ? (
              <NText variant="small" color={colors.dangerDefault}>
                {openItems.error.message}
              </NText>
            ) : null}
            {!openItems.isLoading && !openItems.error && items.length === 0 ? (
              <EmptyState icon="receipt" title="Nothing open" />
            ) : null}
            {items.map((item) => {
              const sel = picked[item.open_item_id];
              const on = sel?.picked ?? false;
              return (
                <View key={item.open_item_id} style={{ marginTop: 8, gap: 6 }}>
                  <Choice
                    icon="receipt"
                    title={item.document_number}
                    subtitle={
                      item.due_date
                        ? `Due ${shortDate(item.due_date)}`
                        : undefined
                    }
                    selected={on}
                    onPress={() =>
                      setPicked((p) => ({
                        ...p,
                        [item.open_item_id]: {
                          ...sel,
                          picked: !on,
                        },
                      }))
                    }
                  />
                  {on ? (
                    <TextField
                      accessibilityLabel={`Amount for ${item.document_number ?? "this bill"}`}
                      inputMode="decimal"
                      placeholder="0.0000"
                      value={amountOf(item, picked)}
                      onChangeText={(v) =>
                        setPicked((p) => ({
                          ...p,
                          [item.open_item_id]: { amount: v, picked: true },
                        }))
                      }
                    />
                  ) : null}
                </View>
              );
            })}
          </CardShell>
        ) : null}

        {partyId && pickedItems.length > 0 ? (
          <CardShell icon="payments" title="How it’s paid">
            {fileFits ? (
              <Choice
                icon="documents"
                title={WAY_WORDS.file.title}
                subtitle={problem ?? WAY_WORDS.file.next}
                disabled={!payee}
                selected={way === "file"}
                onPress={() => setWay("file")}
                style={{ marginTop: 6 }}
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
              style={{ marginTop: 6 }}
            />
            <View style={{ marginTop: 14 }}>
              {way === "self" ? (
                <HandFields value={hand} onChange={setHand} />
              ) : way === "file" && payee ? (
                <Kv
                  label="Pay to"
                  value={`${payee.label} · ${payee.account_display}`}
                />
              ) : null}
            </View>
          </CardShell>
        ) : null}

        {partyId ? (
          <CardShell icon="bank" title="Pay from">
            <FormField label="Account">
              <View style={{ gap: 6 }}>
                {funding.map((a) => (
                  <Choice
                    key={a.cash_account_id}
                    icon="bank"
                    title={a.cash_key}
                    subtitle={a.currency}
                    selected={fundingAccountId === a.account_id}
                    onPress={() => setFundingAccountId(a.account_id)}
                  />
                ))}
              </View>
            </FormField>
            {funding.length === 0 && !cashAccounts.isLoading ? (
              <NText variant="small" color={colors.textTertiary}>
                No account to pay from yet.
              </NText>
            ) : null}
            <FormField label="Pay date">
              <DateField
                value={valueDate}
                placeholder="Pick a date"
                onChange={setValueDate}
              />
            </FormField>
          </CardShell>
        ) : null}

        {partyId ? (
          <Button
            block
            size="lg"
            disabled={!canSubmit || submit.isPending}
            loading={submit.isPending}
            onPress={() => submit.mutate()}
          >
            Prepare payment
          </Button>
        ) : null}
        {partyId && pickedItems.length > 0 && lacks ? (
          <NText variant="caption" color={colors.warningDefault}>
            Still needed: {lacks}
          </NText>
        ) : null}
      </View>
    );
  })();

  return (
    <ScreenShell route="/payments" title="Prepare a payment">
      {content}
    </ScreenShell>
  );
}

export default PreparePaymentScreen;
