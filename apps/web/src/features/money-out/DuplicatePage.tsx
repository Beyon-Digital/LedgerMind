import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";

import {
  Badge,
  Button,
  CardShell,
  EmptyState,
  ErrorState,
  MoneyText,
  PageHeader,
  RecordRow,
  Surface,
  Text,
} from "@finops/ui";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { moneyOutReads, resolveBillDuplicate, submissionKey, type Bill } from "./api";

function BillFacts({ bill }: { bill: Bill }): React.JSX.Element {
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
      {[
        ["Vendor reference", bill.vendor_reference],
        ["Invoice date", shortDate(bill.vendor_invoice_date)],
        ["Lifecycle", bill.lifecycle],
      ].map(([label, value]) => (
        <div key={label} style={{ display: "flex", justifyContent: "space-between", gap: 12 }}>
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
          Declared total
        </Text>
        <MoneyText amount={bill.declared_total} currency={bill.currency === "INR" ? "₹" : ""} />
      </div>
    </div>
  );
}

/** screen.duplicate — "Possible duplicate" (decision layout). Candidates
 * come only from `payables/list_duplicate_candidates` — the client never
 * compares amounts itself. CONFIRM terminalizes the bill; LEGITIMATE marks
 * it OVERRIDDEN and continues the journey. */
export function DuplicatePage({ billId }: { billId: string }): React.JSX.Element {
  const tenant = useActiveTenant();
  const queryClient = useQueryClient();
  const detail = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "bill", billId],
    queryFn: () => moneyOutReads.getBill(billId),
    staleTime: stale.feed,
  });
  const bill = detail.data?.bill ?? null;
  const candidates = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "duplicate-candidates", billId],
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
  const rows = (candidates.data?.items ?? []).filter((candidate) => candidate.bill_id !== billId);
  const [busy, setBusy] = useState<"" | "CONFIRM" | "LEGITIMATE">("");
  const [notice, setNotice] = useState("");

  const resolve = async (decision: "CONFIRM" | "LEGITIMATE") => {
    setBusy(decision);
    setNotice("");
    try {
      await resolveBillDuplicate(
        billId,
        decision,
        decision === "CONFIRM" ? "Marked duplicate by reviewer" : "Reviewed — legitimate bill",
        submissionKey("payables.bill.resolve_duplicate", { billId, decision }),
      );
      await queryClient.invalidateQueries({
        queryKey: [...workspaceKeys.tenant(tenant), "money-out"],
      });
      navigate(decision === "CONFIRM" ? "/app/money/bills" : `/app/money/bills/${billId}`);
    } catch (reason) {
      setNotice(queryError(reason));
    } finally {
      setBusy("");
    }
  };

  return (
    <div className="lm-page">
      <PageHeader
        title="Possible duplicate"
        subtitle="This bill looks like one already on file — decide before anything posts."
      />
      {notice ? (
        <Surface tone="secondary" radius="md" style={{ padding: 12 }} role="alert">
          <Text variant="small" color="primary">
            {notice}
          </Text>
        </Surface>
      ) : null}
      {detail.error ? (
        <ErrorState
          title="Couldn't load the bill"
          body={queryError(detail.error)}
          onRetry={() => void detail.refetch()}
        />
      ) : bill ? (
        <div className="lm-grid-2">
          <CardShell
            title="New bill"
            subtitle={bill.duplicate_state === "SUSPECT" ? "Flagged for review" : "Awaiting review"}
          >
            <BillFacts bill={bill} />
            {bill.duplicate_of_bill_id ? (
              <Text variant="caption" color="tertiary">
                Matched against bill {bill.duplicate_of_bill_id.slice(0, 8)}…
              </Text>
            ) : null}
          </CardShell>
          <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
            <CardShell
              title="Look-alikes on file"
              subtitle="Same vendor, same amount, nearby invoice date"
            >
              {candidates.isLoading ? (
                <Text variant="small" color="tertiary">
                  Checking registered bills…
                </Text>
              ) : candidates.error ? (
                <ErrorState
                  title="Couldn't load candidates"
                  body={queryError(candidates.error)}
                  onRetry={() => void candidates.refetch()}
                />
              ) : rows.length === 0 ? (
                <EmptyState
                  icon="check"
                  title="No matching bills"
                  body="Nothing else on file shares these details — safe to continue."
                />
              ) : (
                rows.map((candidate) => (
                  <RecordRow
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
            {bill.duplicate_state === "SUSPECT" ? (
              <CardShell title="Decision" subtitle="Confirmed duplicates never post">
                <div className="lm-form">
                  <div className="lm-sticky-cta">
                    <Button
                      variant="danger"
                      onClick={() => void resolve("CONFIRM")}
                      loading={busy === "CONFIRM"}
                      disabled={busy === "LEGITIMATE"}
                    >
                      It's a duplicate
                    </Button>
                    <Button
                      variant="secondary"
                      onClick={() => void resolve("LEGITIMATE")}
                      loading={busy === "LEGITIMATE"}
                      disabled={busy === "CONFIRM"}
                    >
                      Not a duplicate — continue
                    </Button>
                    <Badge tone="neutral">
                      A confirmed duplicate stays on record but never posts.
                    </Badge>
                  </div>
                </div>
              </CardShell>
            ) : (
              <Badge tone="neutral">
                This bill is {bill.duplicate_state.toLowerCase()} — decisions are only open while a
                bill is flagged as a suspect.
              </Badge>
            )}
          </div>
        </div>
      ) : null}
    </div>
  );
}
