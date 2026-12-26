import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

import * as finance from "../../lib/finance";
import * as workbench from "../../lib/workbench";
import { TreasuryPage } from "./TreasuryPage";

const run = (id: string, as_of: string) =>
  ({
    forecast_run_id: id,
    kind: "BASELINE",
    as_of,
    horizon_weeks: 13,
    functional_currency: "INR",
    stale_sources: false,
  }) as unknown as workbench.ForecastRunRow;

beforeEach(() => {
  vi.spyOn(finance, "usePrimaryBook").mockReturnValue({
    data: "book-1",
    isLoading: false,
    error: null,
  } as unknown as ReturnType<typeof finance.usePrimaryBook>);
  vi.spyOn(workbench, "listBookOptions").mockResolvedValue([]);
  // Never answers: the position tiles are not what is tested here.
  vi.spyOn(workbench, "getCashPositions").mockReturnValue(new Promise(() => undefined));
  vi.spyOn(workbench, "listForecastRuns").mockResolvedValue([
    run("newest", "2026-10-08"),
    run("older", "2026-10-01"),
  ]);
  vi.spyOn(workbench, "getForecast").mockResolvedValue({
    ...run("newest", "2026-10-08"),
    lines: [],
    manifest: null,
  });
  vi.spyOn(workbench, "listTreasurySuggestions").mockResolvedValue([]);
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

it("shows the newest forecast first, with the rest behind tabs", async () => {
  const user = userEvent.setup();
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  render(
    <QueryClientProvider client={client}>
      <TreasuryPage />
    </QueryClientProvider>,
  );
  expect(await screen.findByText(/As of Oct 8, 2026/)).toBeInTheDocument();
  expect(workbench.listForecastRuns).toHaveBeenCalledWith("book-1", 20, expect.anything());
  expect(workbench.getForecast).toHaveBeenCalledWith("newest", expect.anything());
  expect(workbench.listTreasurySuggestions).not.toHaveBeenCalled();

  await user.click(screen.getByRole("tab", { name: "Past forecasts" }));
  await user.click(await screen.findByRole("button", { name: /Oct 1, 2026/ }));
  expect(workbench.getForecast).toHaveBeenCalledWith("older", expect.anything());

  await user.click(screen.getByRole("tab", { name: "Suggestions" }));
  expect(await screen.findByText("No suggestions")).toBeInTheDocument();
});
