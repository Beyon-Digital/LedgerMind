//! Pieces the payment run screens share.

import { useQuery } from "@tanstack/react-query";
import type { PaymentRunCandidate, VendorTotal } from "@finops/api-client";
import { TriangleAlert } from "@finops/ui/icons";
import { SectionTitle } from "@finops/ui/primitives";

import { getCapabilityScope } from "../../lib/preferences";
import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { money, payments } from "./words";

export const runKeys = {
  all: (tenant: string) => [...workspaceKeys.tenant(tenant), "payment-runs"] as const,
  candidates: (tenant: string) => [...runKeys.all(tenant), "candidates"] as const,
  list: (tenant: string) => [...runKeys.all(tenant), "list"] as const,
  waiting: (tenant: string) => [...runKeys.all(tenant), "waiting"] as const,
  run: (tenant: string, runId: string) => [...runKeys.all(tenant), "run", runId] as const,
};

/** Whether the person may do a step. Until it is known the step is offered and
 * the server decides. */
export function useMay(): (capability: string) => boolean {
  const tenant = useActiveTenant();
  const scope = useQuery({
    queryKey: workspaceKeys.capabilities(tenant),
    queryFn: ({ signal }) => getCapabilityScope({ signal }),
    staleTime: stale.tenants,
  });
  return (capability) => scope.data?.granted_capabilities.includes(capability) ?? true;
}

type Payee = Pick<
  PaymentRunCandidate,
  "party_name" | "payee_account" | "payee_name" | "payee_name_differs"
>;

/** The account and the name the bank file states for a payee. A name that is
 * the vendor's own needs no second mention; another one is said plainly. */
export function PayeeWords({ payee }: { payee: Payee }): React.JSX.Element | null {
  const { payee_account: account, payee_name: name } = payee;
  if (!account && !name) return null;
  return (
    <span className="flex min-w-0 flex-col gap-1">
      <span className="break-words text-sm text-text-2">
        {["To", name, account].filter(Boolean).join(" ")}
      </span>
      {name && payee.payee_name_differs ? (
        <span className="flex items-start gap-1 text-sm font-medium text-text">
          <TriangleAlert aria-hidden="true" className="mt-px size-4 shrink-0 stroke-icon" />
          <span className="min-w-0 break-words">This name isn’t the vendor’s</span>
        </span>
      ) : null}
    </span>
  );
}

/** What each vendor gets. */
export function VendorTotals({
  vendors,
  currency,
}: {
  vendors: readonly VendorTotal[];
  currency: string;
}): React.JSX.Element {
  return (
    <section
      aria-label="Totals per vendor"
      className="min-w-0 rounded-card border border-border bg-surface p-4"
    >
      <SectionTitle icon="customers" className="mb-3">
        Vendors
      </SectionTitle>
      <ul className="m-0 flex list-none flex-col p-0">
        {vendors.map((vendor) => (
          <li
            key={vendor.party_id}
            className="flex items-start justify-between gap-3 border-t border-border py-2 first:border-t-0"
          >
            <span className="flex min-w-0 flex-col">
              <span className="break-words text-sm font-medium text-text">{vendor.party_name}</span>
              <span className="text-xs text-text-3">{payments(vendor.count)}</span>
            </span>
            <span className="shrink-0 text-sm font-medium tabular-nums text-text">
              {money(vendor.total, currency)}
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}
