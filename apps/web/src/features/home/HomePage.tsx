import { useQuery } from "@tanstack/react-query";
import { ChevronRight } from "lucide-react";
import { formatAmount, rollupJournalLines } from "@finops/api-client";
import { MoneyText, PageHeader } from "@finops/ui";
import { Button, buttonVariants, EmptyState, InlineError, Skeleton } from "@finops/ui/primitives";

import { accountingApi } from "../../lib/accounting-api";
import { useComingUp } from "../../lib/coming-up-hooks";
import { useDoneForYou } from "../../lib/done-for-you-hooks";
import { useNeedsYouPreview } from "../../lib/needs-you-hooks";
import { getEntityProfile } from "../../lib/preferences";
import { stale, workspaceKeys } from "../../lib/query";
import { Link } from "../../lib/router";
import { queryError, shortDate } from "../../lib/ui-hooks";
import { ComingUp } from "./ComingUp";
import { DoneForYou } from "./DoneForYou";
import { NeedsYou } from "./NeedsYou";

/** The balance-sheet read, compact, below the three sections: exact,
 * server-computed amounts. No invented trend and no client-side float totals. */
function YourBooks(): React.JSX.Element {
  const overview = useQuery({
    queryKey: workspaceKeys.overview(),
    staleTime: stale.overview,
    queryFn: ({ signal }) => accountingApi.overview({ signal }),
  });
  const profile = useQuery({
    queryKey: workspaceKeys.entityProfile(),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getEntityProfile({ signal }),
  });
  const currency = profile.data?.functional_currency || null;
  const data = overview.data;
  const activity = rollupJournalLines(data?.activity ?? []);
  const metrics = [
    { label: "Total assets", value: data?.total_assets, href: "/app/tools/accounting" },
    { label: "Customers owe you", value: data?.receivables, href: "/app/money/incoming" },
    { label: "You owe suppliers", value: data?.payables, href: "/app/money/bills" },
    { label: "Net income", value: data?.net_income, href: "/app/tools/reports" },
  ];

  return (
    <section
      aria-labelledby="your-books-title"
      aria-busy={overview.isLoading}
      className="flex flex-col gap-4"
    >
      <div className="flex flex-wrap items-center gap-3">
        <h2 id="your-books-title" className="m-0 text-xl font-semibold text-text">
          Your books
        </h2>
        <Link
          href="/app/tools/reports"
          data-slot="button"
          className={buttonVariants({ variant: "ghost", size: "compact" })}
        >
          View reports
        </Link>
      </div>
      {overview.isError ? (
        <InlineError
          message={`Couldn’t load your books. ${queryError(overview.error)}`}
          action={
            <Button size="compact" onClick={() => void overview.refetch()}>
              Try again
            </Button>
          }
        />
      ) : (
        <>
          <dl className="m-0 grid grid-cols-1 gap-4 border-t border-border pt-4 sm:grid-cols-2 lg:grid-cols-4">
            {metrics.map((metric) => (
              <div key={metric.label} className="flex min-w-0 flex-col gap-1">
                <dt className="text-sm text-text-2">
                  <Link href={metric.href} className="inline-flex items-center gap-1">
                    {metric.label}
                    <ChevronRight aria-hidden="true" className="size-4 stroke-icon" />
                  </Link>
                </dt>
                <dd className="m-0 break-all text-lg font-medium tabular-nums text-text">
                  {overview.isLoading ? (
                    <Skeleton className="h-6 w-32" />
                  ) : (
                    formatAmount(metric.value, currency)
                  )}
                </dd>
              </div>
            ))}
          </dl>
          <div className="flex flex-col gap-2">
            <div className="flex flex-wrap items-center gap-3">
              <h3 className="m-0 text-sm font-medium text-text-2">Recent postings</h3>
              <Link
                href="/app/tools/journal"
                data-slot="button"
                className={buttonVariants({ variant: "ghost", size: "compact" })}
              >
                Open journal
              </Link>
            </div>
            {overview.isLoading ? (
              <div role="status" aria-label="Loading activity" className="flex flex-col gap-2">
                <Skeleton className="h-10 w-full" />
                <Skeleton className="h-10 w-full" />
              </div>
            ) : activity.length === 0 ? (
              <EmptyState className="py-3" message="No postings yet." />
            ) : (
              <ul className="flex flex-col border-t border-border">
                {activity.slice(0, 5).map((item) => (
                  <li
                    key={item.journal_entry_id}
                    className="border-b border-border last:border-b-0"
                  >
                    <Link
                      href={`/app/tools/journal/${encodeURIComponent(item.journal_entry_id)}`}
                      className="flex items-center gap-3 py-3 text-sm text-text"
                    >
                      <span className="w-16 shrink-0 text-text-3">{shortDate(item.posted_at)}</span>
                      <span className="min-w-0 flex-1 truncate font-medium">
                        {item.description || "Journal entry"}
                      </span>
                      <MoneyText amount={item.amount} />
                    </Link>
                  </li>
                ))}
              </ul>
            )}
          </div>
        </>
      )}
    </section>
  );
}

/** Home: what needs you, what Copilot did on its own, what is coming up, and your
 * books in brief. No row is a primary action: the page's one way into Copilot is
 * the shell's labelled control. Only what has something in it shows. */
export function HomePage(): React.JSX.Element {
  // A section with nothing in it is left out, and when all three are empty one
  // line says so. A section that is loading or failed still shows.
  const needs = useNeedsYouPreview();
  const done = useDoneForYou();
  const coming = useComingUp();
  const needsEmpty = !needs.loading && !needs.failed && needs.items.length === 0;
  const doneEmpty = !done.loading && !done.failed && done.items.length === 0;
  const comingEmpty =
    !coming.isLoading && !coming.isError && (coming.data?.items.length ?? 0) === 0;
  const quiet = needsEmpty && doneEmpty && comingEmpty;
  return (
    <div className="mx-auto flex w-full max-w-app flex-col gap-12">
      <PageHeader title="Home" />
      {quiet ? <p className="m-0 text-base text-text-2">Nothing needs you.</p> : null}
      {needsEmpty ? null : <NeedsYou />}
      {doneEmpty ? null : <DoneForYou />}
      {comingEmpty ? null : <ComingUp />}
      <YourBooks />
    </div>
  );
}
