//! Home's four figures as tiles, each in its area's colour with a small picture
//! (ADR-0017): the bank, the profit, what is owed to you and what you owe. Each
//! reads on its own, so one that fails says so in its tile. Every figure is the
//! server's own, a read that has not answered is never a zero, and currencies are
//! written side by side and never added together.

import { useQuery } from "@tanstack/react-query";
import { formatAmount, isMoneyString, moneyShare, scaledMoney, sumMoney } from "@finops/api-client";
import type { AreaName } from "@finops/design-tokens";
import type { IconName } from "@finops/icons";
import { Icon } from "@finops/ui";
import { areaClass, Button } from "@finops/ui/primitives";

import { stale } from "../../lib/query";
import { Link } from "../../lib/router";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { incomeStatementMonthly, listKeys, type IncomeMonth } from "../lists/api";
import { monthWords } from "./CashFlowChart";
import { bankHref, useAccountSummaries, useStatusTotals } from "./homeReads";
import "./home.css";

export const PROFIT_MONTHS = 6;

/** Wire strings only: `sumMoney` groups thousands for display. */
const total = (amounts: string[]) => sumMoney(amounts).replace(/,/g, "");

const scaled = (value: string) => (isMoneyString(value) ? scaledMoney(value) : 0n);

const currenciesOf = (rows: { currency: string }[]) => [
  ...new Set(rows.map((row) => row.currency)),
];

/** A long figure steps down in size so it stays whole; it is never shortened. */
function figureSize(text: string): string {
  if (text.length <= 9) return "text-2xl @lg:text-3xl";
  return text.length <= 15 ? "text-lg @lg:text-2xl" : "text-sm @lg:text-lg";
}

interface ReadState {
  isError: boolean;
  isPending: boolean;
  error: unknown;
  refetch: () => unknown;
}

function Tile({
  id,
  area,
  icon,
  name,
  what,
  query,
  href,
  figure,
  others = [],
  note,
  picture,
  details,
}: {
  id: string;
  area: AreaName;
  icon: IconName;
  name: string;
  /** What is being read, for the loading and failed words. */
  what: string;
  query: ReadState;
  href: string;
  figure: string;
  /** The same figure in each other currency. */
  others?: string[];
  note: string;
  /** Decorative: the figure and note say it. */
  picture?: React.ReactNode;
  /** Read aloud, outside the link. */
  details?: React.ReactNode;
}): React.JSX.Element {
  const head = (
    <span className="flex items-center gap-2">
      <span
        aria-hidden="true"
        className="inline-flex size-9 shrink-0 items-center justify-center rounded-lg bg-on-area-soft"
      >
        <Icon name={icon} size={22} />
      </span>
      <h2 id={id} className="m-0 text-sm font-semibold">
        {name}
      </h2>
    </span>
  );
  const body = "flex min-w-0 flex-1 flex-col gap-3 rounded-tile p-4";
  return (
    <li className="flex min-w-0">
      <section
        aria-labelledby={id}
        data-area={area}
        className={`${areaClass[area]} area-shaded flex min-w-0 flex-1 flex-col rounded-tile text-on-area`}
      >
        {query.isError ? (
          <div className={`${body} items-start`}>
            {head}
            <p role="alert" className="m-0 text-sm">
              {`Couldn’t load ${what}. ${queryError(query.error)}`}
            </p>
            <Button
              size="compact"
              className="mt-auto border-on-area text-on-area hover:bg-on-area-soft"
              onClick={() => void query.refetch()}
            >
              Try again
            </Button>
          </div>
        ) : (
          <Link
            href={href}
            data-slot="figure-tile"
            className={`${body} transition duration-150 hover:brightness-110`}
          >
            {head}
            {query.isPending ? (
              <span role="status" aria-label={`Loading ${what}`} className="flex flex-col gap-3">
                <span className="motion-pulse h-8 w-full rounded-md bg-on-area-soft" />
                <span className="motion-pulse h-4 w-16 rounded-md bg-on-area-soft" />
              </span>
            ) : (
              <>
                <span className="flex min-w-0 flex-col">
                  <span
                    className={`${figureSize(figure)} min-w-0 font-semibold wrap-anywhere tabular-nums`}
                  >
                    {figure}
                  </span>
                  {others.map((other) => (
                    <span
                      key={other}
                      className="min-w-0 text-sm font-medium wrap-anywhere tabular-nums"
                    >
                      {other}
                    </span>
                  ))}
                </span>
                <span className="mt-auto flex min-h-8 flex-col justify-end">{picture}</span>
                <span className="text-sm">{note}</span>
              </>
            )}
          </Link>
        )}
        {query.isError || query.isPending ? null : details}
      </section>
    </li>
  );
}

