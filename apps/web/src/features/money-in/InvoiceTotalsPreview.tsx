//! What issuing will freeze: the server calculator's net, tax by component and
//! gross for a draft, read from `commercial/preview_totals`. Every figure is
//! the server's text; nothing is added or rounded here.

import { keepPreviousData, useQuery, type UseQueryResult } from "@tanstack/react-query";

import { Button, InlineError, SectionTitle, Skeleton } from "@finops/ui/primitives";

import { stale, workspaceKeys } from "../../lib/query";
import { queryError } from "../../lib/ui-hooks";
import type { DocumentLine } from "./api";
import { previewComponentRows, previewTotals, type TotalsPreview } from "./invoice-changes";
import { formatAmount } from "@finops/api-client";

function Row({
  label,
  amount,
  currency,
  strong = false,
  sub = false,
}: {
  label: string;
  amount: string;
  currency: string;
  strong?: boolean;
  sub?: boolean;
}): React.JSX.Element {
  return (
    <div
      className={`flex items-baseline justify-between gap-4 py-2 ${strong ? "font-semibold" : ""} ${sub ? "pl-4" : ""}`}
    >
      <dt
        className={
          strong ? "text-base text-text" : sub ? "text-xs text-text-3" : "text-sm text-text-2"
        }
      >
        {label}
      </dt>
      <dd
        className={`text-right whitespace-nowrap tabular-nums text-text ${sub ? "text-sm" : "text-base"}`}
      >
        {formatAmount(amount, currency)}
      </dd>
    </div>
  );
}

/** The draft's exact totals from the server calculator. The row version is in
 * the key so a saved edit refreshes it; the previous figures stay on screen
 * until the new ones arrive, so a save never flashes the page to skeletons
 * (`isPlaceholderData` tells a reader they are the previous ones). */
export function useTotalsPreview(
  tenant: string,
  headerId: string,
  version: number,
  enabled = true,
): UseQueryResult<TotalsPreview> {
  return useQuery({
    queryKey: [...workspaceKeys.moneyDocument(headerId, tenant), "preview-totals", version],
    staleTime: stale.feed,
    enabled,
    placeholderData: keepPreviousData,
    queryFn: ({ signal }) => previewTotals(headerId, { signal }),
  });
}

export function InvoiceTotalsPreview({
  query,
  currency,
  lines,
}: {
  query: UseQueryResult<TotalsPreview>;
  currency: string;
  lines: DocumentLine[];
}): React.JSX.Element {
  return (
    <section
      aria-labelledby="invoice-totals-heading"
      aria-busy={query.isPlaceholderData}
      className="flex flex-col gap-2"
    >
      <SectionTitle icon="receipt" id="invoice-totals-heading">
        Totals when you issue
      </SectionTitle>
      {query.isPending ? (
        <div role="status" aria-label="Calculating totals" className="flex flex-col gap-2 py-2">
          <Skeleton className="h-6 w-full" />
          <Skeleton className="h-6 w-full" />
          <Skeleton className="h-8 w-full" />
        </div>
      ) : query.isError ? (
        <InlineError
          message={`Couldn’t calculate the totals. ${queryError(query.error)}`}
          action={
            <Button size="compact" onClick={() => void query.refetch()}>
              Try again
            </Button>
          }
        />
      ) : (
        <dl className="flex flex-col border-t border-border divide-y divide-border">
          <Row label="Net" amount={query.data.net_total} currency={currency} />
          <Row label="Tax" amount={query.data.tax_total} currency={currency} />
          {previewComponentRows(query.data).map((row) => {
            const description = lines.find((l) => l.line_id === row.line_key)?.description;
            return (
              <Row
                key={row.key}
                sub
                label={`${row.name}${row.rate ? ` ${row.rate}%` : ""}${description ? `, ${description}` : ""}`}
                amount={row.tax_amount}
                currency={currency}
              />
            );
          })}
          <Row label="Total due" amount={query.data.gross_total} currency={currency} strong />
          {previewComponentRows(query.data, "REVERSE_CHARGE").length > 0 ? (
            <>
              <Row
                label="Reverse charge"
                amount={query.data.self_assessed_total ?? "0"}
                currency={currency}
              />
              {previewComponentRows(query.data, "REVERSE_CHARGE").map((row) => {
                const description = lines.find((l) => l.line_id === row.line_key)?.description;
                return (
                  <Row
                    key={row.key}
                    sub
                    label={`${row.name}${row.rate ? ` ${row.rate}%` : ""}${description ? `, ${description}` : ""}`}
                    amount={row.tax_amount}
                    currency={currency}
                  />
                );
              })}
            </>
          ) : null}
        </dl>
      )}
    </section>
  );
}
