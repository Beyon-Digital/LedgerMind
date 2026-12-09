//! The goods received not invoiced (GRNI) tie-out for a book: what has been
//! received, what bills have taken off it, and what the ledger holds, with a
//! plain statement of whether they agree. Money is exact text from the server;
//! the difference is worked out in exact decimals.

import { CircleAlert, CircleCheck } from "@finops/ui/icons";
import type { IconName } from "@finops/icons";
import { Button, EmptyState, InlineError, SectionTitle, Skeleton } from "@finops/ui/primitives";

import { usePrimaryBook } from "../../lib/finance";
import { queryError } from "../../lib/ui-hooks";
import { MONEY_SCALE, formatMoney, parseDec, sub, type Dec } from "../inventory/decimal";
import { IconFact } from "../inventory/IconFact";
import { useGrniTieOut } from "./matchData";
import { useBaseCurrency } from "../../lib/base-currency";
import { formatAmount } from "@finops/api-client";

function money(text: string): Dec | null {
  return parseDec(text, MONEY_SCALE, true);
}

function Figure({
  icon,
  label,
  value,
  currency,
}: {
  icon: IconName;
  label: string;
  value: string;
  currency: string | null;
}): React.JSX.Element {
  return (
    <IconFact icon={icon} label={label} valueClassName="text-sm tabular-nums text-text">
      {formatAmount(value, currency)}
    </IconFact>
  );
}

export function GrniTieOutPanel({ bookId }: { bookId: string | null }): React.JSX.Element {
  const primary = usePrimaryBook();
  const book = bookId ?? primary.data ?? null;
  const grni = useGrniTieOut(book);
  const { tieOut } = grni;
  const base = useBaseCurrency();

  let body: React.ReactNode;
  if (primary.isPending && bookId == null) {
    body = <Loading />;
  } else if (book == null) {
    body = <EmptyState icon="book" message="No accounting book yet." />;
  } else if (grni.settingsFailed) {
    body = (
      <InlineError
        message="The accounts for this book could not be read, so the reconciliation report cannot be shown."
        action={
          <Button size="compact" onClick={grni.retry}>
            Try again
          </Button>
        }
      />
    );
  } else if (grni.settingsPending) {
    body = <Loading />;
  } else if (!grni.mapped) {
    body = <EmptyState icon="accounting" message="No account set yet." />;
  } else if (tieOut.isPending) {
    body = <Loading />;
  } else if (tieOut.error || !tieOut.data) {
    body = (
      <InlineError
        message={
          tieOut.error ? queryError(tieOut.error) : "The reconciliation report could not be read."
        }
        action={
          <Button size="compact" onClick={grni.retry}>
            Try again
          </Button>
        }
      />
    );
  } else {
    const t = tieOut.data;
    const ledger = money(t.gl_grni_balance);
    const expected = money(t.expected_grni_balance);
    const difference = ledger && expected ? formatMoney(sub(ledger, expected)) : null;
    body = (
      <div className="flex flex-col gap-4">
        <dl className="m-0 grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
          <Figure icon="inbox" label="Received" value={t.accrued_receipt_value} currency={base} />
          <Figure icon="receipt" label="Billed" value={t.billed_bill_basis} currency={base} />
          <Figure
            icon="clock"
            label="Expected in the ledger"
            value={t.expected_grni_balance}
            currency={base}
          />
          <Figure
            icon="accounting"
            label="In the ledger"
            value={t.gl_grni_balance}
            currency={base}
          />
        </dl>
        {t.agrees ? (
          <p className="m-0 flex items-center gap-2 text-sm text-text">
            <CircleCheck aria-hidden="true" className="size-4 stroke-icon text-success" />
            Ledger agrees
          </p>
        ) : (
          <p className="m-0 flex max-w-prose-spec items-start gap-2 text-sm text-text">
            <CircleAlert aria-hidden="true" className="size-4 shrink-0 stroke-icon text-danger" />
            <span>
              {difference
                ? `Ledger differs by ${formatAmount(difference, base)}`
                : "Ledger does not agree"}
            </span>
          </p>
        )}
      </div>
    );
  }

  return (
    <section aria-labelledby="po-grni" className="flex flex-col gap-3">
      <SectionTitle id="po-grni" icon="accounting">
        Goods received not invoiced
      </SectionTitle>
      {body}
    </section>
  );
}

function Loading(): React.JSX.Element {
  return (
    <div
      role="status"
      aria-label="Loading the reconciliation report"
      className="flex flex-col gap-2"
    >
      <Skeleton className="h-11 w-full" />
    </div>
  );
}
