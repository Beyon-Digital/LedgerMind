import { useMemo, useState } from "react";
import { useInfiniteQuery, useQueryClient } from "@tanstack/react-query";
import { commandIdempotencyKey, formatAmount, type ExecutionResult } from "@finops/api-client";
import { Plus } from "@finops/ui/icons";

import { PageHeader } from "@finops/ui";
import {
  Badge,
  Button,
  EmptyState,
  Field,
  IconChip,
  InlineError,
  PaginationLoadMore,
  Select,
  Skeleton,
} from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { formatDate } from "../../lib/dates";
import { usePrimaryBook } from "../../lib/finance";
import { useNewParam } from "../../lib/new-param";
import { navigate } from "../../lib/router";
import { queryError } from "../../lib/ui-hooks";
import {
  BulkBar,
  exportRows,
  ListTable,
  ListTools,
  moneyOrder,
  SortReach,
  useListSelection,
  useListView,
  useSortedRows,
  type BulkAction,
  type ListColumn,
} from "../common/list";
import { initialsOf } from "../money-in/shared";
import { ClaimActions } from "./ClaimActions";
import {
  cancelClaimWithReason,
  decideClaim,
  expenseKeys,
  isZeroMoney,
  LIFECYCLE_LABELS,
  listClaims,
  outcomeOf,
  postApprovedClaim,
  submitForReview,
  type ClaimLifecycle,
  type ClaimRow,
  type EmployeeOption,
  type ReviewAction,
} from "./api";
import { EmployeePicker } from "./EmployeePicker";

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

function claimDate(value: string): string {
  return formatDate(value, { month: "short", day: "numeric", year: "numeric" }) ?? value;
}

const statusWords = (claim: ClaimRow) => LIFECYCLE_LABELS[claim.lifecycle] ?? claim.lifecycle;

const COLUMNS: ListColumn<ClaimRow>[] = [
  {
    id: "claimant",
    label: "Claimant",
    lead: true,
    sortBy: (claim) => claim.employee_name,
    csv: [{ label: "Claimant", value: (claim) => claim.employee_name }],
    cell: (claim) => (
      <span className="flex min-w-0 items-center gap-3">
        <IconChip
          icon="expenses"
          initials={initialsOf(claim.employee_name)}
          size="sm"
          className="hidden md:inline-flex"
        />
        <span className="min-w-0 text-base font-medium">
          {claim.employee_name ?? "Unnamed employee"}
        </span>
      </span>
    ),
  },
  {
    id: "reference",
    label: "Reference",
    sortBy: (claim) => claim.claim_reference,
    csv: [{ label: "Reference", value: (claim) => claim.claim_reference }],
    cell: (claim) => <span className="whitespace-nowrap">{claim.claim_reference}</span>,
  },
  {
    id: "date",
    label: "Date",
    sortBy: (claim) => claim.report_date,
    csv: [{ label: "Date", value: (claim) => claim.report_date.slice(0, 10) }],
    cell: (claim) => <span className="whitespace-nowrap">{claimDate(claim.report_date)}</span>,
  },
  {
    id: "status",
    label: "Status",
    sortBy: (claim) => Object.keys(LIFECYCLE_LABELS).indexOf(claim.lifecycle),
    csv: [{ label: "Status", value: statusWords }],
    cell: (claim) => <Badge tone={badgeTone(claim.lifecycle)}>{statusWords(claim)}</Badge>,
  },
  {
    id: "amount",
    label: "Amount",
    numeric: true,
    phone: "end",
    sortBy: (claim) => moneyOrder(claim.personal_total, claim.currency),
    csv: [
      { label: "Amount", value: (claim) => claim.personal_total },
      { label: "Card amount", value: (claim) => claim.card_total },
      { label: "Currency", value: (claim) => claim.currency },
    ],
    cell: (claim) => (
      <>
        <span className="block font-medium">
          {formatAmount(claim.personal_total, claim.currency)}
        </span>
        {isZeroMoney(claim.card_total) ? null : (
          <span className="block text-xs text-text-3">
            card {formatAmount(claim.card_total, claim.currency)}
          </span>
        )}
      </>
    ),
  },
  {
    id: "actions",
    label: "Actions",
    controls: true,
    cell: (claim) => <ClaimActions claim={claim} />,
  },
];

const claimId = (claim: ClaimRow) => claim.claim_id;
const claimTitle = (claim: ClaimRow) =>
  `${claim.employee_name ?? "Unnamed employee"} ${claim.claim_reference}`;

/** The review steps for many claims: the same command as on each row, once per
 * claim, only where the claim is at that step. */
