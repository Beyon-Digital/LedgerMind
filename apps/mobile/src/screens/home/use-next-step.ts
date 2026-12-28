//! The facts behind Home's next step, from reads Home and Today already make.

import { scaledMoney } from "@finops/api-client";

import { useNeedsYouPreview } from "../../lib/needs-you-hooks";
import { useDeniedOperations } from "../../lib/settings";
import { useBankSummaries } from "../../lib/standard-hooks";
import type { BankAccountSummary, StatusTotal } from "../../lib/standard";
import { useStatusTotals } from "../../lib/today-hooks";
import { nextStep, type Known, type NextStep } from "./next-step";

interface Read<T> {
  data: T | undefined;
  isError: boolean;
}

const known = <T, R>(read: Read<T>, say: (data: T) => R): Known<R> =>
  read.data !== undefined ? say(read.data) : read.isError ? null : undefined;

/** No read lists an account's lines, so this goes by what the summary holds:
 * money in the books or lines to sort. A balance the books cannot state is not
 * taken for an account with nothing in it. */
const started = (account: BankAccountSummary): boolean =>
  account.to_review_count > 0 ||
  account.book_balance === null ||
  scaledMoney(account.book_balance) !== 0n;

const any = (rows: StatusTotal[]): boolean => rows.some((row) => row.count > 0);

export function useNextStep(): {
  /** `undefined` while it is worked out, `null` when there is nothing to do. */
  step: NextStep | null | undefined;
  /** Nothing is in the books, as far as is known yet. */
  empty: boolean;
} {
  const banks = useBankSummaries();
  const needs = useNeedsYouPreview();
  const invoices = known(useStatusTotals("INVOICE"), any);
  const bills = known(useStatusTotals("BILL"), any);
  const denied = useDeniedOperations();

  const bankStarted = known(banks, (rows) => rows.some(started));
  // One kind is enough to say yes; saying no takes both.
  const documents: Known<boolean> =
    invoices || bills
      ? true
      : invoices === undefined || bills === undefined
        ? undefined
        : invoices === null || bills === null
          ? null
          : false;

  return {
    // Until it is known what the role may do, a step could be one it may not.
    step: denied.isLoading
      ? undefined
      : nextStep(
          {
            toSort: known(banks, (rows) =>
              rows.reduce((sum, row) => sum + row.to_review_count, 0),
            ),
            needs: needs.loading
              ? undefined
              : needs.failed
                ? null
                : needs.count,
            bankStarted,
            documents,
          },
          (operation) => !denied.data?.has(operation),
        ),
    empty: !bankStarted && !documents,
  };
}
