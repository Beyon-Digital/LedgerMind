import { cleanup, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, expect, it, vi } from "vitest";

import { RoutePage } from "../../app/routes";

vi.mock("./BillNewPage", () => ({ BillNewPage: () => <p>bill entry form</p> }));
vi.mock("./BillReviewPage", () => ({
  BillReviewPage: ({ billId }: { billId: string }) => <p>review {billId}</p>,
}));

afterEach(cleanup);

const mount = (path: string) =>
  render(
    <QueryClientProvider client={new QueryClient()}>
      <RoutePage path={path} />
    </QueryClientProvider>,
  );

it("opens the entry form at /app/money/bills/new, not the review page for a bill called new", async () => {
  mount("/app/money/bills/new");
  expect(await screen.findByText("bill entry form")).toBeVisible();
  expect(screen.queryByText("review new")).toBeNull();
});

it("still opens a bill's review page by id", async () => {
  mount("/app/money/bills/bill-7");
  expect(await screen.findByText("review bill-7")).toBeVisible();
});
