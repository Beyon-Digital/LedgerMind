//! What became of the GST on an issued bill or vendor credit, line by line:
//! claimed as credit or added to the cost, and why. It was frozen when the
//! document was issued, so nothing here can be changed.

import { useQuery } from "@tanstack/react-query";
import { formatAmount, purchaseCredit, type IssuedCreditLine } from "@finops/api-client";
import { Button, InlineError, SectionTitle } from "@finops/ui/primitives";

import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { isNotFound } from "../firm/api";
import { whyWords } from "./PurchaseCredit";
import { useIndia } from "./useIndia";

/** Issued, it is too late for what a draft is told to do next. */
function issuedWhy({ why, input_credit }: IssuedCreditLine): string {
  if (why === "NO_SUPPLIER_INVOICE") return "Added to the cost: no supplier’s invoice was given.";
  if (why === "UNDECIDED" && input_credit?.eligibility !== "ELIGIBLE")
    return "Added to the cost: nobody said what was bought.";
  return whyWords(why, input_credit);
}

const isZero = (amount: string) => /^-?0*(\.0*)?$/.test(amount);

export function IssuedCredit({ headerId }: { headerId: string }): React.JSX.Element | null {
  const tenant = useActiveTenant();
  const { gst } = useIndia();
  const issued = useQuery({
    queryKey: [...workspaceKeys.moneyDocument(headerId, tenant), "issued-credit"],
    queryFn: ({ signal }) => purchaseCredit.issued(headerId, { signal }),
    staleTime: stale.accounts,
    enabled: gst !== null,
    retry: false,
  });
  if (issued.isError && !isNotFound(issued.error)) {
    return (
      <InlineError
        message="We couldn’t load what became of its GST."
        action={
          <Button size="compact" onClick={() => void issued.refetch()}>
            Try again
          </Button>
        }
      />
    );
  }
  // A bill with no GST on it has nothing to say.
  const taxed = issued.data?.lines.filter((line) => !isZero(line.tax)) ?? [];
  if (!issued.data || taxed.length === 0) return null;
  const { currency, claimed, to_cost } = issued.data;
  const money = (amount: string) => formatAmount(amount, currency);
  return (
    <section aria-labelledby="issued-credit" className="flex max-w-reading flex-col gap-2">
      <SectionTitle icon="tax" id="issued-credit">
        GST on this document
      </SectionTitle>
      <ul
        aria-labelledby="issued-credit"
        className="m-0 flex list-none flex-col border-t border-border p-0"
      >
        {taxed.map((line) => (
          <li
            key={line.line_id}
            className="flex items-start justify-between gap-3 border-b border-border py-3"
          >
            <span className="flex min-w-0 flex-1 flex-col gap-1">
              <span className="break-words text-base font-medium text-text">
                {line.description}
              </span>
              <span className="break-words text-sm text-text-2">{issuedWhy(line)}</span>
            </span>
            <span className="shrink-0 text-base font-medium tabular-nums text-text">
              {money(line.tax)}
            </span>
          </li>
        ))}
      </ul>
      <dl className="m-0 flex flex-col">
        {[
          ["Claimed as credit", claimed],
          ["Added to the cost", to_cost],
        ].map(([label, amount]) => (
          <div key={label} className="flex items-baseline justify-between gap-3 py-1 text-sm">
            <dt className="text-text-2">{label}</dt>
            <dd className="m-0 font-medium tabular-nums text-text">{money(amount!)}</dd>
          </div>
        ))}
      </dl>
    </section>
  );
}
