//! Home's money cards: bank balances, what is owed to you, what you owe, and the
//! profit. Each reads on its own, so one that fails says so in its card and
//! leaves the rest of the page alone. Currencies are shown side by side and never
//! added together. Bar lengths are drawn from `moneyShare`; every figure written
//! is the server's own.

import { useQuery } from "@tanstack/react-query";
import { Plus } from "lucide-react";
import { formatAmount, isMoneyString, moneyShare, scaledMoney, sumMoney } from "@finops/api-client";
import { buttonVariants } from "@finops/ui/primitives";

import { stale } from "../../lib/query";
import { Link } from "../../lib/router";
import { useActiveTenant } from "../../lib/ui-hooks";
import {
  incomeStatementMonthly,
  listKeys,
  type DisplayStatus,
  type StatusTotal,
} from "../lists/api";
import { Card, CardBody } from "./Card";
import { useAccountSummaries, useStatusTotals } from "./homeReads";
import { ProfitChart } from "./ProfitChart";
import "./home.css";

const SHOWN_ACCOUNTS = 4;
export const PROFIT_MONTHS = 6;

export function BankCard(): React.JSX.Element {
  const query = useAccountSummaries();
  const accounts = query.data ?? [];
  const more = accounts.length - SHOWN_ACCOUNTS;
  return (
    <Card id="home-bank" icon="bank" title="Bank accounts" href="/app/money/bank">
      <CardBody query={query} what="bank accounts">
        {accounts.length === 0 ? (
          <div className="flex flex-col items-start gap-3">
            <p className="m-0 text-sm text-text-2">No bank accounts yet.</p>
            <Link
              href="/app/money/bank"
              data-slot="button"
              className={buttonVariants({ variant: "secondary", size: "compact" })}
            >
              Add bank account
            </Link>
          </div>
        ) : (
          <>
            <ul className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              {accounts.slice(0, SHOWN_ACCOUNTS).map((account) => (
                <li
                  key={account.bank_account_id}
                  className="flex min-w-0 flex-col items-start gap-1 rounded-lg bg-surface-2 p-3"
                >
                  <Link href="/app/money/bank" className="flex w-full min-w-0 flex-col">
                    <span className="text-sm text-text-2">{account.display_name}</span>
                    <span className="max-w-full overflow-x-auto text-2xl font-semibold whitespace-nowrap tabular-nums text-text">
                      {formatAmount(account.book_balance, account.currency)}
                    </span>
                  </Link>
                  {account.to_review_count > 0 ? (
                    <Link
                      href={`/app/money/bank/review?account=${encodeURIComponent(account.bank_account_id)}`}
                      className="inline-flex min-h-8 items-center rounded-full border border-accent bg-surface px-3 text-sm font-medium"
                    >
                      <span className="text-accent">{account.to_review_count} to review</span>
                    </Link>
                  ) : null}
                </li>
              ))}
            </ul>
            {more > 0 ? (
              <Link href="/app/money/bank" className="inline-flex self-start text-sm text-text-2">
                {`+${more} more`}
              </Link>
            ) : null}
          </>
        )}
      </CardBody>
    </Card>
  );
}

/** What is still open, in the order the bar draws it. Overdue is danger, what is
 * not due yet is ink and the rest the strong border (accent is never put beside
 * danger). The legend names every one. */
const SEGMENTS: { bucket: DisplayStatus; name: string; mark: string }[] = [
  { bucket: "OVERDUE", name: "Overdue", mark: "lm-seg-overdue" },
  { bucket: "AWAITING_PAYMENT", name: "Not due yet", mark: "lm-seg-waiting" },
  { bucket: "AWAITING_APPROVAL", name: "To approve", mark: "lm-seg-approval" },
  { bucket: "DRAFT", name: "Draft", mark: "lm-seg-draft" },
];

const OWED = {
  in: {
    id: "home-receivables",
    kind: "INVOICE",
    icon: "money-in",
    title: "Money owed to you",
    list: "/app/money/incoming",
    create: "/app/money/invoices/new",
    createLabel: "New invoice",
    empty: "Nothing to collect.",
  },
  out: {
    id: "home-payables",
    kind: "BILL",
    icon: "money-out",
    title: "Bills to pay",
    list: "/app/money/bills",
    create: "/app/money/bills/new",
    createLabel: "New bill",
    empty: "Nothing to pay.",
  },
} as const;

const magnitude = (value: string) => {
  const scaled = isMoneyString(value) ? scaledMoney(value) : 0n;
  return scaled < 0n ? -scaled : scaled;
};

