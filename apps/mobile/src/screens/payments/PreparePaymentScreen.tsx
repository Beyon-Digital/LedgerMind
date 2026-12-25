//! screen.payment-prepare (native) — "Prepare a payment" (decision, preparer
//! role). Vendor → open items → funding account → value date → connector.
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
  NText,
  Notice,
  RowSkeleton,
  Segmented,
  TextField,
  useTheme,
} from "@finops/ui-native";

import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { usePrimaryBook } from "../../lib/finance";
import {
  commandErrorText,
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
  const [fundingAccountId, setFundingAccountId] = useState("");
  const [valueDate, setValueDate] = useState("");
  const [connector, setConnector] = useState<"SANDBOX" | "LIVE">("SANDBOX");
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

  const canSubmit =
    !!partyId &&
    !!bookId &&
    !!beneficiaryId &&
    !beneficiaryMixed &&
    !!fundingAccountId &&
    !!valueDate &&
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
          connector,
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
      setSubmitError(commandErrorText(e));
    },
  });

  const content = (() => {
    if (book.isLoading) return <RowSkeleton />;
    if (!bookId)
      return (
        <CardShell>
          <EmptyState
            icon="book"
            title="No active book"
            body="This workspace has no primary finance book, so payments can't be prepared."
          />
        </CardShell>
      );
    return (
      <View style={{ gap: 14 }}>
        {submitError ? (
          <Notice tone="danger" title="Not submitted">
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
            <EmptyState
              icon="vendors"
              title="No vendors yet"
              body="Add a vendor first."
            />
          ) : null}
        </CardShell>

        {partyId ? (
          <CardShell
            icon="receipt"
            title="Bills to pay"
            subtitle="Amounts default to the open balance — adjust before submitting."
          >
            {openItems.isLoading ? <RowSkeleton /> : null}
            {openItems.error ? (
              <NText variant="small" color={colors.dangerDefault}>
                {openItems.error.message}
              </NText>
            ) : null}
            {!openItems.isLoading && !openItems.error && items.length === 0 ? (
              <EmptyState
                icon="receipt"
                title="Nothing open"
                body="Every bill for this vendor is settled, written off or on hold."
              />
            ) : null}
            {items.map((item) => {
              const sel = picked[item.open_item_id];
              const on = sel?.picked ?? false;
              return (
                <View key={item.open_item_id} style={{ marginTop: 8, gap: 6 }}>
                  <Choice
                    icon="receipt"
                    title={item.document_number}
                    subtitle={`due ${item.due_date ?? "—"}`}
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
              <Notice
                tone="warning"
                title="Different beneficiaries"
                style={{ marginTop: 10 }}
              >
                The picked bills pay different beneficiaries — submit them as
                separate payments.
              </Notice>
            ) : null}
            {pickedItems.some((i) => !i.beneficiary_id) ? (
              <Notice
                tone="warning"
                title="Missing beneficiary"
                style={{ marginTop: 10 }}
              >
                A picked bill has no beneficiary on record — the payment can't
                be prepared.
              </Notice>
            ) : null}
          </CardShell>
        ) : null}

        {partyId ? (
          <CardShell icon="bank" title="Send from">
            <FormField label="Funding account">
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
                No cash accounts yet — treasury setup creates them.
              </NText>
            ) : null}
            <FormField label="Value date">
              <DateField
                value={valueDate}
                placeholder="Pick the value date"
                onChange={setValueDate}
              />
            </FormField>
            <FormField label="Connector">
              <Segmented
                options={[
                  {
                    value: "SANDBOX" as const,
                    label: "Sandbox",
                    icon: "shield",
                  },
                  { value: "LIVE" as const, label: "Live", icon: "send" },
                ]}
                value={connector}
                onChange={setConnector}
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
