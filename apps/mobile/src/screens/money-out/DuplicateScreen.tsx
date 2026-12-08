import React, { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useLocalSearchParams, useRouter } from "expo-router";

import {
  Button,
  CardShell,
  EmptyState,
  ErrorState,
  ListRow,
  MoneyText,
  Notice,
  NText,
  Surface,
  useTheme,
} from "@finops/ui-native";

import {
  moneyOutReads,
  resolveBillDuplicate,
  submissionKey,
  type Bill,
} from "../../lib/money-out";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";

function BillFacts({ bill }: { bill: Bill }): React.JSX.Element {
  return (
    <>
      <ListRow title="Vendor reference" subtitle={bill.vendor_reference} />
      <ListRow
        title="Invoice date"
        subtitle={shortDate(bill.vendor_invoice_date)}
      />
      <ListRow title="Lifecycle" subtitle={bill.lifecycle} />
      <ListRow
        title="Declared total"
        trailingTop={
          <MoneyText
            amount={bill.declared_total}
            currency={bill.currency}
            variant="smallMedium"
          />
        }
      />
    </>
  );
}

/** screen.duplicate — "Possible duplicate". Candidates come only from
 * `payables/list_duplicate_candidates`; CONFIRM terminalizes, LEGITIMATE
 * continues the journey. */
export function DuplicateScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const { id: raw } = useLocalSearchParams<{ id: string }>();
  const billId = decodeURIComponent(raw ?? "");
  const tenant = useActiveTenant();
  const queryClient = useQueryClient();
  const detail = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "bill", billId],
    queryFn: () => moneyOutReads.getBill(billId),
    staleTime: stale.feed,
  });
  const bill = detail.data?.bill ?? null;
  const candidates = useQuery({
    queryKey: [
      ...workspaceKeys.tenant(tenant),
      "money-out",
      "duplicate-candidates",
      billId,
    ],
    enabled: !!bill,
    queryFn: () =>
      moneyOutReads.listDuplicateCandidates({
        party_id: bill!.party_id,
        currency: bill!.currency,
        declared_total: bill!.declared_total,
        vendor_invoice_date: bill!.vendor_invoice_date,
        window_days: 30,
        exclude_header_id: bill!.header_id,
      }),
    staleTime: stale.feed,
  });
  const rows = (candidates.data?.items ?? []).filter(
    (candidate) => candidate.bill_id !== billId,
  );
  const [busy, setBusy] = useState<"" | "CONFIRM" | "LEGITIMATE">("");
  const [notice, setNotice] = useState("");

  const resolve = async (decision: "CONFIRM" | "LEGITIMATE") => {
    setBusy(decision);
    setNotice("");
    try {
      await resolveBillDuplicate(
        billId,
        decision,
        decision === "CONFIRM"
          ? "Marked duplicate by reviewer"
          : "Reviewed — legitimate bill",
        submissionKey("payables.bill.resolve_duplicate", { billId, decision }),
      );
      await queryClient.invalidateQueries({
        queryKey: [...workspaceKeys.tenant(tenant), "money-out"],
      });
      router.replace(
        (decision === "CONFIRM"
          ? "/money/bills"
          : `/money/bills/${billId}`) as never,
      );
    } catch (reason) {
      setNotice(queryError(reason));
    } finally {
      setBusy("");
    }
  };

  if (detail.error) {
    return (
      <ScreenShell route="/money/bills" title="Possible duplicate">
        <ErrorState
          title="Couldn't load the bill"
          body={queryError(detail.error)}
          onRetry={() => void detail.refetch()}
        />
      </ScreenShell>
    );
  }
  if (!bill) {
    return (
      <ScreenShell route="/money/bills" title="Possible duplicate">
        <NText variant="body" color={colors.textSecondary}>
          {detail.isLoading ? "Loading…" : "Bill not found."}
        </NText>
      </ScreenShell>
    );
  }

  return (
    <ScreenShell route="/money/bills" title="Possible duplicate">
      <NText variant="body" color={colors.textSecondary}>
        This bill looks like one already on file — decide before anything posts.
      </NText>
      {notice ? (
        <Surface tone="secondary" bordered={false} style={{ padding: 12 }}>
          <NText variant="small" color={colors.textPrimary}>
            {notice}
          </NText>
        </Surface>
      ) : null}
      <CardShell
        icon="receipt"
        title="New bill"
        subtitle={
          bill.duplicate_state === "SUSPECT"
            ? "Flagged for review"
            : "Awaiting review"
        }
      >
        <BillFacts bill={bill} />
        {bill.duplicate_of_bill_id ? (
          <NText variant="caption" color={colors.textTertiary}>
            Matched against bill {bill.duplicate_of_bill_id.slice(0, 8)}…
          </NText>
        ) : null}
      </CardShell>
      <CardShell
        icon="copy"
        title="Look-alikes on file"
        subtitle="Same vendor, same amount, nearby invoice date"
      >
        {candidates.isLoading ? (
          <NText variant="small" color={colors.textTertiary}>
            Checking registered bills…
          </NText>
        ) : candidates.error ? (
          <ErrorState
            title="Couldn't load candidates"
            body={queryError(candidates.error)}
            onRetry={() => void candidates.refetch()}
          />
        ) : rows.length === 0 ? (
          <EmptyState
            icon="receipt"
            title="No matching bills"
            body="Nothing else on file shares these details — safe to continue."
          />
        ) : (
          rows.map((candidate) => (
            <ListRow
              key={candidate.bill_id}
              icon="receipt"
              title={candidate.vendor_reference}
              subtitle={`${shortDate(candidate.vendor_invoice_date)} · ${candidate.lifecycle}`}
              status={{
                label: candidate.lifecycle,
                tone:
                  candidate.lifecycle === "POSTED"
                    ? "danger"
                    : candidate.lifecycle === "DUPLICATE"
                      ? "warning"
                      : "neutral",
              }}
            />
          ))
        )}
      </CardShell>
      {bill?.duplicate_state === "SUSPECT" ? (
        <CardShell
          icon="check"
          title="Decision"
          subtitle="Confirmed duplicates never post"
        >
          <Button
            variant="danger"
            onPress={() => void resolve("CONFIRM")}
            loading={busy === "CONFIRM"}
            disabled={busy === "LEGITIMATE"}
            block
          >
            It's a duplicate
          </Button>
          <Button
            variant="secondary"
            onPress={() => void resolve("LEGITIMATE")}
            loading={busy === "LEGITIMATE"}
            disabled={busy === "CONFIRM"}
            block
          >
            Not a duplicate — continue
          </Button>
          <NText variant="caption" color={colors.textTertiary}>
            A confirmed duplicate stays on record but never posts.
          </NText>
        </CardShell>
      ) : bill ? (
        <Notice tone="info" title="No decision needed">
          This bill is {bill.duplicate_state.toLowerCase()} — decisions are only
          open while a bill is flagged as a suspect.
        </Notice>
      ) : null}
    </ScreenShell>
  );
}