function SplitBar({
  currency,
  rows,
  list,
  title,
}: {
  currency: string;
  rows: StatusTotal[];
  list: string;
  title: string;
}): React.JSX.Element {
  const parts = SEGMENTS.flatMap((segment) => {
    const row = rows.find((entry) => entry.bucket === segment.bucket);
    return row ? [{ ...segment, total: row.total }] : [];
  });
  const largest = parts.reduce(
    (most, part) => (magnitude(part.total) > magnitude(most) ? part.total : most),
    "0.0000",
  );
  // What is actually owed: drafts and unapproved documents are not, yet.
  const owed = parts.filter(
    (part) => part.bucket === "OVERDUE" || part.bucket === "AWAITING_PAYMENT",
  );
  return (
    <div className="flex flex-col gap-2">
      {owed.length > 0 ? (
        <p className="m-0 text-3xl font-semibold tabular-nums text-text">
          {formatAmount(sumMoney(owed.map((part) => part.total)).replace(/,/g, ""), currency)}
        </p>
      ) : null}
      <div aria-hidden="true" className="lm-split">
        {parts
          .filter((part) => magnitude(part.total) > 0n)
          .map((part) => (
            <span
              key={part.bucket}
              data-bucket={part.bucket}
              className={`lm-split-part ${part.mark}`}
              style={{ flexGrow: moneyShare(part.total, largest) }}
            />
          ))}
      </div>
      <ul aria-label={`${title}, ${currency}`} className="flex flex-col">
        {parts.map((part) => (
          <li key={part.bucket} className="flex">
            <Link
              href={`${list}?status=${part.bucket}`}
              className="flex min-h-9 w-full flex-wrap items-center justify-between gap-x-3"
            >
              <span className="flex items-center gap-2 text-sm text-text-2">
                <span aria-hidden="true" className={`lm-swatch ${part.mark}`} />
                <span className={part.bucket === "OVERDUE" ? "font-semibold text-danger" : ""}>
                  {part.name}
                </span>
              </span>
              <span className="text-base font-semibold whitespace-nowrap tabular-nums text-text">
                {formatAmount(part.total, currency)}
              </span>
            </Link>
          </li>
        ))}
      </ul>
    </div>
  );
}

export function OwedCard({ side }: { side: keyof typeof OWED }): React.JSX.Element {
  const card = OWED[side];
  const query = useStatusTotals(card.kind);
  const open = (query.data ?? []).filter(
    (row) => row.count > 0 && SEGMENTS.some((segment) => segment.bucket === row.bucket),
  );
  const currencies = [...new Set(open.map((row) => row.currency))].sort();
  return (
    <Card
      id={card.id}
      icon={card.icon}
      title={card.title}
      href={card.list}
      aside={
        <Link
          href={card.create}
          aria-label={card.createLabel}
          title={card.createLabel}
          data-slot="button"
          className={buttonVariants({ variant: "ghost", size: "icon" })}
        >
          <Plus aria-hidden="true" />
        </Link>
      }
    >
      <CardBody query={query} what={card.title.toLowerCase()}>
        {currencies.length === 0 ? (
          <p className="m-0 text-sm text-text-2">{card.empty}</p>
        ) : (
          currencies.map((currency) => (
            <SplitBar
              key={currency}
              currency={currency}
              rows={open.filter((row) => row.currency === currency)}
              list={card.list}
              title={card.title}
            />
          ))
        )}
      </CardBody>
    </Card>
  );
}

export function ProfitCard(): React.JSX.Element {
  const tenant = useActiveTenant();
  const query = useQuery({
    queryKey: listKeys.income(tenant),
    staleTime: stale.reports,
    queryFn: ({ signal }) => incomeStatementMonthly(PROFIT_MONTHS, { signal }),
  });
  const months = query.data ?? [];
  const posted = months.some((m) => magnitude(m.income) > 0n || magnitude(m.expense) > 0n);
  const currencies = [...new Set(months.map((m) => m.currency))];
  return (
    <Card id="home-profit" icon="reports" title="Profit this month" href="/app/tools/reports">
      <CardBody query={query} what="profit">
        {!posted ? (
          <p className="m-0 text-sm text-text-2">{`Nothing posted in ${PROFIT_MONTHS} months.`}</p>
        ) : (
          currencies.map((currency) => (
            <ProfitChart
              key={currency}
              currency={currency}
              rows={months
                .filter((m) => m.currency === currency)
                .sort((a, b) => a.month.localeCompare(b.month))}
            />
          ))
        )}
      </CardBody>
    </Card>
  );
}
