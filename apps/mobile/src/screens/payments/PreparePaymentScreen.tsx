//! screen.payment-prepare (native) — "Prepare a payment" (decision, preparer
//! role). Vendor → bills → who it is paid to → how → the account it leaves.
//! Submits `payments.prepare` (book-scoped via x-book-id) then hands off to
//! the approver's queue — a preparer can never approve their own payment.

import React, { useState } from "react";
import { ScrollView, View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useMutation, useQuery } from "@tanstack/react-query";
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
import { listBeneficiaries } from "../../lib/contacts";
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
} from "../../lib/payments";
import { DateField } from "../../components/date-field";
import { ScreenShell } from "../../components/shell";
import { useEntryKey } from "../../lib/attempt-key";

const MONEY_RE = /^-?\d+(\.\d{1,4})?$/;

export function PreparePaymentScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const params = useLocalSearchParams<{ party?: string; open_item?: string }>();
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;

  const [partyId, setPartyId] = useState<string | null>(params.party ?? null);
  const [picked, setPicked] = useState<
    Record<string, { amount: string; picked: boolean }>
  >(
    params.open_item
      ? { [params.open_item]: { amount: "", picked: true } }
      : {},
  );
  const [chosenFunding, setFundingAccountId] = useState("");
  const [valueDate, setValueDate] = useState(() => today());
  const [chosenWay, setWay] = useState<PayWay | null>(null);
  const [submitError, setSubmitError] = useState<string | null>(null);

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
  const beneficiaryIds = [
    ...new Set(pickedItems.map((i) => i.beneficiary_id).filter(Boolean)),
  ];
  const beneficiaryId = beneficiaryIds.length === 1 ? beneficiaryIds[0]! : null;
  const beneficiaryMixed = beneficiaryIds.length > 1;
  const targets = pickedItems
    .filter((i) => {
      const amount = picked[i.open_item_id]?.amount;
      return !!amount && MONEY_RE.test(amount.trim());
    })
    .map((i) => ({
      open_item_id: i.open_item_id,
      amount: picked[i.open_item_id]!.amount.trim(),
    }));
  const cashAccounts = useQuery({
    queryKey: workspaceKeys.cashAccounts(tenant, bookId),
    queryFn: ({ signal }) => listCashAccounts(bookId, { signal }),
    staleTime: stale.accounts,
  });
  const funding = cashAccounts.data ?? [];
  // With one account to pay from there is nothing to choose.
  const fundingAccountId =
    chosenFunding || (funding.length === 1 ? funding[0]!.account_id : "");

  // Both ways need the payee's stored account; only a file sends money to it.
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
  const payee = payees.data?.find((p) => p.beneficiary_id === beneficiaryId);
  const payeeGone = !!beneficiaryId && !!payees.data && !payee;
  const currency = pickedItems[0]?.currency ?? null;
  // A bank file holds only the books' own currency.
  const fileFits =
    !currency ||
    !profile.data?.functional_currency ||
    profile.data.functional_currency === currency;
  const way: PayWay | null = !fileFits
    ? "self"
    : (chosenWay ??
      (payees.isLoading ? null : payee?.account_display ? "file" : "self"));

  const canSubmit =
    !!partyId &&
    !!bookId &&
    !!beneficiaryId &&
    !beneficiaryMixed &&
    !!fundingAccountId &&
    !!valueDate &&
    way !== null &&
    !payeeGone &&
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
          beneficiary_id: beneficiaryId!,
          funding_account_id: fundingAccountId,
          value_date: valueDate,
          connector: WIRE_WAY[way!],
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
                setPartyId(v.party_id!);
                setPicked({});
              }}
              style={{ marginTop: 6 }}
            />
          ))}
          {!contacts.isLoading && !contacts.error && vendors.length === 0 ? (
            <EmptyState icon="vendors" title="No vendors yet" />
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
                          amount: sel?.amount ?? item.open_amount,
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
                      value={sel?.amount ?? item.open_amount}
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
            {beneficiaryMixed ? (
              <Notice tone="warning" style={{ marginTop: 10 }}>
                These bills are paid to different bank accounts. Pay them
                separately.
              </Notice>
            ) : null}
            {pickedItems.some((i) => !i.beneficiary_id) ? (
              <Notice
                tone="warning"
                style={{ marginTop: 10 }}
                action={
                  <Button
                    variant="ghost"
                    size="sm"
                    onPress={() => router.push(`/contacts/${partyId}` as never)}
                  >
                    Open the vendor
                  </Button>
                }
              >
                A bill names no bank account to pay into.
              </Notice>
            ) : null}
          </CardShell>
        ) : null}

        {partyId && pickedItems.length > 0 && !beneficiaryMixed ? (
          <CardShell icon="payments" title="How to pay">
            {payeeGone ? (
              <Notice tone="warning">
                {stepRefusal(new Error("beneficiary_inactive"))}
              </Notice>
            ) : null}
            {payee ? (
              <Kv
                label="Pay to"
                value={`${payee.label} · ${payee.account_display}`}
              />
            ) : null}
            {(fileFits ? (["file", "self"] as const) : (["self"] as const)).map(
              (each) => (
                <Choice
                  key={each}
                  icon={each === "file" ? "documents" : "bank"}
                  title={WAY_WORDS[each].title}
                  subtitle={WAY_WORDS[each].next}
                  selected={way === each}
                  onPress={() => setWay(each)}
                  style={{ marginTop: 6 }}
                />
              ),
            )}
          </CardShell>
        ) : null}

        {partyId ? (
          <CardShell icon="bank" title="Pay from">
            <FormField label="Bank account">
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
      </View>
    );
  })();

  return (
    <ScreenShell route="/payments" title="Prepare a payment" scroll={false}>
      <ScrollView
        contentContainerStyle={{ paddingBottom: 16 }}
        showsVerticalScrollIndicator={false}
      >
        {content}
      </ScrollView>
    </ScreenShell>
  );
}

export default PreparePaymentScreen;
