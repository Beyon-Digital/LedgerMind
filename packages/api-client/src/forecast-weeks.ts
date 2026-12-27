import { scaledMoney } from "./money";

/** One amount of a forecast, as the server lists them: a line for each measure
 * of each week. Money going out is negative. */
export interface ForecastLine {
  week_index: number;
  week_start: string;
  week_end: string;
  measure: string;
  amount: string;
}

/** A week of a forecast on one line. */
export interface ForecastWeek {
  week_index: number;
  week_start: string;
  week_end: string;
  /** Approved and expected money together, exact. */
  money_in: string;
  money_out: string;
  /** The balance the week ends on if everything expected happens. */
  close: string | null;
  /** The same, counting only money that is confirmed or approved. */
  confirmed_close: string | null;
}

function plain(total: bigint): string {
  const abs = total < 0n ? -total : total;
  const text = `${abs / 10000n}.${String(abs % 10000n).padStart(4, "0")}`;
  return total < 0n ? `-${text}` : text;
}

/** Week 0 is today with everything overdue; the rest follow in order. */
export function forecastWeeks(lines: readonly ForecastLine[]): ForecastWeek[] {
  const weeks = new Map<number, ForecastLine[]>();
  for (const line of lines) {
    const week = weeks.get(line.week_index);
    if (week) week.push(line);
    else weeks.set(line.week_index, [line]);
  }
  return [...weeks.entries()]
    .sort(([a], [b]) => a - b)
    .map(([week_index, own]) => {
      const amount = (measure: string): string | null =>
        own.find((l) => l.measure === measure)?.amount ?? null;
      const both = (end: "IN" | "OUT"): string =>
        plain(
          scaledMoney(amount(`SCHEDULED_${end}`)) +
            scaledMoney(amount(`EXPECTED_${end}`)),
        );
      return {
        week_index,
        week_start: own[0]!.week_start,
        week_end: own[0]!.week_end,
        money_in: both("IN"),
        money_out: both("OUT"),
        close: amount("PROJECTED_CLOSE"),
        confirmed_close: amount("FLOOR_CLOSE"),
      };
    });
}
