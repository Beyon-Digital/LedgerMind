//! screen.payment-approve (decision, role=approver) — "Approve a payment".
//!
//! Reads `settlements/get_intent` + `workflow/get_approval`; the decision
//! posts `payments.approve {intent_id, decision:"APPROVE"|"REJECT", reason?}`.
//! Self-approval is a designed blocked path — the server returns
//! `command:workflow:self_approval` FORBIDDEN and this screen renders that
//! reason in words. The approver sees the account and, for a bank file, the name
//! the file will state, from the approval itself: that is what they approve.
//!
//! Route: `/app/money/payments/approve?intent=<id>&approval=<id>`; with no
//! params it renders the requested-approval queue for the approver to pick.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  EmptyState,
  FormField,
  MoneyText,
  Notice,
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
import { useActiveTenant } from "../../lib/ui-hooks";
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
  getApproval,
  getPaymentIntent,
  intentStage,
  isPaymentApproval,
  listApprovals,
  parseTargets,
  runV2Command,
  type ApprovalRow,
} from "./paymentsLib";
import {
  differsWords,
  paidHow,
  nextStep,
  PAID_BY_WORDS,
  payeeShown,
  referenceLabel,
  stateWords,
  stepRefusal,
  wayOf,
} from "../paying/paymentWords";
import { runKeys } from "../payment-runs/parts";
import { reasonWords } from "../payment-runs/words";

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
          how={byHand(a)}
        />
      ))}
    </>
  );
}

function byHand(approval: ApprovalRow): string | null {
  const { paidBy, reference } = payeeShown(approval);
  return paidBy ? [PAID_BY_WORDS[paidBy].label, reference].filter(Boolean).join(" ") : null;
}

