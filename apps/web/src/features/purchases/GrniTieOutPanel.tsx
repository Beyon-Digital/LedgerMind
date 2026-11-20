//! The goods received not invoiced (GRNI) tie-out for a book: what has been
//! received, what bills have taken off it, and what the ledger holds, with a
//! plain statement of whether they agree. Money is exact text from the server;
//! the difference is worked out in exact decimals.

import { CircleAlert, CircleCheck } from "lucide-react";
import { Button, InlineError, Skeleton } from "@finops/ui/primitives";

import { displayMoney } from "../../lib/finance";
import { usePrimaryBook } from "../../lib/finance";
import { queryError } from "../../lib/ui-hooks";
import { MONEY_SCALE, formatMoney, parseDec, sub, type Dec } from "../inventory/decimal";
import { useGrniTieOut } from "./matchData";

function money(text: string): Dec | null {
  return parseDec(text, MONEY_SCALE, true);
}

function Figure({
  label,
  value,
  help,
}: {
  label: string;
  value: string;
  help: string;
}): React.JSX.Element {
  return (
    <div className="flex flex-col gap-1">
      <dt className="text-xs text-text-3">{label}</dt>
      <dd className="m-0 text-sm tabular-nums text-text">{displayMoney(value)}</dd>
      <dd className="m-0 text-xs text-text-3">{help}</dd>
    </div>
  );
}

export function GrniTieOutPanel({ bookId }: { bookId: string | null }): React.JSX.Element {
  const primary = usePrimaryBook();
  const book = bookId ?? primary.data ?? null;
  const grni = useGrniTieOut(book);
  const { tieOut } = grni;

  let body: React.ReactNode;
  if (primary.isPending && bookId == null) {
    body = <Loading />;
  } else if (book == null) {
    body = <p className="m-0 text-sm text-text-2">This workspace has no accounting book yet.</p>;
  } else if (grni.settingsFailed) {
    body = (
      <InlineError
        message="The accounts for this book could not be read, so the tie-out cannot be shown."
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
    body = (
      <p className="m-0 max-w-prose-spec text-sm text-text-2">
        No goods received not invoiced account is set for this book, so there is nothing to tie out.
        Set one under account roles.
      </p>
    );
  } else if (tieOut.isPending) {
    body = <Loading />;
  } else if (tieOut.error || !tieOut.data) {
    body = (
      <InlineError
        message={tieOut.error ? queryError(tieOut.error) : "The tie-out could not be read."}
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
          <Figure
            label="Received"
            value={t.accrued_receipt_value}
            help="Goods and services received, less returns, at the order price."
          />
          <Figure
            label="Billed"
            value={t.billed_bill_basis}
            help="What matched bills took off it, at the bill's price."
          />
          <Figure
            label="Expected in the ledger"
            value={t.expected_grni_balance}
            help="Received less billed."
          />
          <Figure
            label="In the ledger"
            value={t.gl_grni_balance}
            help={`On account ${grni.account?.account_number ?? ""}.`}
          />
        </dl>
        {t.agrees ? (
          <p className="m-0 flex items-center gap-2 text-sm text-text">
            <CircleCheck aria-hidden="true" className="size-4 stroke-icon text-success" />
            The ledger agrees with what was received and billed.
          </p>
        ) : (
          <p className="m-0 flex max-w-prose-spec items-start gap-2 text-sm text-text">
            <CircleAlert aria-hidden="true" className="size-4 shrink-0 stroke-icon text-danger" />
            <span>
              The ledger does not agree with what was received and billed
              {difference ? `: it differs by ${displayMoney(difference)}` : ""}. A receipt recorded
              without being put into stock, or a bill that was posted without a match, does this.
            </span>
          </p>
        )}
      </div>
    );
  }

  return (
    <section aria-labelledby="po-grni" className="flex flex-col gap-3">
      <h2 id="po-grni" className="m-0 text-xl font-semibold text-text">
        Goods received not invoiced
      </h2>
      {body}
    </section>
  );
}

function Loading(): React.JSX.Element {
  return (
    <div role="status" aria-label="Loading the tie-out" className="flex flex-col gap-2">
      <Skeleton className="h-11 w-full" />
    </div>
  );
}
