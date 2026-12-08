//! screen.payment-approve (decision, role=approver) — "Approve, then release".
//!
//! Reads `settlements/get_intent` + `workflow/get_approval`; the decision
//! posts `payments.approve {intent_id, decision:"APPROVE"|"REJECT", reason?}`.
//! Self-approval is a designed blocked path — the server returns
//! `command:workflow:self_approval` FORBIDDEN and this screen renders that
//! reason verbatim (never a fabricated message).
//!
//! Route: `/app/money/payments/approve?intent=<id>&approval=<id>`; with no
//! params it renders the requested-approval queue for the approver to pick.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  EmptyState,
  FormField,
  MoneyText,
  PageHeader,
  RowSkeleton,
  TaskRow,
  Text,
  TextField,
} from "@finops/ui";
import { SectionTitle } from "@finops/ui/primitives";

import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { Card, ErrorState } from "../common/States";
import { DecisionKv, DecisionScaffold } from "../common/DecisionScaffold";
import {
  approvePayload,
  commandErrorText,
  dispatchStage,
  getApproval,
  getDispatchByIntent,
  getPaymentIntent,
  intentStage,
  isPaymentApproval,
  lifecycleLabel,
  listApprovals,
  parseTargets,
  runV2Command,
  type ApprovalRow,
} from "./paymentsLib";

function params(): URLSearchParams {
  return new URLSearchParams(window.location.search);
}

/** The approver's queue — requested approvals for the payments flow. Rows
 * deep-link back into this screen with the intent+approval ids. */
export function usePaymentApprovals(limit = 50) {
  const queue = useQuery({
    queryKey: workspaceKeys.approvals("requested"),
    queryFn: ({ signal }) => listApprovals("REQUESTED", { signal }),
    staleTime: stale.feed,
  });
  const rows = (queue.data?.items ?? []).filter(isPaymentApproval).slice(0, limit);
  return { queue, rows };
}

/** With `quietWhenEmpty`, an empty queue shows nothing at all: the caller has
 * no heading to leave over an empty list. */
export function PaymentApprovalQueue({
  limit = 50,
  quietWhenEmpty = false,
}: {
  limit?: number;
  quietWhenEmpty?: boolean;
}): React.JSX.Element | null {
  const { queue, rows } = usePaymentApprovals(limit);

  if (queue.isLoading) return <RowSkeleton />;
  if (queue.error) return <ErrorState error={queue.error} onRetry={() => queue.refetch()} />;
  if (!rows.length) {
    return quietWhenEmpty ? null : <EmptyState icon="check" title="Nothing waiting for approval" />;
  }
  return (
    <>
      {rows.map((a) => (
        <QueueRow key={a.approval_id} approval={a} />
      ))}
    </>
  );
}

function QueueRow({ approval }: { approval: ApprovalRow }): React.JSX.Element {
  const intentId = approval.source_id ?? "";
  return (
    <div style={{ marginBottom: 8 }}>
      <TaskRow
        icon="payments"
        title="Payment approval"
        subtitle={`Intent ${intentId.slice(0, 8)}…`}
        status={{ label: "Requested", tone: "accent" }}
        amount={approval.amount ?? undefined}
        currency={approval.currency ?? null}
        onClick={() =>
          navigate(
            `/app/money/payments/approve?intent=${intentId}&approval=${approval.approval_id}`,
          )
        }
      />
    </div>
  );
}

