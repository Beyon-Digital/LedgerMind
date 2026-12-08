//! Home's four cards: bank accounts, invoices owed to you, bills to pay, and
//! this month's profit and loss. Each reads on its own, so one that fails says
//! so in its card and leaves the rest of the page alone. Currencies are shown
//! side by side and never added together.

import { useQuery } from "@tanstack/react-query";
import { formatAmount, isMoneyString, scaledMoney } from "@finops/api-client";
import type { IconName } from "@finops/icons";
import { Button, buttonVariants, InlineError, SectionTitle, Skeleton } from "@finops/ui/primitives";

import { usePrimaryBook } from "../../lib/finance";
import { stale } from "../../lib/query";
import { Link } from "../../lib/router";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { accountSummaries, incomeStatementMonthly, listKeys } from "../lists/api";
import { getMoneySnapshot } from "../money-in/api";

const SHOWN_ACCOUNTS = 4;

function Card({
  id,
  icon,
  title,
  aside,
  children,
}: {
  id: string;
  icon: IconName;
  title: string;
  aside?: React.ReactNode;
  children: React.ReactNode;
}): React.JSX.Element {
  return (
    <section
      aria-labelledby={id}
      className="flex min-w-0 flex-col gap-3 rounded-lg border border-border bg-surface p-4"
    >
      <SectionTitle icon={icon} id={id} aside={aside}>
        {title}
      </SectionTitle>
      {children}
    </section>
  );
}

function CardLink({ href, children }: { href: string; children: React.ReactNode }) {
  return (
    <Link
      href={href}
      data-slot="button"
      className={buttonVariants({ variant: "secondary", size: "compact" })}
    >
      {children}
    </Link>
  );
}

function CardBody({
  query,
  what,
  children,
}: {
  query: { isError: boolean; isLoading: boolean; error: unknown; refetch: () => unknown };
  what: string;
  children: React.ReactNode;
}): React.JSX.Element {
  if (query.isError) {
    return (
      <InlineError
        message={`Couldn’t load ${what}. ${queryError(query.error)}`}
        action={
          <Button size="compact" onClick={() => void query.refetch()}>
            Try again
          </Button>
        }
      />
    );
  }
  if (query.isLoading) {
    return (
      <div role="status" aria-label={`Loading ${what}`} className="flex flex-col gap-2">
        <Skeleton className="h-6 w-full" />
        <Skeleton className="h-6 w-full" />
      </div>
    );
  }
  return <>{children}</>;
}

function Figure({
  label,
  value,
  href,
  danger = false,
  strong = false,
}: {
  label: string;
  value: string;
  href: string;
  danger?: boolean;
  strong?: boolean;
}): React.JSX.Element {
  return (
    <Link href={href} className="flex min-h-9 items-center justify-between gap-3 text-text">
      <span className={`text-sm ${danger ? "text-danger" : "text-text-2"}`}>{label}</span>
      <span
        className={`whitespace-nowrap text-right tabular-nums ${strong ? "text-xl font-semibold" : "text-base font-medium"}`}
      >
        {value}
      </span>
    </Link>
  );
}

const nonZero = (value: string) => isMoneyString(value) && scaledMoney(value) !== 0n;

function BankCard(): React.JSX.Element {
  const tenant = useActiveTenant();
  const query = useQuery({
    queryKey: listKeys.accountSummaries(tenant),
    staleTime: stale.overview,
    queryFn: ({ signal }) => accountSummaries({ signal }),
  });
  const accounts = query.data ?? [];
  return (
    <Card
      id="home-bank"
      icon="bank"
      title="Bank accounts"
      aside={
        accounts.length > SHOWN_ACCOUNTS ? (
          <CardLink href="/app/money/bank">See all</CardLink>
        ) : null
      }
    >
      <CardBody query={query} what="bank accounts">
        {accounts.length === 0 ? (
          <div className="flex flex-col items-start gap-3">
            <p className="m-0 text-sm text-text-2">No bank accounts yet.</p>
            <CardLink href="/app/money/bank">Add bank account</CardLink>
          </div>
        ) : (
          <ul className="m-0 flex list-none flex-col p-0">
            {accounts.slice(0, SHOWN_ACCOUNTS).map((account) => (
              <li
                key={account.bank_account_id}
                className="flex flex-col border-b border-border py-2 last:border-b-0"
              >
                <Figure
                  label={account.display_name}
                  value={formatAmount(account.book_balance, account.currency)}
                  href="/app/money/bank"
                />
                {account.to_review_count > 0 ? (
                  <Link
                    href={`/app/money/bank/review?account=${encodeURIComponent(account.bank_account_id)}`}
                    className="self-start text-sm font-medium text-accent"
                  >
                    {account.to_review_count} to review
                  </Link>
                ) : null}
              </li>
            ))}
          </ul>
        )}
      </CardBody>
    </Card>
  );
}

