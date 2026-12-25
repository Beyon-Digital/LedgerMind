//! Purchases → Payment runs: payments sent and not on a statement yet, the approved
//! ones that can go to the bank in one file, and the runs made so far.

import { useQuery } from "@tanstack/react-query";
import { paymentRuns, type PaymentRunGroup, type PaymentRunSummary } from "@finops/api-client";
import { ChevronRight } from "@finops/ui/icons";
import { PageHeader } from "@finops/ui";
import { buttonVariants, EmptyState, SectionTitle } from "@finops/ui/primitives";

import { stale } from "../../lib/query";
import { Link } from "../../lib/router";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { LoadFailed, Loading } from "../setup/parts";
import { WaitingPayments } from "./WaitingToRecord";
import { runKeys } from "./parts";
import { groupKey, money, payDate, payments, runHref, RUNS, runWords, vendorCount } from "./words";

function Row({
  href,
  title,
  detail,
  amount,
  note,
}: {
  href: string;
  title: string;
  detail: string;
  amount: string;
  note: string;
}): React.JSX.Element {
  return (
    <li className="border-b border-border">
      <Link href={href} className="flex min-h-11 items-center gap-3 py-3 text-text no-underline">
        <span className="flex min-w-0 flex-1 flex-col gap-1">
          <span className="break-words text-base font-medium">{title}</span>
          <span className="break-words text-sm text-text-2">{detail}</span>
        </span>
        <span className="flex shrink-0 flex-col items-end gap-1">
          <span className="text-base font-medium tabular-nums">{amount}</span>
          <span className="text-xs text-text-3">{note}</span>
        </span>
        <ChevronRight aria-hidden="true" className="size-4 shrink-0 stroke-icon text-text-3" />
      </Link>
    </li>
  );
}

function groupNote(group: PaymentRunGroup): string {
  const held = group.intents.length - group.count;
  return [
    `${payments(group.count)} to ${vendorCount(group.vendors.length)}`,
    held > 0 ? `${held} can’t go` : null,
  ]
    .filter(Boolean)
    .join(" · ");
}

const runTitle = (run: PaymentRunSummary) => `${payDate(run.pay_date)} · ${run.bank_account_name}`;

export function RunsPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const candidates = useQuery({
    queryKey: runKeys.candidates(tenant),
    staleTime: stale.feed,
    queryFn: ({ signal }) => paymentRuns.candidates({ signal }),
  });
  const runs = useQuery({
    queryKey: runKeys.list(tenant),
    staleTime: stale.feed,
    queryFn: ({ signal }) => paymentRuns.list({}, { signal }),
  });
  const groups = candidates.data ?? [];
  const made = runs.data ?? [];
  const failed = candidates.isError ? candidates : runs.isError ? runs : null;

  return (
    <div className="mx-auto flex w-full max-w-app flex-col gap-6">
      <PageHeader title="Payment runs" />
      {failed ? (
        <LoadFailed
          message={`We couldn’t load the payment runs. ${queryError(failed.error)}`}
          onRetry={() => void failed.refetch()}
        />
      ) : candidates.isPending || runs.isPending ? (
        <Loading label="Loading payment runs" />
      ) : groups.length === 0 && made.length === 0 ? (
        <EmptyState
          icon="payments"
          message="No approved payments yet."
          action={
            <Link
              href="/app/money/payments"
              data-slot="button"
              className={buttonVariants({ variant: "secondary" })}
            >
              Pay bills
            </Link>
          }
        />
      ) : (
        <>
          <WaitingPayments />
          {groups.length > 0 ? (
            <section aria-labelledby="runs-ready" className="flex flex-col gap-2">
              <SectionTitle icon="payments" id="runs-ready">
                Approved, not in a run
              </SectionTitle>
              <ul
                aria-labelledby="runs-ready"
                className="m-0 flex list-none flex-col border-t border-border p-0"
              >
                {groups.map((group) => (
                  <Row
                    key={groupKey(group)}
                    href={`${RUNS}/new?group=${encodeURIComponent(groupKey(group))}`}
                    title={`${payDate(group.pay_date)} · ${group.bank_account_name ?? "No bank account"}`}
                    detail={groupNote(group)}
                    amount={money(group.total, group.currency)}
                    note="Create a run"
                  />
                ))}
              </ul>
            </section>
          ) : null}
          {made.length > 0 ? (
            <section aria-labelledby="runs-made" className="flex flex-col gap-2">
              <SectionTitle icon="file" id="runs-made">
                Runs
              </SectionTitle>
              <ul
                aria-labelledby="runs-made"
                className="m-0 flex list-none flex-col border-t border-border p-0"
              >
                {made.map((run) => (
                  <Row
                    key={run.run_id}
                    href={runHref(run.run_id)}
                    title={runTitle(run)}
                    detail={runWords(run)}
                    amount={money(run.control_total, run.currency)}
                    note={payments(run.line_count)}
                  />
                ))}
              </ul>
            </section>
          ) : null}
        </>
      )}
    </div>
  );
}
