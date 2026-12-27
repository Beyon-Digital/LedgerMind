import { expect, it } from "vitest";

import { forecastWeeks, type ForecastLine } from "./forecast-weeks";

const line = (
  week_index: number,
  measure: string,
  amount: string,
): ForecastLine => ({
  week_index,
  week_start: `2026-12-2${week_index}`,
  week_end: `2026-12-2${week_index}`,
  measure,
  amount,
});

it("puts each week on one line, in order and to the last digit", () => {
  const weeks = forecastWeeks([
    line(1, "EXPECTED_IN", "26250.7500"),
    line(1, "EXPECTED_OUT", "-35000.0000"),
    line(1, "PROJECTED_CLOSE", "516770.7500"),
    line(0, "OPEN_CONFIRMED", "443019.5000"),
    line(0, "SCHEDULED_IN", "0.1000"),
    line(0, "EXPECTED_IN", "0.2000"),
    // Part of what is expected, not more of it.
    line(0, "OVERDUE_IN", "0.2000"),
    line(0, "SCHEDULED_OUT", "-77300.0000"),
    line(0, "EXPECTED_OUT", "-69700.0000"),
    line(0, "FLOOR_CLOSE", "365719.5000"),
    line(0, "PROJECTED_CLOSE", "525520.0000"),
  ]);
  expect(weeks).toEqual([
    {
      week_index: 0,
      week_start: "2026-12-20",
      week_end: "2026-12-20",
      money_in: "0.3000",
      money_out: "-147000.0000",
      close: "525520.0000",
      confirmed_close: "365719.5000",
    },
    {
      week_index: 1,
      week_start: "2026-12-21",
      week_end: "2026-12-21",
      money_in: "26250.7500",
      money_out: "-35000.0000",
      close: "516770.7500",
      confirmed_close: null,
    },
  ]);
  expect(forecastWeeks([])).toEqual([]);
});