function BankTile(): React.JSX.Element {
  const query = useAccountSummaries();
  const accounts = query.data ?? [];
  // A currency with a balance unknown has no total: part of one would mislead.
  const figures = currenciesOf(accounts).map((currency) => {
    const balances = accounts
      .filter((account) => account.currency === currency)
      .map((account) => account.book_balance);
    const known = balances.every((value): value is string => !!value && isMoneyString(value));
    return formatAmount(known ? total(balances as string[]) : null, currency);
  });
  const review = accounts.reduce((sum, account) => sum + account.to_review_count, 0);
  return (
    <Tile
      id="home-bank"
      area="banking"
      icon="bank"
      name="In the bank"
      what="bank accounts"
      query={query}
      href={bankHref(accounts)}
      figure={figures[0] ?? "No accounts"}
      others={figures.slice(1)}
      note={
        accounts.length === 0
          ? "Add your bank"
          : [
              accounts.length > 1 ? `${accounts.length} accounts` : null,
              review > 0 ? `${review} to review` : "All reviewed",
            ]
              .filter(Boolean)
              .join(" · ")
      }
    />
  );
}

/** This month's net over the months before it, on a zero line: a profit rises
 * from it and a loss hangs below it. The latest month is the solid one. */
function Spark({ rows }: { rows: IncomeMonth[] }): React.JSX.Element {
  const largest = rows.reduce((most, row) => {
    const value = scaled(row.net_profit);
    const best = scaled(most);
    return (value < 0n ? -value : value) > (best < 0n ? -best : best) ? row.net_profit : most;
  }, "0.0000");
  const bars = rows.map((row) => {
    const net = scaled(row.net_profit);
    return {
      month: row.month,
      sign: net < 0n ? "loss" : net > 0n ? "profit" : "none",
      share: moneyShare(isMoneyString(row.net_profit) ? row.net_profit : "0.0000", largest),
    } as const;
  });
  const tallest = (sign: "profit" | "loss") =>
    bars.reduce((most, bar) => (bar.sign === sign && bar.share > most ? bar.share : most), 0);
  const up = tallest("profit");
  const span = up + tallest("loss");
  /** The zero line, as a distance from the top of the picture. */
  const zero = span > 0 ? (up / span) * 100 : 100;
  return (
    <span aria-hidden="true" className="flex h-10 gap-1">
      {bars.map(({ month, sign, share }, index) => {
        const height = `${span > 0 ? (share / span) * 100 : 0}%`;
        const fill = index === bars.length - 1 ? "bg-on-area" : "bg-on-area-faint";
        return (
          <span key={month} data-month={month} className="relative flex-1">
            <span className="lm-spark-zero bg-on-area-faint" style={{ top: `${zero}%` }} />
            {sign === "none" ? null : (
              <span
                data-sign={sign}
                className={`lm-spark-bar lm-spark-${sign} ${fill}`}
                style={
                  sign === "loss"
                    ? { top: `${zero}%`, height }
                    : { bottom: `${100 - zero}%`, height }
                }
              />
            )}
          </span>
        );
      })}
    </span>
  );
}

