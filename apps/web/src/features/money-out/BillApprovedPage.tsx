import { useQuery } from "@tanstack/react-query";

import {
  Badge,
  Button,
  CardShell,
  ErrorState,
  MoneyText,
  PageHeader,
  Surface,
  Text,
} from "@finops/ui";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { ApiError } from "@finops/api-client";
import { moneyOutReads } from "./api";

/** screen.bill-approved — "Bill approved, not paid" (workspace layout).
 * Approve ≠ payment: the payment CTA hands off to the payments lane at
 * `/app/money/payments` (placeholder until that lane ships). */
export function BillApprovedPage({ billId }: { billId: string }): React.JSX.Element {
  const tenant = useActiveTenant();
  const detail = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "bill", billId],
    queryFn: () => moneyOutReads.getBill(billId),
    staleTime: stale.feed,
  });
  const bill = detail.data?.bill ?? null;
  const schedule = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "bill-schedule", bill?.header_id],
    enabled: !!bill,
    queryFn: () => moneyOutReads.getSchedule(bill!.header_id),
    staleTime: stale.feed,
  });

  if (detail.error) {
    return (
      <div className="lm-page">
        <PageHeader title="Bill approved" />
        <ErrorState
          title="Couldn't load the bill"
          body={queryError(detail.error)}
          onRetry={() => void detail.refetch()}
        />
      </div>
    );
  }
  if (!bill) {
    return (
      <div className="lm-page">
        <PageHeader title="Bill approved" subtitle={detail.isLoading ? "Loading…" : undefined} />
      </div>
    );
  }

  const rows = schedule.data ? [schedule.data] : [];

  return (
    <div className="lm-page">
      <PageHeader
        title="Bill approved"
        subtitle="On the books — approval is not settlement."
        actions={<Badge tone="success">{bill.lifecycle}</Badge>}
      />
      <div className="lm-grid-2">
        <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
          <CardShell title="Approved bill" subtitle={bill.document_number ?? undefined}>
            <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
              {[
                ["Vendor reference", bill.vendor_reference],
                ["Invoice date", shortDate(bill.vendor_invoice_date)],
                ["Document", bill.document_number ?? "—"],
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
                  Declared total
                </Text>
                <MoneyText
                  amount={bill.declared_total}
                  currency={bill.currency === "INR" ? "₹" : ""}
                  variant="bodyMedium"
                />
              </div>
            </div>
          </CardShell>
          <CardShell
            title="Payment schedule"
            subtitle="Due dates and states from the posted schedule"
          >
            {schedule.isLoading ? (
              <Text variant="small" color="tertiary">
                Loading schedule…
              </Text>
            ) : schedule.error &&
              !(schedule.error instanceof ApiError && schedule.error.kind === "not_found") ? (
              <ErrorState
                title="Couldn't load the schedule"
                body={queryError(schedule.error)}
                onRetry={() => void schedule.refetch()}
              />
            ) : rows.length === 0 ? (
              <Text variant="small" color="tertiary">
                No schedule yet — the payable materialises on the next projection pass.
              </Text>
            ) : (
              rows.map((row) => (
                <div
                  key={row.schedule_id}
                  style={{
                    display: "flex",
                    justifyContent: "space-between",
                    alignItems: "center",
                    gap: 12,
                    padding: "8px 0",
                    borderBottom: "1px solid var(--lm-border-default)",
                  }}
                >
                  <div>
                    <Text variant="smallMedium" color="primary" as="p">
                      Due {shortDate(row.due_date)}
                    </Text>
                    <Text variant="caption" color="tertiary" as="p">
                      {row.state}
                      {row.early_discount_percent
                        ? ` · ${row.early_discount_percent} early discount before ${shortDate(row.early_discount_before ?? "")}`
                        : ""}
                    </Text>
                  </div>
                  <MoneyText
                    amount={row.amount}
                    currency={bill.currency === "INR" ? "₹" : ""}
                    variant="smallMedium"
                  />
                </div>
              ))
            )}
          </CardShell>
        </div>
        <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
          <CardShell title="What's next" subtitle="This lane stops at approval">
            <div className="lm-form">
              <Text variant="small" color="secondary">
                Paying a bill is a separate, guarded step — the payments lane handles bank runs,
                allocations, and releases.
              </Text>
              <div className="lm-sticky-cta">
                <Button icon="wallet" onClick={() => navigate("/app/money/payments")}>
                  Go to payments
                </Button>
                <Text variant="caption" color="tertiary">
                  The payments lane ships with the money-out payments phase — this route is its
                  entry placeholder.
                </Text>
              </div>
            </div>
          </CardShell>
          {bill.evidence_id ? (
            <Surface tone="secondary" radius="md" style={{ padding: 12 }}>
              <Button
                variant="ghost"
                size="sm"
                icon="file"
                onClick={() => navigate(`/app/money/evidence/${bill.evidence_id}`)}
              >
                Follow the evidence
              </Button>
            </Surface>
          ) : null}
        </div>
      </div>
    </div>
  );
}
