//! Payments workspace (replaces the `/app/tools/payments` placeholder) —
//! the three-role entry: preparers start here, approvers see the requested
//! queue, releasers see approved payments waiting to be recorded. Each row says
//! who is paid; nothing here is known by an id.
//!
//! `screen.payment-prepare/approve/release/sent/settled` hang off this page.

import { useQuery } from "@tanstack/react-query";
import { Plus, Wallet } from "@finops/ui/icons";
import { PageHeader, RowSkeleton, TaskRow } from "@finops/ui";
import { SectionTitle } from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { formatDate } from "../../lib/dates";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { Card, ErrorState } from "../common/States";
import { useIndia } from "../india/useIndia";
import { PaymentApprovalQueue, usePaymentApprovals } from "./ApprovePage";
import { paidTo, useVendorNames } from "../paying/names";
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
      return "Ready to record";
    case "released":
      return "Recorded";
    case "parked":
      return "Not recorded";
    default:
      return "Decided";
  }
}

function stageIcon(stage: ReturnType<typeof intentStage>) {
  switch (stage) {
    case "approved":
      return "check" as const;
    case "released":
      return "send" as const;
    case "parked":
      return "warning" as const;
    default:
      return "document" as const;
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
  const india = useIndia();
  const names = useVendorNames((approved.data ?? []).map(({ intent }) => intent?.party_id));
  // A list with nothing in it gets no heading. When both are empty, one sentence says so.
  const waitingShown = waiting.queue.isLoading || !!waiting.queue.error || waiting.rows.length > 0;
  const pastApprovalShown =
    approved.isLoading || !!approved.error || (approved.data?.length ?? 0) > 0;

  return (
    <div className="lm-page">
      <PageHeader
        title="Pay bills"
        actions={
          <>
            {india.withholding ? (
              <HeaderAction
                icon={Wallet}
                label="Vendor advance"
                href="/app/money/payments/advance"
              />
            ) : null}
            <HeaderAction
              icon={Plus}
              label="Prepare a payment"
              primary
              onClick={() => navigate("/app/money/payments/prepare")}
            />
          </>
        }
      />

      {waitingShown || !pastApprovalShown ? (
        <Card style={{ marginTop: 8 }}>
          <SectionTitle icon="clock" className="mb-3">
            Waiting for approval
          </SectionTitle>
          <PaymentApprovalQueue />
        </Card>
      ) : null}

      {pastApprovalShown ? (
        <Card style={{ marginTop: 12 }}>
          <SectionTitle icon="send" className="mb-3">
            Approved and recorded
          </SectionTitle>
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
                  icon={stageIcon(stage)}
                  title={paidTo(names.get(intent?.party_id ?? ""))}
                  subtitle={[
                    formatDate(intent?.value_date, { dateStyle: "medium" }),
                    stageTarget(stage),
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                  status={{
                    label: lifecycleLabel(intent?.lifecycle),
                    tone: stage === "released" ? "success" : "accent",
                  }}
                  amount={intent?.total}
                  currency={intent?.currency ?? null}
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
