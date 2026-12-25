//! What an issued document froze about India's tax: who owed its GST, and the
//! tax withheld or collected. Nothing shows for a document with neither, or
//! outside India.

import { useQuery } from "@tanstack/react-query";
import {
  formatAmount,
  indiaTaxApi,
  ratePercent,
  rateSourceWords,
  type DocumentWithholding,
} from "@finops/api-client";
import { SectionTitle } from "@finops/ui/primitives";

import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { useIndia } from "../india/useIndia";

function Withheld({
  withheld,
  currency,
}: {
  withheld: DocumentWithholding;
  currency: string;
}): React.JSX.Element {
  const deducted = withheld.direction === "DEDUCT";
  const notes = [
    withheld.below_threshold ? "Below the threshold" : null,
    withheld.rate_source === "DEDUCTEE_KIND"
      ? null
      : rateSourceWords(withheld.rate_source, withheld.certificate_number),
  ].filter(Boolean);
  return (
    <div className="flex items-baseline justify-between gap-4 py-3">
      <dt className="flex min-w-0 flex-col gap-1 text-sm text-text-2">
        <span>
          {deducted ? "Tax withheld" : "Tax collected"}, section {withheld.section} ·{" "}
          {ratePercent(withheld.rate)} of {formatAmount(withheld.base, currency)}
        </span>
        {notes.length > 0 ? <span className="text-xs text-text-3">{notes.join(" · ")}</span> : null}
      </dt>
      <dd className="m-0 whitespace-nowrap text-right text-base tabular-nums text-text">
        {formatAmount(withheld.amount, currency)}
      </dd>
    </div>
  );
}

export function IssuedTax({
  headerId,
  currency,
}: {
  headerId: string;
  currency: string;
}): React.JSX.Element | null {
  const tenant = useActiveTenant();
  const { visible } = useIndia();
  const key = [...workspaceKeys.moneyDocument(headerId, tenant), "india"];
  const facts = useQuery({
    queryKey: [...key, "facts"],
    queryFn: ({ signal }) => indiaTaxApi.documentFacts(headerId, { signal }),
    staleTime: stale.accounts,
    enabled: visible,
  });
  const withheld = useQuery({
    queryKey: [...key, "withheld"],
    queryFn: ({ signal }) => indiaTaxApi.documentWithholding(headerId, { signal }),
    staleTime: stale.accounts,
    enabled: visible,
  });
  const title = facts.data?.facts?.document_title === "BILL_OF_SUPPLY" ? "Bill of supply" : null;
  const reverse = facts.data?.facts?.reverse_charge ?? false;
  if (!withheld.data && !reverse && !title) return null;
  return (
    <section aria-labelledby={`india-${headerId}`} className="flex flex-col gap-2">
      <SectionTitle id={`india-${headerId}`} icon="tax">
        Tax details
      </SectionTitle>
      <dl className="flex flex-col divide-y divide-border border-y border-border">
        {title ? (
          <div className="flex items-baseline justify-between gap-4 py-3">
            <dt className="text-sm text-text-2">Issued as</dt>
            <dd className="m-0 text-sm text-text">{title}</dd>
          </div>
        ) : null}
        {reverse ? (
          <div className="flex items-baseline justify-between gap-4 py-3">
            <dt className="text-sm text-text-2">Reverse charge</dt>
            <dd className="m-0 text-sm text-text">Applies</dd>
          </div>
        ) : null}
        {withheld.data ? <Withheld withheld={withheld.data} currency={currency} /> : null}
      </dl>
    </section>
  );
}