export function ApprovePaymentPage(): React.JSX.Element {
  const qc = useQueryClient();
  const p = params();
  const intentId = p.get("intent");
  const approvalId = p.get("approval");
  const [reason, setReason] = useState("");
  const [rejecting, setRejecting] = useState(false);
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [decided, setDecided] = useState<string | null>(null);

  const intentQ = useQuery({
    queryKey: workspaceKeys.paymentIntent(intentId ?? ""),
    queryFn: ({ signal }) => getPaymentIntent(intentId!, { signal }),
    enabled: !!intentId,
    staleTime: stale.feed,
  });
  const approvalQ = useQuery({
    queryKey: workspaceKeys.approval(approvalId ?? ""),
    queryFn: ({ signal }) => getApproval(approvalId!, { signal }),
    enabled: !!approvalId,
    staleTime: stale.feed,
  });
  const dispatchQ = useQuery({
    queryKey: workspaceKeys.paymentDispatch(intentId ?? ""),
    queryFn: ({ signal }) => getDispatchByIntent(intentId!, null, { signal }),
    enabled: !!intentId,
    staleTime: stale.feed,
  });

  const decide = useMutation({
    mutationFn: async (decision: "APPROVE" | "REJECT") =>
      runV2Command("payments.approve", approvePayload(intentId!, decision, reason.trim() || null), {
        back: `/app/money/payments/approve?intent=${intentId}`,
      }),
    onSuccess: async (out, decision) => {
      setSubmitError(null);
      setDecided(decision);
      await Promise.all([
        qc.invalidateQueries({ queryKey: workspaceKeys.books() }),
        qc.invalidateQueries({ queryKey: workspaceKeys.approvals("requested") }),
      ]);
      if (decision === "APPROVE") {
        navigate(`/app/money/payments/release?intent=${intentId}`);
      }
    },
    onError: (e) => setSubmitError(commandErrorText(e)),
  });

  if (!intentId) {
    return (
      <div className="lm-page">
        <PageHeader title="Approve a payment" />
        <Card>
          <PaymentApprovalQueue />
        </Card>
      </div>
    );
  }

  const intent = intentQ.data;
  const stage = intentStage(intent?.lifecycle);
  const approval = approvalQ.data;

  if (intentQ.error || approvalQ.error) {
    return (
      <div className="lm-page">
        <PageHeader title="Approve a payment" />
        <ErrorState
          error={intentQ.error ?? approvalQ.error}
          onRetry={() => {
            intentQ.refetch();
            approvalQ.refetch();
          }}
        />
      </div>
    );
  }
  if (intentQ.isLoading || !intent) {
    return (
      <div className="lm-page">
        <PageHeader title="Approve a payment" />
        <Card>
          <RowSkeleton />
        </Card>
      </div>
    );
  }

  const targets = parseTargets(intent.targets);
  const canDecide = stage === "prepared" && !decide.isPending && !decided;
  const dispatch = dispatchQ.data;
  const dispatchNote =
    dispatch && dispatchStage(dispatch.state) === "settled"
      ? `Provider ref ${dispatch.provider_ref ?? dispatch.dispatch_id}`
      : null;

  return (
    <div className="lm-page">
      <PageHeader title="Approve, then release" />
      <DecisionScaffold
        title={`Pay ${targets.length} bill${targets.length === 1 ? "" : "s"}`}
        body={
          decided === "REJECT"
            ? undefined
            : stage === "prepared"
              ? "Check the amount, beneficiary and date before you approve."
              : lifecycleLabel(intent.lifecycle)
        }
        amount={intent.total}
        currency={intent.currency}
        status={decided === "REJECT" ? "Rejected" : lifecycleLabel(intent.lifecycle)}
        statusTone={
          decided === "REJECT" || stage === "closed"
            ? "danger"
            : stage === "approved" || stage === "released"
              ? "success"
              : "accent"
        }
        notice={
          submitError
            ? { tone: "danger", title: "Decision not recorded", body: submitError }
            : dispatchNote
              ? { tone: "info", title: "Already settled", body: dispatchNote }
              : null
        }
        actions={[
          {
            label: "Reject",
            onPress: () => (rejecting ? decide.mutate("REJECT") : setRejecting(true)),
            variant: "danger",
            disabled: !canDecide,
            loading: rejecting && decide.isPending,
          },
          {
            label: "Approve payment",
            onPress: () => decide.mutate("APPROVE"),
            variant: "primary",
            disabled: !canDecide,
            loading: !rejecting && decide.isPending,
          },
        ]}
      >
        <div style={{ display: "flex", gap: 24, flexWrap: "wrap", marginTop: 14 }}>
          <DecisionKv label="Value date" value={intent.value_date} />
          <DecisionKv label="Connector" value={intent.connector} />
          <DecisionKv
            label="Beneficiary"
            value={`${intent.beneficiary_id.slice(0, 8)}… (rev ${intent.beneficiary_revision ?? "—"})`}
          />
          {approval?.expires_at ? (
            <DecisionKv label="Approval expires" value={approval.expires_at.slice(0, 10)} />
          ) : null}
        </div>
        <div style={{ marginTop: 14 }}>
          <SectionTitle icon="receipt" as="h3" className="mb-2">
            Targets
          </SectionTitle>
          {targets.map((t) => (
            <div
              key={t.open_item_id}
              style={{
                display: "flex",
                justifyContent: "space-between",
                padding: "6px 0",
                borderTop: "1px solid var(--lm-border-default)",
              }}
            >
              <Text variant="small" color="primary" className="fu-mono">
                {t.open_item_id.slice(0, 8)}…
              </Text>
              <MoneyText
                amount={t.amount}
                currency={intent.currency}
                variant="small"
                color="primary"
              />
            </div>
          ))}
        </div>
        {rejecting && !decided ? (
          <FormField label="Reason" style={{ marginTop: 12 }}>
            <TextField
              value={reason}
              onChange={(e) => setReason(e.target.value)}
              placeholder="Why is this rejected?"
              aria-label="Rejection reason"
            />
          </FormField>
        ) : null}
        {stage !== "prepared" && !decided ? (
          <EmptyState
            icon={stage === "approved" ? "check" : "warning"}
            title={stage === "approved" ? "Already approved" : lifecycleLabel(intent.lifecycle)}
            action={
              stage === "approved" ? (
                <Button
                  size="sm"
                  onClick={() => navigate(`/app/money/payments/release?intent=${intentId}`)}
                >
                  Go to release
                </Button>
              ) : undefined
            }
          />
        ) : null}
      </DecisionScaffold>
    </div>
  );
}