function ProfitTile(): React.JSX.Element {
  const tenant = useActiveTenant();
  const query = useQuery({
    queryKey: listKeys.income(tenant),
    staleTime: stale.reports,
    queryFn: ({ signal }) => incomeStatementMonthly(PROFIT_MONTHS, { signal }),
  });
  const months = query.data ?? [];
  const posted = months.some((m) => scaled(m.income) !== 0n || scaled(m.expense) !== 0n);
  const series = (posted ? currenciesOf(months) : []).map((currency) => ({
    currency,
    rows: months
      .filter((m) => m.currency === currency)
      .sort((a, b) => a.month.localeCompare(b.month)),
  }));
  const latest = series.map(({ currency, rows }) => {
    const net = rows[rows.length - 1]!.net_profit;
    return { loss: scaled(net) < 0n, text: formatAmount(net, currency) };
  });
  const loss = latest[0]?.loss ?? false;
  return (
    <Tile
      id="home-profit"
      area="accounting"
      icon="trend"
      name={loss ? "Loss" : "Profit"}
      what="profit"
      query={query}
      href="/app/tools/reports"
      figure={latest[0]?.text ?? "Nothing yet"}
      // The tile's name speaks for the first currency only.
      others={latest.slice(1).map((other) => (other.loss ? `${other.text} loss` : other.text))}
      note={posted ? "This month" : `Nothing posted in ${PROFIT_MONTHS} months.`}
      picture={series[0] ? <Spark rows={series[0].rows} /> : null}
      details={series.map(({ currency, rows }) => (
        <ul key={currency} aria-label={`Net profit by month, ${currency}`} className="sr-only">
          {rows.map((row) => (
            <li key={row.month}>
              {`${monthWords(row.month, true)}: ${scaled(row.net_profit) < 0n ? "net loss" : "net profit"} ${formatAmount(row.net_profit, currency)}`}
            </li>
          ))}
        </ul>
      ))}
    />
  );
}

const OWED = {
  in: {
    id: "home-receivables",
    kind: "INVOICE",
    area: "sales",
    icon: "money-in",
    name: "Owed to you",
    what: "what you are owed",
    list: "/app/money/incoming",
    empty: "Nothing to collect.",
  },
  out: {
    id: "home-payables",
    kind: "BILL",
    area: "purchases",
    icon: "money-out",
    name: "To pay",
    what: "what you owe",
    list: "/app/money/bills",
    empty: "Nothing to pay.",
  },
} as const;

/** One bar: the solid part is what is overdue. */
function Meter({ share }: { share: number }): React.JSX.Element {
  return (
    <span aria-hidden="true" className="flex h-3 overflow-hidden rounded-full bg-on-area-faint">
      <span data-overdue className="lm-meter bg-on-area" style={{ width: `${share * 100}%` }} />
    </span>
  );
}

function OwedTile({ side }: { side: keyof typeof OWED }): React.JSX.Element {
  const tile = OWED[side];
  const query = useStatusTotals(tile.kind);
  // Drafts and unapproved documents are not owed yet.
  const open = (query.data ?? []).filter(
    (row) => row.count > 0 && (row.bucket === "OVERDUE" || row.bucket === "AWAITING_PAYMENT"),
  );
  const sums = currenciesOf(open)
    .sort()
    .map((currency) => {
      const rows = open.filter((row) => row.currency === currency);
      const late = rows.filter((row) => row.bucket === "OVERDUE");
      const whole = total(rows.map((row) => row.total));
      const overdue = total(late.map((row) => row.total));
      return { currency, whole, overdue, late: late.length > 0 };
    });
  const first = sums[0];
  return (
    <Tile
      id={tile.id}
      area={tile.area}
      icon={tile.icon}
      name={tile.name}
      what={tile.what}
      query={query}
      href={tile.list}
      figure={first ? formatAmount(first.whole, first.currency) : "Nothing"}
      others={sums.slice(1).map((sum) => {
        const whole = formatAmount(sum.whole, sum.currency);
        return sum.late ? `${whole} · ${formatAmount(sum.overdue, sum.currency)} overdue` : whole;
      })}
      note={
        !first
          ? tile.empty
          : first.late
            ? `${formatAmount(first.overdue, first.currency)} overdue`
            : "None overdue"
      }
      picture={first ? <Meter share={moneyShare(first.overdue, first.whole)} /> : null}
    />
  );
}

export function MoneyTiles(): React.JSX.Element {
  return (
    <div className="@container">
      <ul aria-label="Your money" className="grid grid-cols-2 gap-3 @3xl:grid-cols-4">
        <BankTile />
        <ProfitTile />
        <OwedTile side="in" />
        <OwedTile side="out" />
      </ul>
    </div>
  );
}
