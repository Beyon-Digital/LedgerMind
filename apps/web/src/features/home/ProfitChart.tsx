//! This month's net as the large figure over the months before it, on a zero
//! baseline: profit rises from it and a loss hangs below it, saying "loss".

import { formatAmount, isMoneyString, moneyShare, scaledMoney } from "@finops/api-client";

import type { IncomeMonth } from "../lists/api";
import { monthWords } from "./CashFlowChart";
import "./home.css";

const scaled = (value: string) => (isMoneyString(value) ? scaledMoney(value) : 0n);
const magnitude = (value: bigint) => (value < 0n ? -value : value);

export function ProfitChart({
  currency,
  rows,
}: {
  currency: string;
  rows: IncomeMonth[];
}): React.JSX.Element {
  const latest = rows[rows.length - 1]!;
  const loss = scaled(latest.net_profit) < 0n;
  const largest = rows.reduce(
    (most, row) =>
      magnitude(scaled(row.net_profit)) > magnitude(scaled(most)) ? row.net_profit : most,
    "0.0000",
  );
  const bars = rows.map((row) => {
    const net = scaled(row.net_profit);
    return {
      row,
      sign: net < 0n ? "loss" : net > 0n ? "profit" : "none",
      share: moneyShare(isMoneyString(row.net_profit) ? row.net_profit : "0.0000", largest),
    } as const;
  });
  const tallest = (sign: "profit" | "loss") =>
    bars.reduce((most, bar) => (bar.sign === sign && bar.share > most ? bar.share : most), 0);
  const up = tallest("profit");
  const span = up + tallest("loss");
  /** The zero line, as a distance from the top of the plot. */
  const zero = span > 0 ? (up / span) * 100 : 100;
  return (
    <div className="flex min-w-0 flex-col gap-3">
      <div className="flex min-w-0 flex-col">
        <span className={`text-sm font-medium ${loss ? "text-danger" : "text-text-2"}`}>
          {loss ? "Net loss" : "Net profit"}
        </span>
        <span className="max-w-full overflow-x-auto text-3xl font-semibold whitespace-nowrap tabular-nums text-text">
          {formatAmount(latest.net_profit, currency)}
        </span>
      </div>
      <ul aria-label={`Net profit by month, ${currency}`} className="flex">
        {bars.map(({ row, sign, share }) => {
          // This month is picked out by its bold label, not by another colour.
          const current = row === latest;
          const words = `${monthWords(row.month, true)}: ${sign === "loss" ? "net loss" : "net profit"} ${formatAmount(row.net_profit, currency)}`;
          const height = `${span > 0 ? (share / span) * 100 : 0}%`;
          return (
            <li key={row.month} title={words} className="flex min-w-0 flex-1 flex-col items-center">
              <span className="sr-only">{words}</span>
              <span aria-hidden="true" className="lm-profit-plot">
                <span className="lm-profit-zero" style={{ top: `${zero}%` }} />
                {sign === "none" ? null : (
                  <span
                    data-sign={sign}
                    className={`lm-profit-bar lm-profit-${sign}`}
                    style={
                      sign === "loss"
                        ? { top: `${zero}%`, height }
                        : { bottom: `${100 - zero}%`, height }
                    }
                  />
                )}
              </span>
              <span
                aria-hidden="true"
                className={`text-xs ${current ? "font-semibold text-text" : "text-text-2"}`}
              >
                {monthWords(row.month)}
              </span>
              <span aria-hidden="true" className="min-h-4 text-xs font-medium text-danger">
                {sign === "loss" ? "loss" : ""}
              </span>
            </li>
          );
        })}
      </ul>
    </div>
  );
}
