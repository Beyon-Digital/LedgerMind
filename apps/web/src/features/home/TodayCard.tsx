//! The Today ring (ADR-0017): what needs the person, filling as it is cleared.
//! A check whose read has not answered is shown as such and never counted as
//! done, so the ring closes only when all four are known and clear.

import { Check, ChevronRight, Flame } from "lucide-react";
import {
  dayKey,
  isMoneyString,
  scaledMoney,
  todayChecks,
  todayProgress,
  type TodayCheck,
  type TodayCheckId,
  type TodayInput,
} from "@finops/api-client";
import type { IconName } from "@finops/icons";
import { Button, IconChip, SectionTitle, Skeleton, SuccessMark } from "@finops/ui/primitives";

import { useNeedsYouCount } from "../../lib/needs-you-hooks";
import { Link } from "../../lib/router";
import { useActiveTenant } from "../../lib/ui-hooks";
import type { AccountSummary, StatusTotal } from "../lists/api";
import { useAccountSummaries, useStatusTotals } from "./homeReads";
import { useStreak } from "./streak";
import "./home.css";

/** Every check there is, in order, with its name: all of them, as if clear. */
const ALL_CHECKS = todayChecks({
  needsYou: 0,
  bankToReview: 0,
  overdueInvoices: 0,
  overdueBills: 0,
});

const ICONS: Record<TodayCheckId, IconName> = {
  inbox: "inbox",
  bank: "bank",
  collect: "money-in",
  pay: "money-out",
};

interface Read<T> {
  data: T | undefined;
  isError: boolean;
  isFetching: boolean;
  dataUpdatedAt: number;
  refetch: () => unknown;
}

/** `null` until the latest read has answered. */
function countOf<T>(read: Read<T>, count: (data: T) => number): number | null {
  return read.data === undefined || read.isError ? null : count(read.data);
}

const overdue = (totals: StatusTotal[]) =>
  totals.reduce((sum, row) => (row.bucket === "OVERDUE" ? sum + row.count : sum), 0);

const toReview = (accounts: AccountSummary[]) =>
  accounts.reduce((sum, account) => sum + account.to_review_count, 0);

/** Whether the books hold anything yet: an invoice or a bill, or a bank balance
 * that is not zero. An empty workspace is clear, but earns no streak. */
function hasActivity(
  accounts: AccountSummary[] | undefined,
  ...totals: (StatusTotal[] | undefined)[]
): boolean {
  return (
    totals.some((rows) => rows?.some((row) => row.count > 0)) ||
    (accounts ?? []).some(
      ({ book_balance: balance }) =>
        balance !== null && isMoneyString(balance) && scaledMoney(balance) !== 0n,
    )
  );
}

/** The page that clears a check. */
function hrefFor(id: TodayCheckId, done: boolean, accounts: AccountSummary[]): string {
  if (id === "inbox") return "/app/tasks";
  if (id === "bank") {
    if (done) return "/app/money/bank";
    const waiting = accounts.filter((account) => account.to_review_count > 0);
    return waiting.length === 1
      ? `/app/money/bank/review?account=${encodeURIComponent(waiting[0]!.bank_account_id)}`
      : "/app/money/bank/review";
  }
  const list = id === "collect" ? "/app/money/incoming" : "/app/money/bills";
  return done ? list : `${list}?status=OVERDUE`;
}

/** One arc per check, the cleared ones first. The count in the middle and the
 * name of the picture say the same thing, so colour is never the only signal. */
function Ring({
  done,
  total,
  known,
  label,
  closed,
}: {
  done: number;
  total: number;
  known: number;
  label: string;
  closed: boolean;
}): React.JSX.Element {
  const span = 100 / total;
  return (
    <div
      role="img"
      aria-label={label}
      data-closed={closed}
      className={`lm-ring ${closed ? "motion-mark-celebrate" : ""}`}
    >
      <svg viewBox="0 0 120 120" aria-hidden="true">
        <g transform="rotate(-90 60 60)">
          {ALL_CHECKS.map((check, index) => (
            <circle
              key={check.id}
              cx="60"
              cy="60"
              r="52"
              pathLength={100}
              strokeDasharray={`${span - 6} ${100 - span + 6}`}
              strokeDashoffset={-(index * span + 3)}
              data-filled={index < done}
              className="lm-ring-arc"
            />
          ))}
        </g>
      </svg>
      <span aria-hidden="true" className="lm-ring-middle">
        <span className="text-3xl font-semibold tabular-nums text-text">
          {known === 0 ? "–" : `${done}/${total}`}
        </span>
        <span className="text-xs text-text-2">done</span>
      </span>
    </div>
  );
}

