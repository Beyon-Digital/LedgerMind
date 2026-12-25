//! `/app/tools/reports/budgets`: every budget of the books, with what it comes
//! to and whether it is in force.

import { useQuery } from "@tanstack/react-query";
import { ChartColumn, Plus } from "@finops/ui/icons";
import { budgets, formatAmount } from "@finops/api-client";
import { PageHeader } from "@finops/ui";
import { Badge, Button, EmptyState, InlineError, Skeleton } from "@finops/ui/primitives";

import { HeaderAction } from "../../../app/HeaderAction";
import { stale } from "../../../lib/query";
import { Link, navigate } from "../../../lib/router";
import { useActiveTenant } from "../../../lib/ui-hooks";
import { useMay } from "../../payment-runs/parts";
import { describeRange } from "../period";
import { BUDGETS_HREF, BUDGET_STATUS, budgetHref, budgetKeys } from "./model";

export function BudgetsPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const may = useMay()("period:close");
  const query = useQuery({
    queryKey: budgetKeys.list(tenant),
    queryFn: ({ signal }) => budgets.list({ signal }),
    staleTime: stale.reports,
  });
  const add = () => navigate(`${BUDGETS_HREF}/new`);
  return (
    <div className="mx-auto flex w-full max-w-app flex-col gap-4">
      <PageHeader
        title="Budgets"
        actions={
          <>
            <HeaderAction
              icon={ChartColumn}
              label="Budget against actual"
              href="/app/tools/reports?report=budget"
            />
            {may ? <HeaderAction icon={Plus} label="New budget" primary onClick={add} /> : null}
          </>
        }
      />
      {query.isPending ? (
        <div role="status" aria-label="Loading budgets" className="flex flex-col gap-2">
          <Skeleton className="h-12 w-full" />
          <Skeleton className="h-12 w-full" />
        </div>
      ) : query.error ? (
        <InlineError
          message="Couldn’t load the budgets."
          action={
            <Button size="compact" onClick={() => void query.refetch()}>
              Try again
            </Button>
          }
        />
      ) : query.data.length === 0 ? (
        <EmptyState
          icon="chart"
          message="No budgets yet."
          action={
            may ? (
              <Button variant="primary" onClick={add}>
                New budget
              </Button>
            ) : undefined
          }
        />
      ) : (
        <ul
          aria-label="Budgets"
          className="m-0 flex list-none flex-col divide-y divide-border border-y border-border p-0"
        >
          {query.data.map((budget) => (
            <li key={budget.budget_id}>
              <Link
                href={budgetHref(budget.budget_id)}
                className="flex min-h-11 items-center justify-between gap-4 py-3 no-underline"
              >
                <span className="flex min-w-0 flex-col gap-1">
                  <span className="flex flex-wrap items-center gap-2 text-base font-medium text-text">
                    {budget.name}
                    <Badge tone={BUDGET_STATUS[budget.status].tone}>
                      {BUDGET_STATUS[budget.status].label}
                    </Badge>
                  </span>
                  <span className="text-sm text-text-2">
                    {budget.fiscal_year} ·{" "}
                    {describeRange({ start: budget.start_date, end: budget.end_date })}
                  </span>
                </span>
                <span className="flex flex-col items-end gap-1 whitespace-nowrap text-right">
                  <span className="text-base tabular-nums text-text">
                    {formatAmount(budget.net_total, budget.currency)}
                  </span>
                  <span className="text-xs text-text-3">Net</span>
                </span>
              </Link>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
