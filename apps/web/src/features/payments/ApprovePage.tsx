//! screen.payment-approve (decision, role=approver) — "Approve a payment".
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

import { useAttempt } from "../../lib/attempt";
import { formatDate } from "../../lib/dates";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { Card, ErrorState } from "../common/States";
import { DecisionKv, DecisionScaffold } from "../common/DecisionScaffold";
import {
  billName,
  paidTo,
  useBankAccountWords,
  useBillNumbers,
  useIntents,
  useVendorNames,
} from "../paying/names";
import {
  approvePayload,
  commandErrorText,
  getApproval,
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
  const intents = useIntents(rows.map((row) => row.source_id));
  const names = useVendorNames([...intents.values()].map((intent) => intent.party_id));

  if (queue.isLoading) return <RowSkeleton />;
  if (queue.error) return <ErrorState error={queue.error} onRetry={() => queue.refetch()} />;
  if (!rows.length) {
    return quietWhenEmpty ? null : <EmptyState icon="check" title="Nothing waiting for approval" />;
  }
  return (
    <>
      {rows.map((a) => (
        <QueueRow
          key={a.approval_id}
          approval={a}
          vendor={names.get(intents.get(a.source_id ?? "")?.party_id ?? "")}
          due={intents.get(a.source_id ?? "")?.value_date}
        />
      ))}
    </>
  );
}

function QueueRow({
  approval,
  vendor,
  due,
}: {
  approval: ApprovalRow;
  vendor: string | undefined;
  due: string | undefined;
}): React.JSX.Element {
  const intentId = approval.source_id ?? "";
  return (
    <div style={{ marginBottom: 8 }}>
      <TaskRow
        icon="payments"
        title={paidTo(vendor)}
        subtitle={formatDate(due, { dateStyle: "medium" }) ?? undefined}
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

  const attempt = useAttempt("ApprovePage");
  const decide = useMutation({
    mutationFn: async (decision: "APPROVE" | "REJECT") =>
      runV2Command(
        "payments.approve",
        approvePayload(intentId!, decision, reason.trim() || null),
        attempt,
        {
          back: `/app/money/payments/approve?intent=${intentId}`,
        },
      ),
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

  const intent = intentQ.data;
  const targets = parseTargets(intent?.targets);
  const vendor = useVendorNames([intent?.party_id]).get(intent?.party_id ?? "");
  const bills = useBillNumbers(
    targets.map((target) => target.open_item_id),
    intent?.book_id,
  );
  const account = useBankAccountWords(intent?.party_id, intent?.beneficiary_id);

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

  const canDecide = stage === "prepared" && !decide.isPending && !decided;

  return (
    <div className="lm-page">
      <PageHeader title="Approve a payment" />
      <DecisionScaffold
        title={
          vendor ? paidTo(vendor) : `Pay ${targets.length} bill${targets.length === 1 ? "" : "s"}`
        }
        body={
          decided === "REJECT"
            ? undefined
            : stage === "prepared"
              ? undefined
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
          submitError ? { tone: "danger", title: "Decision not recorded", body: submitError } : null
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
          {account ? <DecisionKv label="Bank account" value={account} /> : null}
          <DecisionKv
            label="Date"
            value={formatDate(intent.value_date, { dateStyle: "medium" }) ?? "—"}
          />
          {approval?.expires_at ? (
            <DecisionKv
              label="Approve by"
              value={formatDate(approval.expires_at, { dateStyle: "medium" }) ?? "—"}
            />
          ) : null}
        </div>
        <div style={{ marginTop: 14 }}>
          <SectionTitle icon="receipt" as="h3" className="mb-2">
            Bills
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
              <Text variant="small" color="primary">
                {billName(bills.get(t.open_item_id))}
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
                  Record payment
                </Button>
              ) : undefined
            }
          />
        ) : null}
      </DecisionScaffold>
    </div>
  );
}
