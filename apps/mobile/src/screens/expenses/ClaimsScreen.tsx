//! Expense claims: whose it is, what it comes to and where it
//! stands. Opening one offers what can be done with it now.

import React, { useState } from "react";
import { useRouter } from "expo-router";
import { useInfiniteQuery } from "@tanstack/react-query";
import { CLAIM_SORTS, formatMoney, type ClaimSort } from "@finops/api-client";
import {
  Button,
  DataCard,
  FilterChips,
  ListRow,
  PaginationLoadMore,
  type BadgeTone,
  type FilterChip,
} from "@finops/ui-native";
import type { IconName } from "@finops/icons";

import { ScreenShell } from "../../components/shell";
import {
  CLAIM_WORDS,
  claimKeys,
  listClaims,
  type ClaimRow,
} from "../../lib/changes";
import { stale } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { isZeroMoney } from "../money/model";
import { OrderPicker } from "../../components/order-picker";
import { CLAIM_ORDERS, useListOrder } from "../../lib/list-order";

type Filter = "ALL" | "SUBMITTED" | "APPROVED" | "POSTED" | "DRAFT";

const FILTERS: FilterChip<Filter>[] = (
  [
    ["ALL", "All", "expenses"],
    ["SUBMITTED", CLAIM_WORDS.SUBMITTED, "inbox"],
    ["APPROVED", CLAIM_WORDS.APPROVED, "check"],
    ["POSTED", CLAIM_WORDS.POSTED, "accounting"],
    ["DRAFT", CLAIM_WORDS.DRAFT, "document"],
  ] as [Filter, string, IconName][]
).map(([value, label, icon]) => ({ value, label, icon }));

export const CLAIM_TONE: Record<string, BadgeTone> = {
  SUBMITTED: "accent",
  APPROVED: "warning",
  POSTED: "success",
  REJECTED: "danger",
  DUPLICATE: "danger",
};

/** What the claim comes to: the person's own part, and the card's when there
 * is one. Never one figure made of both. */
/** What is owed to the person, and what went on a company card. */
function amountsOf(claim: ClaimRow): { amount: string; card?: string } {
  const own = formatMoney(claim.personal_total, claim.currency);
  const card = formatMoney(claim.card_total, claim.currency);
  if (isZeroMoney(claim.card_total)) return { amount: own };
  if (isZeroMoney(claim.personal_total)) return { amount: card };
  return { amount: own, card: `+ ${card} card` };
}

export function ClaimsScreen(): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const [filter, setFilter] = useState<Filter>("ALL");
  const ordering = useListOrder<ClaimSort>(CLAIM_SORTS, CLAIM_ORDERS);
  const claims = useInfiniteQuery({
    queryKey: [...claimKeys.list(tenant, filter), ordering.params],
    staleTime: stale.feed,
    initialPageParam: "",
    queryFn: ({ pageParam, signal }) =>
      listClaims(
        {
          lifecycle: filter === "ALL" ? undefined : filter,
          ...ordering.params,
          cursor: pageParam || null,
        },
        { signal },
      ),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const rows = claims.data?.pages.flatMap((page) => page.items) ?? [];
  const create = () => router.push("/tools/expense" as never);
  return (
    <ScreenShell
      route="/expenses"
      measure="list"
      title="Expenses"
      headerActions={[{ icon: "plus", label: "New claim", onPress: create }]}
    >
      <FilterChips options={FILTERS} value={filter} onChange={setFilter} />
      <DataCard
        icon="expenses"
        title="Claims"
        aside={<OrderPicker ordering={ordering} />}
        loading={claims.isLoading}
        error={
          claims.error && rows.length === 0
            ? { message: queryError(claims.error) }
            : null
        }
        onRetry={() => void claims.refetch()}
        empty={{
          title: filter === "ALL" ? "No claims yet" : "No matches",
          action:
            filter === "ALL" ? (
              <Button variant="secondary" onPress={create}>
                New claim
              </Button>
            ) : undefined,
        }}
        footer={
          claims.hasNextPage ? (
            <PaginationLoadMore
              hasMore
              label="Show more"
              pending={claims.isFetchingNextPage}
              onLoadMore={() => void claims.fetchNextPage()}
            />
          ) : undefined
        }
      >
        {rows.map((claim) => (
          <ListRow
            key={claim.claim_id}
            icon="expenses"
            title={claim.employee_name ?? claim.claim_reference}
            subtitle={[
              claim.employee_name ? claim.claim_reference : null,
              shortDate(claim.report_date),
            ]
              .filter(Boolean)
              .join(" · ")}
            amount={amountsOf(claim).amount}
            trailingBottom={amountsOf(claim).card}
            status={{
              label: CLAIM_WORDS[claim.lifecycle] ?? "Claim",
              tone: CLAIM_TONE[claim.lifecycle] ?? "neutral",
            }}
            onPress={() =>
              router.push(
                `/tools/expense/${encodeURIComponent(claim.claim_id)}/submitted?from=list` as never,
              )
            }
          />
        ))}
      </DataCard>
    </ScreenShell>
  );
}