const OWED = [
  {
    id: "home-receivables",
    icon: "money-in",
    title: "Invoices owed to you",
    prefix: "ar",
    list: "/app/money/incoming",
    create: "/app/money/invoices/new",
    createLabel: "New invoice",
    empty: "Nothing to collect.",
  },
  {
    id: "home-payables",
    icon: "money-out",
    title: "Bills to pay",
    prefix: "ap",
    list: "/app/money/bills",
    create: "/app/money/bills/new",
    createLabel: "New bill",
    empty: "Nothing to pay.",
  },
] as const;

function OwedCard({ card }: { card: (typeof OWED)[number] }): React.JSX.Element {
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const query = useQuery({
    queryKey: listKeys.snapshot(tenant, bookId),
    staleTime: stale.overview,
    enabled: bookId != null,
    queryFn: ({ signal }) => getMoneySnapshot(bookId, null, { signal }),
  });
  const figures = query.data?.figures ?? [];
  const totals = figures.filter((f) => f.key === `${card.prefix}_outstanding` && nonZero(f.amount));
  return (
    <Card
      id={card.id}
      icon={card.icon}
      title={card.title}
      aside={<CardLink href={card.create}>{card.createLabel}</CardLink>}
    >
      <CardBody query={book.isError ? book : query} what={card.title.toLowerCase()}>
        {totals.length === 0 ? (
          <p className="m-0 text-sm text-text-2">{card.empty}</p>
        ) : (
          totals.map((total) => {
            const overdue = figures.find(
              (f) => f.key === `${card.prefix}_overdue` && f.currency === total.currency,
            );
            return (
              <div key={total.currency} className="flex flex-col">
                <Figure
                  label="Total"
                  value={formatAmount(total.amount, total.currency)}
                  href={card.list}
                  strong
                />
                {overdue ? (
                  <Figure
                    label="Overdue"
                    value={formatAmount(overdue.amount, overdue.currency)}
                    href={`${card.list}?status=OVERDUE`}
                    danger={nonZero(overdue.amount)}
                  />
                ) : null}
              </div>
            );
          })
        )}
      </CardBody>
    </Card>
  );
}

function ProfitCard(): React.JSX.Element {
  const tenant = useActiveTenant();
  const query = useQuery({
    queryKey: listKeys.income(tenant),
    staleTime: stale.reports,
    queryFn: ({ signal }) => incomeStatementMonthly(1, { signal }),
  });
  const months = query.data ?? [];
  const href = "/app/tools/reports";
  return (
    <Card
      id="home-profit"
      icon="reports"
      title="Profit and loss this month"
      aside={<CardLink href={href}>Reports</CardLink>}
    >
      <CardBody query={query} what="profit and loss">
        {months.length === 0 ? (
          <p className="m-0 text-sm text-text-2">Nothing posted this month.</p>
        ) : (
          months.map((month) => (
            <div key={month.currency} className="flex flex-col">
              <Figure
                label={month.net_profit.startsWith("-") ? "Net loss" : "Net profit"}
                value={formatAmount(month.net_profit, month.currency)}
                href={href}
                strong
              />
              <Figure
                label="Income"
                value={formatAmount(month.income, month.currency)}
                href={href}
              />
              <Figure
                label="Expenses"
                value={formatAmount(month.expense, month.currency)}
                href={href}
              />
            </div>
          ))
        )}
      </CardBody>
    </Card>
  );
}

export function HomeCards(): React.JSX.Element {
  return (
    <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
      <BankCard />
      {OWED.map((card) => (
        <OwedCard key={card.id} card={card} />
      ))}
      <ProfitCard />
    </div>
  );
}
