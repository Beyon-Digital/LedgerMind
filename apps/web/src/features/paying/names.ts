//! Who a payment is to, which bills it pays and the bank account it names, in
//! words. A payment carries only ids; each has a read of its own that can name
//! it. A name that cannot be read is left out: an id is never shown in its place.

import { useQueries, useQuery } from "@tanstack/react-query";

import { workspaceKeys, stale } from "../../lib/query";
import { getParty, listBeneficiaries, suiteKeys } from "../suite/api";
import { getOpenItem, getPaymentIntent, type PaymentIntent } from "../payments/paymentsLib";

const known = (ids: ReadonlyArray<string | null | undefined>): string[] => [
  ...new Set(ids.filter((id): id is string => !!id)),
];

/** Names by party id. */
export function useVendorNames(
  partyIds: ReadonlyArray<string | null | undefined>,
): ReadonlyMap<string, string> {
  const ids = known(partyIds);
  return useQueries({
    queries: ids.map((id) => ({
      queryKey: suiteKeys.party(id),
      queryFn: ({ signal }: { signal: AbortSignal }) => getParty(id, { signal }),
      staleTime: stale.accounts,
      retry: false,
    })),
    combine: (results) =>
      new Map(
        results.flatMap((result, at) => {
          const name = result.data?.display_name?.trim();
          return name ? [[ids[at]!, name] as const] : [];
        }),
      ),
  });
}

/** The payments behind a list of approvals, by intent id. */
export function useIntents(
  intentIds: ReadonlyArray<string | null | undefined>,
): ReadonlyMap<string, PaymentIntent> {
  const ids = known(intentIds);
  return useQueries({
    queries: ids.map((id) => ({
      queryKey: workspaceKeys.paymentIntent(id),
      queryFn: ({ signal }: { signal: AbortSignal }) => getPaymentIntent(id, { signal }),
      staleTime: stale.feed,
      retry: false,
    })),
    combine: (results) =>
      new Map(
        results.flatMap((result) =>
          result.data ? [[result.data.intent_id, result.data] as const] : [],
        ),
      ),
  });
}

/** Bill numbers by open item id. */
export function useBillNumbers(
  openItemIds: ReadonlyArray<string | null | undefined>,
  bookId: string | null | undefined,
): ReadonlyMap<string, string> {
  const ids = known(openItemIds);
  return useQueries({
    queries: ids.map((id) => ({
      queryKey: [...workspaceKeys.tenant(), "money-out", "open-item", id],
      queryFn: ({ signal }: { signal: AbortSignal }) => getOpenItem(id, bookId ?? null, { signal }),
      staleTime: stale.accounts,
      retry: false,
    })),
    combine: (results) =>
      new Map(
        results.flatMap((result, at) => {
          const number = result.data?.document_number?.trim();
          return number ? [[ids[at]!, number] as const] : [];
        }),
      ),
  });
}

/** The vendor's bank account as the server masks it: "Main ****1234". */
export function useBankAccountWords(
  partyId: string | null | undefined,
  beneficiaryId: string | null | undefined,
): string | null {
  const accounts = useQuery({
    queryKey: suiteKeys.beneficiaries(partyId ?? "none"),
    queryFn: ({ signal }) => listBeneficiaries(partyId!, { signal }),
    staleTime: stale.accounts,
    enabled: !!partyId && !!beneficiaryId,
    retry: false,
  });
  const account = accounts.data?.find((one) => one.beneficiary_id === beneficiaryId);
  if (!account) return null;
  return [account.label, account.account_display].filter(Boolean).join(" · ");
}

/** What a payment is called when its vendor cannot be read. */
export const paidTo = (name: string | undefined): string => (name ? `Pay ${name}` : "Payment");
export const billName = (number: string | undefined): string => number ?? "Bill";
