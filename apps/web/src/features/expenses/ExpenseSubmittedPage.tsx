import { useQuery } from "@tanstack/react-query";

import {
  Badge,
  Button,
  CardShell,
  ErrorState,
  MoneyText,
  PageHeader,
  RecordRow,
  Text,
} from "@finops/ui";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { moneyOutReads } from "../money-out/api";

const LIFECYCLE_TONES: Record<string, "neutral" | "accent" | "success" | "warning" | "danger"> = {
  SUBMITTED: "accent",
  APPROVED: "warning",
  POSTED: "success",
  REJECTED: "danger",
  DUPLICATE: "danger",
  DRAFT: "neutral",
};

/** screen.expense-submitted — "Expense submitted" (workspace layout).
 * Shows the claim's server-side state after submit — totals and the policy
 * outcome arrive on the claim, never computed here. Submitting an expense
 * is not reimbursement. */
export function ExpenseSubmittedPage({ claimId }: { claimId: string }): React.JSX.Element {
  const tenant = useActiveTenant();
  const claim = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "claim", claimId],
    queryFn: () => moneyOutReads.getClaim(claimId),
    staleTime: stale.feed,
  });
  const lines = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "claim-lines", claimId],
    queryFn: () => moneyOutReads.listClaimLines(claimId),
    staleTime: stale.feed,
    enabled: !!claim.data,
  });
  const receipts = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "claim-receipts", claimId],
    queryFn: () => moneyOutReads.listClaimReceipts(claimId),
    staleTime: stale.feed,
    enabled: !!claim.data,
  });

  if (claim.error) {
    return (
      <div className="lm-page">
        <PageHeader title="Expense submitted" />
        <ErrorState
          title="Couldn't load the claim"
          body={queryError(claim.error)}
          onRetry={() => void claim.refetch()}
        />
      </div>
    );
  }
  if (!claim.data) {
    return (
      <div className="lm-page">
        <PageHeader title="Expense submitted" subtitle={claim.isLoading ? "Loading…" : undefined} />
      </div>
    );
  }

  const record = claim.data;
  const lineRows = lines.data?.items ?? [];
  const receiptRows = receipts.data?.items ?? [];

  return (
    <div className="lm-page">
      <PageHeader
        title="Expense submitted"
        subtitle="The claim is in the policy queue — submitting is not reimbursement."
        actions={
          <Badge tone={LIFECYCLE_TONES[record.lifecycle] ?? "neutral"}>{record.lifecycle}</Badge>
        }
      />
      <div className="lm-grid-2">
        <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
          <CardShell title="The claim" subtitle={record.claim_reference}>
            <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
              {[
                ["Reference", record.claim_reference],
                ["Report date", shortDate(record.report_date)],
                ["Policy", record.policy_set_name ?? "DEFAULT"],
                [
                  "Policy outcome",
                  record.policy_outcome
                    ? record.policy_outcome.replace(/_/g, " ").toLowerCase()
                    : "pending",
                ],
              ].map(([label, value]) => (
                <div
                  key={label}
                  style={{ display: "flex", justifyContent: "space-between", gap: 12 }}
                >
                  <Text variant="small" color="tertiary">
                    {label}
                  </Text>
                  <Text variant="smallMedium" color="primary">
                    {value}
                  </Text>
                </div>
              ))}
              <div style={{ display: "flex", justifyContent: "space-between", gap: 12 }}>
                <Text variant="small" color="tertiary">
                  Personal total
                </Text>
                <MoneyText
                  amount={record.personal_total}
                  currency={record.currency === "INR" ? "₹" : ""}
                  variant="bodyMedium"
                />
              </div>
              {record.card_total !== "0.0000" ? (
                <div style={{ display: "flex", justifyContent: "space-between", gap: 12 }}>
                  <Text variant="small" color="tertiary">
                    Company card total
                  </Text>
                  <MoneyText
                    amount={record.card_total}
                    currency={record.currency === "INR" ? "₹" : ""}
                  />
                </div>
              ) : null}
            </div>
          </CardShell>
          <CardShell title="Lines" subtitle={`${record.line_count} on the claim`}>
            {lineRows.length === 0 ? (
              <Text variant="small" color="tertiary">
                Lines are still projecting — refresh in a moment.
              </Text>
            ) : (
              lineRows.map((line) => (
                <RecordRow
                  key={line.line_id}
                  icon="receipt"
                  title={line.description}
                  subtitle={`${shortDate(line.expense_date)} · ${line.category} · ${
                    line.paid_by === "COMPANY_CARD" ? "company card" : "personal"
                  }`}
                  trailingTop={
                    line.amount ? (
                      <MoneyText
                        amount={line.amount}
                        currency={record.currency === "INR" ? "₹" : ""}
                        variant="smallMedium"
                      />
                    ) : undefined
                  }
                />
              ))
            )}
          </CardShell>
        </div>
        <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
          <CardShell title="Receipts" subtitle="Uploaded with the claim">
            {receiptRows.length === 0 ? (
              <Text variant="small" color="tertiary">
                No receipts attached.
              </Text>
            ) : (
              receiptRows.map((receipt) => (
                <RecordRow
                  key={receipt.receipt_id}
                  icon="file"
                  title={receipt.receipt_number ?? "Receipt"}
                  subtitle={
                    receipt.issued_date ? shortDate(receipt.issued_date) : "Uploaded with the claim"
                  }
                  trailingTop={
                    receipt.amount ? (
                      <MoneyText
                        amount={receipt.amount}
                        currency={record.currency === "INR" ? "₹" : ""}
                        variant="smallMedium"
                      />
                    ) : undefined
                  }
                />
              ))
            )}
          </CardShell>
          <CardShell title="What's next" subtitle="Approval happens in the task queue">
            <div className="lm-form">
              <Text variant="small" color="secondary">
                An approver picks this up in their task queue — you'll see the outcome here and in
                your inbox.
              </Text>
              <div className="lm-sticky-cta">
                <Button onClick={() => navigate("/app/inbox")}>Go to tasks</Button>
                <Text variant="caption" color="tertiary">
                  The dedicated tasks surface ships with the approvals lane — the inbox holds the
                  queue in this build.
                </Text>
              </div>
            </div>
          </CardShell>
        </div>
      </div>
    </div>
  );
}