function QueueRow({
  approval,
  vendor,
  due,
  how,
}: {
  approval: ApprovalRow;
  vendor: string | undefined;
  due: string | undefined;
  /** How it is paid by hand: "Cheque 000412". */
  how: string | null;
}): React.JSX.Element {
  const intentId = approval.source_id ?? "";
  return (
    <div style={{ marginBottom: 8 }}>
      <TaskRow
        icon="payments"
        title={paidTo(vendor)}
        subtitle={
          [formatDate(due, { dateStyle: "medium" }), how].filter(Boolean).join(" · ") || undefined
        }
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
  const tenant = useActiveTenant();
  const p = params();
  const intentId = p.get("intent");
  const [reason, setReason] = useState("");
  const [rejecting, setRejecting] = useState(false);
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [decided, setDecided] = useState<"APPROVE" | "REJECT" | null>(null);

  const intentQ = useQuery({
    queryKey: workspaceKeys.paymentIntent(intentId ?? ""),
    queryFn: ({ signal }) => getPaymentIntent(intentId!, { signal }),
    enabled: !!intentId,
    staleTime: stale.feed,
  });
  // A link from the prepare screen names only the payment.
  const approvalId = p.get("approval") ?? intentQ.data?.approval_id ?? null;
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
        // An approved file payment is one a run can take now.
        qc.invalidateQueries({ queryKey: runKeys.all(tenant) }),
      ]);
      // A file payment stays here, which says that it now waits for a run.
      if (decision === "APPROVE" && wayOf(intentQ.data?.connector) === "self") {
        navigate(`/app/money/payments/release?intent=${intentId}`);
      }
    },
    onError: (e) => setSubmitError(stepRefusal(e)),
  });

  const intent = intentQ.data;
  const targets = parseTargets(intent?.targets);
  const approval = approvalQ.data;
  const shown = payeeShown(approval);
  const named = useVendorNames([intent?.party_id]).get(intent?.party_id ?? "");
  const vendor = named ?? shown.vendor ?? undefined;
  const bills = useBillNumbers(
    targets.map((target) => target.open_item_id),
    intent?.book_id,
  );
  // By hand, what is approved is how it is paid: it goes to no account we know.
  // An approval asked for before it kept either has only the payee's own.
  const payeeAccount = useBankAccountWords(intent?.party_id, intent?.beneficiary_id);
  const account = shown.paidBy ? null : (shown.account ?? payeeAccount);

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
  if (intentQ.isLoading || approvalQ.isLoading || !intent) {
    return (
      <div className="lm-page">
        <PageHeader title="Approve a payment" />
        <Card>
          <RowSkeleton />
        </Card>
      </div>
    );
  }

  const way = wayOf(intent.connector);
  const lifecycle =
    decided === "APPROVE" ? "APPROVED" : decided === "REJECT" ? "REJECTED" : intent.lifecycle;
  const stage = intentStage(lifecycle);
  const next = stage === "prepared" ? null : nextStep({ ...intent, lifecycle });
  // The server refuses a file whose name nobody was shown, so it is not offered.
  const unseen = stage === "prepared" && way === "file" && approvalQ.isSuccess && !shown.name;

  return (
    <div className="lm-page">
      <PageHeader title="Approve a payment" />
      <DecisionScaffold
        title={
          vendor ? paidTo(vendor) : `Pay ${targets.length} bill${targets.length === 1 ? "" : "s"}`
        }
        body={next?.words ?? undefined}
        amount={intent.total}
        currency={intent.currency}
        status={stateWords(lifecycle, way)}
        statusTone={stage === "closed" ? "danger" : stage === "prepared" ? "accent" : "success"}
        notice={
          submitError ? { tone: "danger", title: "Decision not recorded", body: submitError } : null
        }
        actions={
          stage === "prepared"
            ? [
                {
                  label: "Reject",
                  onPress: () => (rejecting ? decide.mutate("REJECT") : setRejecting(true)),
                  variant: "danger",
                  disabled: decide.isPending,
                  loading: rejecting && decide.isPending,
                },
                {
                  label: "Approve payment",
                  onPress: () => decide.mutate("APPROVE"),
                  variant: "primary",
                  disabled: decide.isPending || unseen,
                  loading: !rejecting && decide.isPending,
                },
              ]
            : next
              ? [{ label: next.label, onPress: () => navigate(next.href), variant: "primary" }]
              : []
        }
      >
        <div style={{ display: "flex", gap: 24, flexWrap: "wrap", marginTop: 14 }}>
          {account ? <DecisionKv label="Bank account" value={account} /> : null}
          {shown.name ? <DecisionKv label="Name in the bank file" value={shown.name} /> : null}
          <DecisionKv label="How it’s paid" value={paidHow({ ...intent, paid_by: shown.paidBy })} />
          {shown.reference ? (
            <DecisionKv label={referenceLabel(shown.paidBy)} value={shown.reference} />
          ) : null}
          <DecisionKv
            label="Date"
            value={formatDate(intent.value_date, { dateStyle: "medium" }) ?? "—"}
          />
          {stage === "prepared" && approval?.expires_at ? (
            <DecisionKv
              label="Approve by"
              value={formatDate(approval.expires_at, { dateStyle: "medium" }) ?? "—"}
            />
          ) : null}
        </div>
        {stage === "prepared" && shown.name && shown.differs ? (
          <Notice tone="warning" title="The names don’t match" style={{ marginTop: 14 }}>
            {differsWords(shown.name, shown.vendor ?? vendor ?? null)} Check that this is the
            vendor’s account before you approve.
          </Notice>
        ) : null}
        {unseen ? (
          <Notice tone="warning" style={{ marginTop: 14 }}>
            {reasonWords("payee_name_not_shown")}
          </Notice>
        ) : null}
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
        {rejecting && stage === "prepared" ? (
          <FormField label="Reason" style={{ marginTop: 12 }}>
            <TextField
              value={reason}
              onChange={(e) => setReason(e.target.value)}
              placeholder="Why is this rejected?"
              aria-label="Rejection reason"
            />
          </FormField>
        ) : null}
      </DecisionScaffold>
    </div>
  );
}
