//! Stock by age on the Turnaround page: the value on hand in each age bucket
//! (0 to 30, 31 to 60, 61 to 90, 91 to 180 and over 180 days) and, per item and
//! warehouse, how much of it is in each. Under weighted-average costing the stock
//! on hand is the most recent receipts first. Quantities are only ever shown per
//! item, because items count in different units.

import { Button, EmptyState, InlineError, SectionTitle, Skeleton } from "@finops/ui/primitives";

import { queryError } from "../../lib/ui-hooks";
import { QTY_SCALE, formatQty, parseDec } from "./decimal";
import type { AgeBucket, StockAging } from "./turnaroundApi";
import { bucketName } from "./turnaroundModel";
import { useBaseCurrency } from "../../lib/base-currency";
import { formatAmount } from "@finops/api-client";

const qty = (text: string): string => {
  const parsed = parseDec(text, QTY_SCALE, true);
  return parsed ? formatQty(parsed) : text;
};

function BucketValues({
  buckets,
  uom,
}: {
  buckets: AgeBucket[];
  uom: string | null;
}): React.JSX.Element {
  const base = useBaseCurrency();
  return (
    <dl className="m-0 grid grid-cols-2 gap-x-4 gap-y-3 sm:grid-cols-5">
      {buckets.map((bucket, index) => (
        <div key={bucket.label} className="flex flex-col gap-1">
          <dt className="text-xs text-text-3">{bucketName(index)}</dt>
          <dd className="m-0 text-sm whitespace-nowrap tabular-nums text-text">
            {formatAmount(bucket.value, base)}
            {uom ? (
              <span className="block text-xs text-text-3">
                {qty(bucket.qty)} {uom}
              </span>
            ) : null}
          </dd>
        </div>
      ))}
    </dl>
  );
}

export function AgingSection({
  data,
  loading,
  error,
  onRetry,
}: {
  data: StockAging | undefined;
  loading: boolean;
  error: unknown;
  onRetry: () => void;
}): React.JSX.Element {
  const base = useBaseCurrency();
  if (loading) {
    return (
      <div role="status" aria-label="Loading stock by age" className="flex flex-col gap-2">
        <Skeleton className="h-11 w-full" />
        <Skeleton className="h-11 w-full" />
      </div>
    );
  }
  if (error) {
    return (
      <InlineError
        message={`Stock by age could not be loaded. ${queryError(error)}`}
        action={
          <Button size="compact" onClick={onRetry}>
            Try again
          </Button>
        }
      />
    );
  }
  if (!data || data.row_count === 0) {
    return <EmptyState icon="inventory" message="No stock is on hand." />;
  }
  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-col gap-3">
        <SectionTitle as="h3" icon="clock">
          Value on hand by age
        </SectionTitle>
        <BucketValues buckets={data.buckets} uom={null} />
        <p className="m-0 text-xs text-text-3">Aged to {data.as_of}.</p>
      </div>
      <ul aria-label="Stock by age" className="m-0 flex list-none flex-col p-0">
        {data.rows.map((row) => (
          <li
            key={`${row.item_id}:${row.warehouse_id}`}
            className="flex flex-col gap-3 border-b border-border py-3"
          >
            <div className="flex flex-wrap items-baseline justify-between gap-2">
              <span className="text-sm font-medium text-text">{row.item_name}</span>
              <span className="text-xs text-text-3">
                {row.sku} · {row.warehouse_name} · {qty(row.qty_on_hand)} {row.uom} worth{" "}
                <span className="whitespace-nowrap tabular-nums">
                  {formatAmount(row.value_on_hand, base)}
                </span>
              </span>
            </div>
            <BucketValues buckets={row.buckets} uom={row.uom} />
          </li>
        ))}
      </ul>
      {data.truncated ? (
        <p className="m-0 text-sm text-text-2">
          Showing {data.rows.length} of {data.row_count} items.
        </p>
      ) : null}
    </div>
  );
}
