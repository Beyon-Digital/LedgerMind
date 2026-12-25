import { useQuery } from "@tanstack/react-query";

import { ErrorState, MoneyText, PageHeader, RecordRow, Text } from "@finops/ui";
import { Button, CompletionHero, Skeleton } from "@finops/ui/primitives";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { CompletionSkeleton } from "../common/CompletionSkeleton";
import { SectionCard } from "../money-in/shared";
import { moneyOutReads } from "../money-out/api";
import { LIFECYCLE_LABELS, type ClaimLifecycle } from "./api";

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
        {claim.isLoading ? <CompletionSkeleton /> : <PageHeader title="Expense submitted" />}
      </div>
    );
  }

  const record = claim.data;
  const lineRows = lines.data?.items ?? [];
  const receiptRows = receipts.data?.items ?? [];

  const status = LIFECYCLE_LABELS[record.lifecycle as ClaimLifecycle] ?? record.lifecycle;
  const rejected = record.lifecycle === "REJECTED" || record.lifecycle === "DUPLICATE";
  const viewClaims = (
    <Button variant="primary" onClick={() => navigate("/app/tools/expenses")}>
      View claims
    </Button>
  );

  return (
    <div className="lm-page">
      {rejected ? (
        <>
          <PageHeader title="Expense submitted" subtitle={status} />
          <div>{viewClaims}</div>
        </>
      ) : (
        <CompletionHero
          as="h1"
          title="Expense submitted"
          detail={record.claim_reference}
          primary={viewClaims}
        />
      )}
      <div className="lm-grid-2">
        <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
          <SectionCard icon="expenses" title="The claim">
            <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
              {[
                ["Status", status],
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
                  currency={record.currency}
                  variant="bodyMedium"
                />
              </div>
              {record.card_total !== "0.0000" ? (
                <div style={{ display: "flex", justifyContent: "space-between", gap: 12 }}>
                  <Text variant="small" color="tertiary">
                    Company card total
                  </Text>
                  <MoneyText amount={record.card_total} currency={record.currency} />
                </div>
              ) : null}
            </div>
          </SectionCard>
          <SectionCard icon="tasks" title="Lines" subtitle={`${record.line_count} on the claim`}>
            {lines.isLoading ? (
              <Skeleton className="h-10 w-full" />
            ) : lineRows.length === 0 ? (
              <Text variant="small" color="tertiary">
                Lines not ready yet
              </Text>
            ) : (
              lineRows.map((line) => (
                <RecordRow
                  key={line.line_id}
                  icon={line.paid_by === "COMPANY_CARD" ? "payments" : "wallet"}
                  title={line.description}
                  subtitle={[
                    shortDate(line.expense_date),
                    line.category,
                    line.paid_by === "COMPANY_CARD" ? "company card" : "personal",
                    line.supplier_invoice
                      ? `invoice ${line.supplier_invoice.number} from ${line.supplier_invoice.gstin}`
                      : null,
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                  trailingTop={
                    line.amount ? (
                      <MoneyText
                        amount={line.amount}
                        currency={record.currency}
                        variant="smallMedium"
                      />
                    ) : undefined
                  }
                />
              ))
            )}
          </SectionCard>
        </div>
        <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
          <SectionCard icon="receipt" title="Receipts">
            {receipts.isLoading ? (
              <Skeleton className="h-10 w-full" />
            ) : receiptRows.length === 0 ? (
              <Text variant="small" color="tertiary">
                No receipts attached.
              </Text>
            ) : (
              receiptRows.map((receipt) => (
                <RecordRow
                  key={receipt.receipt_id}
                  icon="file"
                  title={receipt.receipt_number ?? "Receipt"}
                  subtitle={receipt.issued_date ? shortDate(receipt.issued_date) : undefined}
                  trailingTop={
                    receipt.amount ? (
                      <MoneyText
                        amount={receipt.amount}
                        currency={record.currency}
                        variant="smallMedium"
                      />
                    ) : undefined
                  }
                />
              ))
            )}
          </SectionCard>
        </div>
      </div>
    </div>
  );
}