const ROW = "flex min-h-16 items-center gap-3 rounded-lg border border-border p-3";

function CheckRow({
  id,
  name,
  check,
  href,
  failed,
  retry,
}: {
  id: TodayCheckId;
  name: string;
  check: TodayCheck | undefined;
  href: string;
  failed: boolean;
  retry: () => void;
}): React.JSX.Element {
  if (failed) {
    return (
      <li className={ROW}>
        <IconChip icon={ICONS[id]} size="lg" tone="muted" />
        <span className="flex min-w-0 flex-1 flex-col">
          <span className="text-base font-semibold text-text">{name}</span>
          <span className="text-sm text-danger">Couldn’t load</span>
        </span>
        <Button size="compact" aria-label={`Try again: ${name}`} onClick={retry}>
          Try again
        </Button>
      </li>
    );
  }
  return (
    <li className="flex">
      <Link href={href} className={`${ROW} w-full hover:border-border-strong`}>
        <IconChip
          icon={ICONS[id]}
          size="lg"
          tone={!check ? "muted" : check.done ? "success" : "accent"}
        />
        <span className="flex min-w-0 flex-1 flex-col">
          <span className="text-base font-semibold text-text">{name}</span>
          <span className="text-sm text-text-2">{check ? check.state : "Checking"}</span>
        </span>
        {!check ? (
          <Skeleton className="size-5" />
        ) : check.done ? (
          <Check aria-hidden="true" className="size-5 shrink-0 stroke-icon text-success" />
        ) : (
          <ChevronRight aria-hidden="true" className="size-5 shrink-0 stroke-icon text-text-3" />
        )}
      </Link>
    </li>
  );
}

export function TodayCard(): React.JSX.Element {
  const tenant = useActiveTenant();
  const needs = useNeedsYouCount();
  const accounts = useAccountSummaries();
  const invoices = useStatusTotals("INVOICE");
  const bills = useStatusTotals("BILL");
  const reads = { inbox: needs, bank: accounts, collect: invoices, pay: bills };

  const input: TodayInput = {
    needsYou: countOf(needs, (page) => page.count),
    bankToReview: countOf(accounts, toReview),
    overdueInvoices: countOf(invoices, overdue),
    overdueBills: countOf(bills, overdue),
  };
  const checks = todayChecks(input);
  const { done, allClear } = todayProgress(checks);
  const total = ALL_CHECKS.length;
  const failed = ALL_CHECKS.filter((check) => reads[check.id].isError).length;
  const waiting = total - checks.length - failed;

  // The streak counts only a workspace in use, read today and not being read
  // again.
  const today = dayKey(new Date());
  const fresh = Object.values(reads).every(
    (read) => !read.isFetching && dayKey(new Date(read.dataUpdatedAt)) === today,
  );
  const earned = allClear && fresh && hasActivity(accounts.data, invoices.data, bills.data);
  const streak = useStreak(tenant, earned);

  const label = [
    `${done} of ${total} done`,
    waiting > 0 ? `${waiting} still checking` : null,
    failed > 0 ? `${failed} couldn’t be checked` : null,
  ]
    .filter(Boolean)
    .join(", ");

  return (
    <section
      aria-labelledby="today-title"
      className="flex min-w-0 flex-col gap-4 rounded-lg border border-border bg-surface p-4"
    >
      <SectionTitle
        icon="success"
        id="today-title"
        aside={
          streak > 0 ? (
            <span className="inline-flex items-center gap-1 rounded-full border border-border-strong px-3 py-1 text-sm font-semibold text-text">
              <Flame aria-hidden="true" className="size-4 stroke-icon text-accent" />
              {`${streak}-day streak`}
            </span>
          ) : null
        }
      >
        Today
      </SectionTitle>
      <div className="flex flex-col items-center gap-6 md:flex-row">
        <Ring done={done} total={total} known={checks.length} label={label} closed={allClear} />
        {allClear ? (
          <div role="status" className="flex items-center gap-3">
            <SuccessMark size="hero" />
            <p className="m-0 text-2xl font-semibold text-text">All clear for today</p>
          </div>
        ) : (
          <ul
            aria-label="Today’s checks"
            className="grid w-full min-w-0 flex-1 grid-cols-1 gap-2 sm:grid-cols-2"
          >
            {ALL_CHECKS.map(({ id, name }) => {
              const check = checks.find((entry) => entry.id === id);
              return (
                <CheckRow
                  key={id}
                  id={id}
                  name={name}
                  check={check}
                  href={hrefFor(id, check?.done ?? false, accounts.data ?? [])}
                  failed={reads[id].isError}
                  retry={() => void reads[id].refetch()}
                />
              );
            })}
          </ul>
        )}
      </div>
    </section>
  );
}