function useClaimActions(): BulkAction<ClaimRow>[] {
  const book = usePrimaryBook();
  const key = (action: ReviewAction, claim: ClaimRow, attempt: string) =>
    commandIdempotencyKey(`expenses.claim.${action}`, { claim_id: claim.claim_id, attempt });
  const check = (action: ReviewAction, result: ExecutionResult) => {
    const outcome = outcomeOf(action, result);
    if (outcome.kind !== "ok") throw new Error(outcome.message);
  };
  return [
    {
      id: "submit",
      label: "Submit",
      done: "submitted",
      applies: (claim) => claim.lifecycle === "DRAFT",
      run: async (claim, { attempt }) =>
        check("submit", await submitForReview(claim, key("submit", claim, attempt))),
    },
    {
      id: "approve",
      label: "Approve",
      done: "approved",
      applies: (claim) => claim.lifecycle === "SUBMITTED",
      run: async (claim, { attempt }) =>
        check(
          "approve",
          await decideClaim(claim.claim_id, "APPROVE", null, key("approve", claim, attempt)),
        ),
    },
    {
      id: "post",
      label: "Post",
      done: "posted",
      consequence: "Each posts to the books on its own date.",
      applies: (claim) => claim.lifecycle === "APPROVED",
      run: async (claim, { attempt }) => {
        if (!book.data) throw new Error("This workspace has no books yet.");
        check("post", await postApprovedClaim(claim, book.data, key("post", claim, attempt)));
      },
    },
    {
      id: "reject",
      label: "Reject",
      done: "rejected",
      danger: true,
      consequence: "The employees won't be reimbursed.",
      reason: { required: false },
      applies: (claim) => claim.lifecycle === "SUBMITTED",
      run: async (claim, { attempt, reason }) =>
        check(
          "reject",
          await decideClaim(
            claim.claim_id,
            "REJECT",
            reason || null,
            key("reject", claim, attempt),
          ),
        ),
    },
    {
      id: "cancel",
      // "Cancel" alone would read as closing the bar.
      label: "Cancel claim",
      done: "cancelled",
      danger: true,
      consequence: "A cancelled claim can't be submitted again.",
      reason: { required: true },
      applies: (claim) => claim.lifecycle === "DRAFT",
      run: async (claim, { attempt, reason }) =>
        check(
          "cancel",
          await cancelClaimWithReason(claim.claim_id, reason, key("cancel", claim, attempt)),
        ),
    },
  ];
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

  const queryClient = useQueryClient();
  const loaded = useMemo(
    () => claims.data?.pages.flatMap((page) => page.items) ?? [],
    [claims.data],
  );
  const view = useListView<ClaimRow>({
    list: "claims",
    columns: COLUMNS,
    filters: {
      status: filter.lifecycle,
      claimant: claimant?.id ?? "",
      claimantName: claimant?.label ?? "",
    },
    onFilters: (next) => {
      setStatus(next.status || "ALL");
      setClaimant(
        next.claimant ? { id: next.claimant, label: next.claimantName ?? "Claimant" } : null,
      );
    },
  });
  const { rows, loadingAll, partial } = useSortedRows(view, loaded, claims);
  const selection = useListSelection(rows.map(claimId));
  const actions = useClaimActions();
  const filtered = filter.lifecycle !== "" || filter.employeePartyId !== "";
  const newClaim = () => navigate("/app/tools/expense");
  useNewParam(newClaim);

  return (
    <div className="lm-page">
      <PageHeader
        title="Expenses"
        actions={
          <>
            <ListTools view={view} rows={rows} file="expense-claims" />
            <HeaderAction icon={Plus} label="New claim" primary onClick={newClaim} />
          </>
        }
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
          <ListTable
            label="Expense claims"
            view={view}
            rows={rows}
            rowId={claimId}
            rowName={claimTitle}
            selection={selection}
            busy={loadingAll}
          />
          <PaginationLoadMore
            hasMore={claims.hasNextPage}
            pending={claims.isFetchingNextPage || loadingAll}
            onLoadMore={() => void claims.fetchNextPage()}
            label="Show more"
          />
          {partial ? <SortReach count={rows.length} /> : null}
          <BulkBar
            rows={rows}
            selection={selection}
            rowId={claimId}
            rowName={claimTitle}
            noun={{ one: "claim", many: "claims" }}
            actions={actions}
            onExport={(chosen) => exportRows("expense-claims", view.visible, chosen)}
            onDone={() => void queryClient.invalidateQueries({ queryKey: expenseKeys.claims() })}
          />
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
