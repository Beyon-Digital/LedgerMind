//! What every step of a payment shows: who it goes to, its bills by number, and
//! the check a person makes before approving.

import React from "react";
import { useQueries, useQuery } from "@tanstack/react-query";
import { formatAmount } from "@finops/api-client";
import { CardShell, Kv, Notice } from "@finops/ui-native";

import {
  paidHow,
  paidTo,
  referenceLabel,
  stateWords,
  wayOf,
  type PayWay,
  type PayeeShown,
} from "../../lib/payment-words";
import {
  getApproval,
  getOpenItem,
  parseTargets,
  type PaymentIntent,
} from "../../lib/payments";
import { stale, workspaceKeys } from "../../lib/query";
import { shortDate, useActiveTenant } from "../../lib/ui-hooks";

/** What the approver of this payment is shown. Read by the approval the payment
 * itself names, never one from a link. */
export function usePaymentApproval(intent: PaymentIntent | null | undefined) {
  const tenant = useActiveTenant();
  const approvalId = intent?.approval_id ?? null;
  return useQuery({
    queryKey: workspaceKeys.approval(approvalId ?? "none", tenant),
    enabled: approvalId !== null,
    staleTime: stale.feed,
    queryFn: ({ signal }) => getApproval(approvalId!, { signal }),
  });
}

/** Bill numbers by open item. One that cannot be read is left out: an id is
 * never shown in its place. */
export function useBillNumbers(
  openItemIds: readonly string[],
  bookId: string | null | undefined,
): ReadonlyMap<string, string> {
  const tenant = useActiveTenant();
  return useQueries({
    queries: openItemIds.map((id) => ({
      queryKey: [...workspaceKeys.payments(tenant), "open-item", id],
      staleTime: stale.accounts,
      retry: false,
      queryFn: ({ signal }: { signal: AbortSignal }) =>
        getOpenItem(id, bookId ?? null, { signal }),
    })),
    combine: (results) =>
      new Map(
        results.flatMap((result, at) => {
          const number = result.data?.document_number;
          return number ? [[openItemIds[at]!, number] as const] : [];
        }),
      ),
  });
}

/** The payment itself: how much, how, when, for which bills, where it stands. */
export function PaymentCard({
  intent,
  vendor,
}: {
  intent: PaymentIntent;
  vendor: string | null;
}): React.JSX.Element {
  const way = wayOf(intent.connector);
  const targets = parseTargets(intent.targets);
  const numbers = useBillNumbers(
    targets.map((target) => target.open_item_id),
    intent.book_id,
  );
  return (
    <CardShell icon="payments" title={paidTo(vendor)}>
      <Kv label="Amount" value={formatAmount(intent.total, intent.currency)} />
      <Kv label="How it’s paid" value={paidHow(intent)} />
      {intent.paid_reference ? (
        <Kv
          label={referenceLabel(intent.paid_by)}
          value={intent.paid_reference}
        />
      ) : null}
      <Kv label="Pay date" value={shortDate(intent.value_date)} />
      {targets.map((target) => (
        <Kv
          key={target.open_item_id}
          label={numbers.get(target.open_item_id) ?? "Bill"}
          value={formatAmount(target.amount, intent.currency)}
        />
      ))}
      <Kv label="Status" value={stateWords(intent.lifecycle, way)} />
    </CardShell>
  );
}

/** The account the money goes to and, for a bank file, the name it will state.
 * A name that is not the vendor's is said plainly. */
export function PayeeCheck({
  payee,
  way,
}: {
  payee: PayeeShown;
  way: PayWay;
}): React.JSX.Element | null {
  // By hand it goes to no account we know, and the vendor is already named.
  if (!payee.account) return null;
  return (
    <>
      <CardShell icon="bank" title="Pay to">
        {payee.vendor ? <Kv label="Vendor" value={payee.vendor} /> : null}
        <Kv label="Account" value={payee.account} />
        {way === "file" && payee.name ? (
          <Kv label="Name in the bank file" value={payee.name} />
        ) : null}
      </CardShell>
      {way === "file" && payee.name && payee.differs ? (
        <Notice tone="danger" title="This is not the vendor’s name">
          {payee.vendor
            ? `The bank file will pay ${payee.name}, not ${payee.vendor}.`
            : `The bank file will pay ${payee.name}.`}
        </Notice>
      ) : null}
    </>
  );
}
