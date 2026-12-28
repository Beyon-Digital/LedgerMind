import React from "react";
import { useQuery } from "@tanstack/react-query";
import { useLocalSearchParams, useRouter } from "expo-router";

import {
  Badge,
  Button,
  CardShell,
  CompletionHero,
  ErrorState,
  ListRow,
  NText,
  useTheme,
} from "@finops/ui-native";

import { moneyOutReads } from "../../lib/money-out";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";
import { RecordSkeleton } from "../../components/skeletons";
import { CLAIM_WORDS } from "../../lib/changes";
import { expenseCategoryIcon } from "../../lib/row-icons";
import { ClaimActions } from "./ClaimActions";
import { formatMoney } from "@finops/api-client";

const LIFECYCLE_TONES: Record<
  string,
  "neutral" | "accent" | "success" | "warning" | "danger"
> = {
  SUBMITTED: "accent",
  APPROVED: "warning",
  POSTED: "success",
  REJECTED: "danger",
  DUPLICATE: "danger",
  DRAFT: "neutral",
};

/** A rejected or duplicate claim is not a finished submission: no success mark. */
const ACCEPTED_LIFECYCLES = new Set(["SUBMITTED", "APPROVED", "POSTED"]);

/** screen.expense-submitted — "Expense submitted". Totals and the policy
 * outcome arrive on the claim — submitting is not reimbursement. */
export function ExpenseSubmittedScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const { id: raw, from } = useLocalSearchParams<{
    id: string;
    from?: string;
  }>();
  // Opened from the list it is a record, not a submission just made.
  const listed = from === "list";
  const claimId = decodeURIComponent(raw ?? "");
  const tenant = useActiveTenant();
  const claim = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "claim", claimId],
    queryFn: () => moneyOutReads.getClaim(claimId),
    staleTime: stale.feed,
  });
  const lines = useQuery({
    queryKey: [
      ...workspaceKeys.tenant(tenant),
      "money-out",
      "claim-lines",
      claimId,
    ],
    queryFn: () => moneyOutReads.listClaimLines(claimId),
    staleTime: stale.feed,
    enabled: !!claim.data,
  });
  const receipts = useQuery({
    queryKey: [
      ...workspaceKeys.tenant(tenant),
      "money-out",
      "claim-receipts",
      claimId,
    ],
    queryFn: () => moneyOutReads.listClaimReceipts(claimId),
    staleTime: stale.feed,
    enabled: !!claim.data,
  });

  if (claim.error) {
    return (
      <ScreenShell route="/tools/expense" title="Expense submitted">
        <ErrorState
          title="Couldn't load the claim"
          body={queryError(claim.error)}
          onRetry={() => void claim.refetch()}
        />
      </ScreenShell>
    );
  }
  if (!claim.data) {
    return (
      <ScreenShell route="/tools/expense" title="Expense submitted">
        {claim.isLoading ? (
          <RecordSkeleton label="Loading the claim" />
        ) : (
          <NText variant="body" color={colors.textSecondary}>
            Claim not found.
          </NText>
        )}
      </ScreenShell>
    );
  }

  const record = claim.data;
  const lineRows = lines.data?.items ?? [];
  const receiptRows = receipts.data?.items ?? [];

  return (
    <ScreenShell
      route="/tools/expense"
      title={listed ? record.claim_reference : "Expense submitted"}
    >
      {listed ? (
        <Badge tone={LIFECYCLE_TONES[record.lifecycle] ?? "neutral"}>
          {CLAIM_WORDS[record.lifecycle] ?? record.lifecycle}
        </Badge>
      ) : ACCEPTED_LIFECYCLES.has(record.lifecycle) ? (
        <CompletionHero
          title="Expense submitted"
          detail="The claim is in the policy queue. Submitting is not reimbursement."
          primaryAction={
            <Button onPress={() => router.push("/tasks" as never)} block>
              Go to tasks
            </Button>
          }
        >
          <Badge tone={LIFECYCLE_TONES[record.lifecycle] ?? "neutral"}>
            {record.lifecycle}
          </Badge>
        </CompletionHero>
      ) : (
        <>
          <NText variant="body" color={colors.textSecondary}>
            The claim is in the policy queue — submitting is not reimbursement.
          </NText>
          <Badge tone={LIFECYCLE_TONES[record.lifecycle] ?? "neutral"}>
            {record.lifecycle}
          </Badge>
        </>
      )}
      <ClaimActions
        claim={record}
        lifecycle={record.lifecycle}
        reference={record.claim_reference}
      />
      <CardShell
        icon="expenses"
        title="The claim"
        subtitle={record.claim_reference}
      >
        <ListRow title="Reference" subtitle={record.claim_reference} />
        <ListRow title="Report date" subtitle={shortDate(record.report_date)} />
        <ListRow
          title="Policy"
          subtitle={record.policy_set_name ?? "DEFAULT"}
        />
        <ListRow
          title="Policy outcome"
          subtitle={
            record.policy_outcome
              ? record.policy_outcome.replace(/_/g, " ").toLowerCase()
              : "pending"
          }
        />
        <ListRow
          title="Personal total"
          amount={formatMoney(record.personal_total, record.currency)}
        />
        {record.card_total !== "0.0000" ? (
          <ListRow
            title="Company card total"
            amount={formatMoney(record.card_total, record.currency)}
          />
        ) : null}
      </CardShell>
      <CardShell
        icon="tasks"
        title="Lines"
        subtitle={`${record.line_count} on the claim`}
      >
        {lineRows.length === 0 ? (
          <NText variant="small" color={colors.textTertiary}>
            Lines are still projecting — refresh in a moment.
          </NText>
        ) : (
          lineRows.map((line) => (
            <ListRow
              key={line.line_id}
              icon={expenseCategoryIcon(line.category)}
              title={line.description}
              subtitle={`${shortDate(line.expense_date)} · ${line.category} · ${
                line.paid_by === "COMPANY_CARD" ? "company card" : "personal"
              }`}
              amount={
                line.amount
                  ? formatMoney(line.amount, record.currency)
                  : undefined
              }
            />
          ))
        )}
      </CardShell>
      <CardShell
        icon="attachment"
        title="Receipts"
        subtitle="Uploaded with the claim"
      >
        {receiptRows.length === 0 ? (
          <NText variant="small" color={colors.textTertiary}>
            No receipts attached.
          </NText>
        ) : (
          receiptRows.map((receipt) => (
            <ListRow
              key={receipt.receipt_id}
              icon="file"
              title={receipt.receipt_number ?? "Receipt"}
              subtitle={
                receipt.issued_date
                  ? shortDate(receipt.issued_date)
                  : "Uploaded with the claim"
              }
              amount={
                receipt.amount
                  ? formatMoney(receipt.amount, record.currency)
                  : undefined
              }
            />
          ))
        )}
      </CardShell>
      <CardShell
        icon="arrow"
        title="What's next"
        subtitle="Approval happens in the task queue"
      >
        <NText variant="small" color={colors.textSecondary}>
          An approver picks this up in their task queue — you'll see the outcome
          here and in Inbox.
        </NText>
      </CardShell>
    </ScreenShell>
  );
}
