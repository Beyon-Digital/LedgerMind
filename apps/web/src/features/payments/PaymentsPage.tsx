//! Payments workspace (replaces the `/app/tools/payments` placeholder) —
//! the three-role entry: preparers start here, approvers see the requested
//! queue, releasers see approved intents awaiting release. In-flight and
//! settled intents show their real lifecycle.
//!
//! `screen.payment-prepare/approve/release/sent/settled` hang off this page.

import { useQuery } from "@tanstack/react-query";
import { Plus } from "lucide-react";
import { PageHeader, RowSkeleton, TaskRow, Text } from "@finops/ui";

import { HeaderAction } from "../../app/HeaderAction";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { Card, ErrorState } from "../common/States";
import { PaymentApprovalQueue, usePaymentApprovals } from "./ApprovePage";
import {
  getPaymentIntent,
  intentStage,
  isPaymentApproval,
  lifecycleLabel,
  listApprovals,
  type PaymentIntent,
} from "./paymentsLib";

/** Classify each approved payment approval by its intent lifecycle —
 * the only "what's waiting for release" signal the API exposes (there is
 * no list-intents read). Bounded to the first page of approvals. */
function useApprovedIntents() {
  return useQuery({
    queryKey: [...workspaceKeys.tenant(), "payments", "awaiting-release"],
    queryFn: async ({ signal }) => {
      const approvals = await listApprovals("APPROVED", { signal });
      const rows = approvals.items.filter(isPaymentApproval);
      const intents = await Promise.all(
        rows
          .map((a) => a.source_id)
          .filter((s): s is string => !!s)
          .slice(0, 50)
          .map((id) => getPaymentIntent(id, { signal }).catch(() => null)),
      );
      const byId = new Map(
        intents.filter((i): i is PaymentIntent => !!i).map((i) => [i.intent_id, i]),
      );
      return rows.map((a) => ({ approval: a, intent: byId.get(a.source_id ?? "") ?? null }));
    },
    staleTime: stale.feed,
  });
}

function stageTarget(stage: ReturnType<typeof intentStage>): string {
  switch (stage) {
    case "approved":
      return "Ready to release";
    case "released":
      return "In flight / settled";
    case "parked":
      return "Release parked";
    default:
      return "Decided";
  }
}

function rowHref(stage: ReturnType<typeof intentStage>, intentId: string): string {
  switch (stage) {
    case "approved":
      return `/app/money/payments/release?intent=${intentId}`;
    case "released":
      return `/app/money/payments/sent?intent=${intentId}`;
    default:
      return `/app/money/payments/settled?intent=${intentId}`;
  }
}

export function PaymentsPage(): React.JSX.Element {
  const approved = useApprovedIntents();
  const waiting = usePaymentApprovals();
  // A list with nothing in it gets no heading. When both are empty, one sentence says so.
  const waitingShown = waiting.queue.isLoading || !!waiting.queue.error || waiting.rows.length > 0;
  const pastApprovalShown =
    approved.isLoading || !!approved.error || (approved.data?.length ?? 0) > 0;

  return (
    <div className="lm-page">
      <PageHeader
        title="Payments"
        actions={
          <HeaderAction
            icon={Plus}
            label="Prepare a payment"
            primary
            onClick={() => navigate("/app/money/payments/prepare")}
          />
        }
      />

      {waitingShown || !pastApprovalShown ? (
        <Card style={{ marginTop: 8 }}>
          <Text variant="label" color="primary" style={{ display: "block", marginBottom: 8 }}>
            Waiting for approval
          </Text>
          <PaymentApprovalQueue />
        </Card>
      ) : null}

      {pastApprovalShown ? (
        <Card style={{ marginTop: 12 }}>
          <Text variant="label" color="primary" style={{ display: "block", marginBottom: 8 }}>
            Approved &amp; released
          </Text>
          {approved.isLoading ? <RowSkeleton /> : null}
          {approved.error ? (
            <ErrorState error={approved.error} onRetry={() => approved.refetch()} />
          ) : null}
          {approved.data?.map(({ approval, intent }) => {
            const intentId = intent?.intent_id ?? approval.source_id ?? "";
            const stage = intentStage(intent?.lifecycle);
            return (
              <div key={approval.approval_id} style={{ marginBottom: 8 }}>
                <TaskRow
                  icon="payments"
                  title={
                    intent
                      ? `Pay ${intent.beneficiary_id.slice(0, 8)}…`
                      : `Payment ${intentId.slice(0, 8)}…`
                  }
                  subtitle={`Value ${intent?.value_date ?? "—"} · ${stageTarget(stage)}`}
                  status={{
                    label: lifecycleLabel(intent?.lifecycle),
                    tone: stage === "released" ? "success" : "accent",
                  }}
                  amount={intent?.total}
                  currency={intent?.currency}
                  onClick={() => navigate(rowHref(stage, intentId))}
                />
              </div>
            );
          })}
        </Card>
      ) : null}
    </div>
  );
}
