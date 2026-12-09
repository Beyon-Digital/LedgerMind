import { useState } from "react";
import { useInfiniteQuery } from "@tanstack/react-query";
import { Plus } from "@finops/ui/icons";

import { PageHeader } from "@finops/ui";
import {
  Badge,
  Button,
  EmptyState,
  Field,
  IconChip,
  InlineError,
  Select,
  Skeleton,
} from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { useNewParam } from "../../lib/new-param";
import { navigate } from "../../lib/router";
import { queryError } from "../../lib/ui-hooks";
import { initialsOf } from "../money-in/shared";
import { ClaimActions } from "./ClaimActions";
import {
  expenseKeys,
  isZeroMoney,
  LIFECYCLE_LABELS,
  listClaims,
  type ClaimLifecycle,
  type ClaimRow,
  type EmployeeOption,
} from "./api";
import { EmployeePicker } from "./EmployeePicker";
import { formatAmount } from "@finops/api-client";

const PAGE_SIZE = 25;

const STATUS_OPTIONS = [
  { value: "ALL", label: "All statuses" },
  ...(Object.keys(LIFECYCLE_LABELS) as ClaimLifecycle[]).map((value) => ({
    value,
    label: LIFECYCLE_LABELS[value],
  })),
];

function badgeTone(lifecycle: ClaimLifecycle): "neutral" | "success" | "danger" {
  if (lifecycle === "POSTED") return "success";
  if (lifecycle === "REJECTED" || lifecycle === "DUPLICATE") return "danger";
  return "neutral";
}

function formatDate(value: string): string {
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return value;
  return date.toLocaleDateString("en-US", { month: "short", day: "numeric", year: "numeric" });
}

function ClaimItem({ claim }: { claim: ClaimRow }) {
  const showCard = !isZeroMoney(claim.card_total);
  return (
    <li
      data-testid="claim-row"
      className="flex flex-col gap-3 border-b border-border py-3 sm:flex-row sm:items-center sm:justify-between"
    >
      <div className="flex min-w-0 items-center gap-3">
        <IconChip icon="expenses" initials={initialsOf(claim.employee_name)} />
        <div className="flex min-w-0 flex-col">
          <span className="truncate text-sm font-medium text-text">
            {claim.employee_name ?? "Unnamed employee"}
          </span>
          <span className="truncate text-xs text-text-3">
            {claim.claim_reference} · {formatDate(claim.report_date)}
          </span>
        </div>
      </div>
      <div className="flex flex-wrap items-center gap-x-6 gap-y-2 sm:justify-end">
        <div className="flex flex-col sm:items-end">
          <span className="text-sm font-medium whitespace-nowrap text-text tabular-nums">
            {formatAmount(claim.personal_total, claim.currency)}
          </span>
          {showCard ? (
            <span className="text-xs whitespace-nowrap text-text-3 tabular-nums">
              card {formatAmount(claim.card_total, claim.currency)}
            </span>
          ) : null}
        </div>
        <Badge tone={badgeTone(claim.lifecycle)}>
          {LIFECYCLE_LABELS[claim.lifecycle] ?? claim.lifecycle}
        </Badge>
        <ClaimActions claim={claim} />
      </div>
    </li>
  );
}

function ListSkeleton() {
  return (
    <div role="status" aria-label="Loading claims" className="flex flex-col">
      {[0, 1, 2, 3].map((row) => (
        <div
          key={row}
          className="flex items-center justify-between gap-4 border-b border-border py-3"
        >
          <div className="flex flex-col gap-2">
            <Skeleton className="h-4 w-40" />
            <Skeleton className="h-3 w-56" />
          </div>
          <Skeleton className="h-4 w-24" />
        </div>
      ))}
    </div>
  );
}

/** Expense claims: filter, review and move them along. */
export function ClaimsListPage(): React.JSX.Element {
  const [status, setStatus] = useState("ALL");
  const [claimant, setClaimant] = useState<EmployeeOption | null>(null);
  const filter = { lifecycle: status === "ALL" ? "" : status, employeePartyId: claimant?.id ?? "" };

  const claims = useInfiniteQuery({
    queryKey: expenseKeys.claimList(filter),
    initialPageParam: null as string | null,
    queryFn: ({ pageParam }) =>
      listClaims({
        lifecycle: filter.lifecycle,
        employee_party_id: filter.employeePartyId,
        limit: PAGE_SIZE,
        cursor: pageParam,
      }),
    getNextPageParam: (last) => last.next_cursor,
    retry: false,
  });

  const rows = claims.data?.pages.flatMap((page) => page.items) ?? [];
  const filtered = filter.lifecycle !== "" || filter.employeePartyId !== "";
  const newClaim = () => navigate("/app/tools/expense");
  useNewParam(newClaim);

  return (
    <div className="lm-page">
      <PageHeader
        title="Expenses"
        actions={<HeaderAction icon={Plus} label="New claim" primary onClick={newClaim} />}
      />
      <div className="grid gap-4 sm:grid-cols-2">
        <Field label="Status">
          {(control) => (
            <Select
              {...control}
              value={status}
              onValueChange={setStatus}
              options={STATUS_OPTIONS}
            />
          )}
        </Field>
        <Field label="Claimant">
          {(control) => (
            <EmployeePicker
              id={control.id}
              value={claimant}
              onChange={setClaimant}
              clearable
              allowAdd={false}
              placeholder="Anyone"
            />
          )}
        </Field>
      </div>
      {claims.isLoading ? (
        <ListSkeleton />
      ) : claims.isError && !claims.isFetchNextPageError ? (
        <InlineError
          message={`Couldn't load claims. ${queryError(claims.error)}`}
          action={
            <Button size="compact" onClick={() => void claims.refetch()}>
              Try again
            </Button>
          }
        />
      ) : rows.length === 0 ? (
        <EmptyState
          icon={filtered ? "search" : "expenses"}
          message={filtered ? "No matching claims" : "No expense claims yet."}
          action={
            <Button onClick={newClaim}>
              <Plus aria-hidden="true" />
              New claim
            </Button>
          }
        />
      ) : (
        <>
          <ul className="flex flex-col border-t border-border" aria-label="Expense claims">
            {rows.map((claim) => (
              <ClaimItem key={claim.claim_id} claim={claim} />
            ))}
          </ul>
          {claims.hasNextPage ? (
            <div>
              <Button
                onClick={() => void claims.fetchNextPage()}
                disabled={claims.isFetchingNextPage}
              >
                {claims.isFetchingNextPage ? "Loading" : "Show more"}
              </Button>
            </div>
          ) : null}
          {claims.isFetchNextPageError ? (
            <InlineError
              message={`Couldn't load more claims. ${queryError(claims.error)}`}
              action={
                <Button size="compact" onClick={() => void claims.fetchNextPage()}>
                  Try again
                </Button>
              }
            />
          ) : null}
        </>
      )}
    </div>
  );
}
