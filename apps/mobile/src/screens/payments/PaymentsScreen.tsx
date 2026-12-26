//! Payments landing (native) — what waits for approval, what a person paid and
//! has yet to record, and what waits for a payment run on the web.

import React from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import { formatAmount } from "@finops/api-client";
import type { IconName } from "@finops/icons";
import {
  CardShell,
  EmptyState,
  ErrorState,
  ListRow,
  RowSkeleton,
} from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import { byHand, paidTo, payeeShown, wayOf } from "../../lib/payment-words";
import {
  isPaymentApproval,
  listApprovals,
  type ApprovalRow,
} from "../../lib/payments";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";

/** The two ways, by what the approver was shown. */
const wayOfApproval = (approval: ApprovalRow) => {
  const wire = approval.impact_preview?.connector;
  return wayOf(typeof wire === "string" ? wire : null);
};

function Payments({
  icon,
  title,
  rows,
  step,
}: {
  icon: IconName;
  title: string;
  rows: readonly ApprovalRow[];
  step: "approve" | "release";
}): React.JSX.Element | null {
  const router = useRouter();
  if (rows.length === 0) return null;
  return (
    <CardShell icon={icon} title={title}>
      {rows.map((approval) => {
        const day = approval.impact_preview?.value_date;
        const shown = payeeShown(approval);
        return (
          <ListRow
            key={approval.approval_id}
            icon="payments"
            title={paidTo(shown.vendor)}
            subtitle={
              [
                typeof day === "string" ? `Pay date ${shortDate(day)}` : null,
                byHand(shown),
              ]
                .filter(Boolean)
                .join(" · ") || undefined
            }
            trailingTop={
              approval.amount
                ? formatAmount(approval.amount, approval.currency)
                : undefined
            }
            onPress={() =>
              router.push(
                `/payments/${step}?intent=${approval.source_id ?? ""}` as never,
              )
            }
          />
        );
      })}
    </CardShell>
  );
}

export function PaymentsScreen(): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const waiting = useQuery({
    queryKey: workspaceKeys.approvals("requested", tenant),
    queryFn: ({ signal }) => listApprovals("REQUESTED", { signal }),
    staleTime: stale.feed,
  });
  // An approval is spent when its payment is recorded or goes into a file.
  const approved = useQuery({
    queryKey: workspaceKeys.approvals("approved", tenant),
    queryFn: ({ signal }) => listApprovals("APPROVED", { signal }),
    staleTime: stale.feed,
  });
  const of = (query: typeof waiting) =>
    (query.data?.items ?? []).filter(isPaymentApproval);
  const toApprove = of(waiting);
  const done = of(approved);
  const error = waiting.error ?? approved.error;

  return (
    <ScreenShell
      route="/payments"
      title="Pay bills"
      headerActions={[
        {
          icon: "money-out",
          label: "Payments made",
          onPress: () => router.push("/purchases/payments" as never),
        },
        {
          icon: "plus",
          label: "Prepare a payment",
          onPress: () => router.push("/payments/prepare" as never),
        },
      ]}
    >
      <View style={{ gap: 14 }}>
        <Payments
          icon="clock"
          title="Waiting for approval"
          rows={toApprove}
          step="approve"
        />
        <Payments
          icon="check"
          title="To record"
          rows={done.filter((each) => wayOfApproval(each) === "self")}
          step="release"
        />
        <Payments
          icon="documents"
          title="Waiting for a payment run"
          rows={done.filter((each) => wayOfApproval(each) === "file")}
          step="approve"
        />
        {waiting.isLoading || approved.isLoading ? (
          <RowSkeleton />
        ) : error ? (
          <ErrorState
            title="Couldn’t load payments"
            body={queryError(error)}
            onRetry={() => {
              void waiting.refetch();
              void approved.refetch();
            }}
          />
        ) : toApprove.length + done.length === 0 ? (
          <EmptyState icon="payments" title="Nothing waiting" />
        ) : null}
      </View>
    </ScreenShell>
  );
}

export default PaymentsScreen;
