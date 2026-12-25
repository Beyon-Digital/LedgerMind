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
  listApprovals,
  type PaymentIntent,
} from "./paymentsLib";
import { stateWords, wayOf } from "../paying/paymentWords";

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

function stageIcon(stage: ReturnType<typeof intentStage>) {
  switch (stage) {
    case "approved":
      return "check" as const;
    case "filed":
      return "file" as const;
    case "released":
      return "send" as const;
    case "parked":
      return "warning" as const;
    default:
      return "document" as const;
  }
}

/** A payment the person makes themself goes to where it is recorded. Any other
 * opens on where it stands. */
const rowHref = (intent: PaymentIntent): string =>
  intent.lifecycle === "APPROVED" && wayOf(intent.connector) === "self"
    ? `/app/money/payments/release?intent=${intent.intent_id}`
    : `/app/money/payments/sent?intent=${intent.intent_id}`;

export function PaymentsPage(): React.JSX.Element {
  const approved = useApprovedIntents();
  const waiting = usePaymentApprovals();
  const india = useIndia();
  // A payment that can't be read has nothing to show or open.
  const decided = (approved.data ?? []).flatMap(({ approval, intent }) =>
    intent ? [{ approval, intent }] : [],
  );
  const names = useVendorNames(decided.map(({ intent }) => intent.party_id));
  // A list with nothing in it gets no heading. When both are empty, one sentence says so.
  const waitingShown = waiting.queue.isLoading || !!waiting.queue.error || waiting.rows.length > 0;
  const pastApprovalShown = approved.isLoading || !!approved.error || decided.length > 0;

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
            Approved
          </SectionTitle>
          {approved.isLoading ? <RowSkeleton /> : null}
          {approved.error ? (
            <ErrorState error={approved.error} onRetry={() => approved.refetch()} />
          ) : null}
          {decided.map(({ approval, intent }) => {
            const stage = intentStage(intent.lifecycle);
            return (
              <div key={approval.approval_id} style={{ marginBottom: 8 }}>
                <TaskRow
                  icon={stageIcon(stage)}
                  title={paidTo(names.get(intent.party_id))}
                  subtitle={formatDate(intent.value_date, { dateStyle: "medium" }) ?? undefined}
                  status={{
                    label: stateWords(intent.lifecycle, wayOf(intent.connector)),
                    tone: stage === "released" ? "success" : "accent",
                  }}
                  amount={intent.total}
                  currency={intent.currency}
                  onClick={() => navigate(rowHref(intent))}
                />
              </div>
            );
          })}
        </Card>
      ) : null}
    </div>
  );
}
