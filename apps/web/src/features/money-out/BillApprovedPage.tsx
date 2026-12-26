import { useQuery } from "@tanstack/react-query";

import { ErrorState, MoneyText, PageHeader, Text } from "@finops/ui";
import { Button, CompletionHero, Skeleton } from "@finops/ui/primitives";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { ApiError } from "@finops/api-client";
import { CompletionSkeleton } from "../common/CompletionSkeleton";
import { SectionCard } from "../money-in/shared";
import { IssuedTax } from "../suite/IssuedTax";
import { usePayBill } from "../paying/usePayBill";
import { moneyOutReads } from "./api";

/** screen.bill-approved — "Bill approved, not paid" (workspace layout).
 * Approve ≠ payment: the payment CTA hands off to the payments lane at
 * `/app/money/payments`. */
export function BillApprovedPage({ billId }: { billId: string }): React.JSX.Element {
  const tenant = useActiveTenant();
  const detail = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "bill", billId],
    queryFn: () => moneyOutReads.getBill(billId),
    staleTime: stale.feed,
  });
  const bill = detail.data?.bill ?? null;
  const pay = usePayBill(bill);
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
        {detail.isLoading ? <CompletionSkeleton /> : <PageHeader title="Bill approved" />}
      </div>
    );
  }

  const rows = schedule.data ? [schedule.data] : [];

  return (
    <div className="lm-page">
      <CompletionHero
        as="h1"
        title="Bill approved"
        detail={pay.paid ? "Paid" : "Not paid yet"}
        amount={
          <MoneyText amount={bill.declared_total} currency={bill.currency} variant="heading" />
        }
        primary={
          <Button variant="primary" onClick={() => navigate(pay.href ?? "/app/money/payments")}>
            {pay.href ? "Pay this bill" : "Go to payments"}
          </Button>
        }
        secondary={
          bill.evidence_id ? (
            <Button
              variant="ghost"
              onClick={() => navigate(`/app/money/evidence/${bill.evidence_id}`)}
            >
              View document
            </Button>
          ) : undefined
        }
      />
      <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
        <SectionCard icon="receipt" title="Approved bill">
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
          </div>
        </SectionCard>
        <IssuedTax headerId={bill.header_id} currency={bill.currency} />
        <SectionCard icon="calendar" title="Payment schedule">
          {schedule.isLoading ? (
            <Skeleton className="h-10 w-full" />
          ) : schedule.error &&
            !(schedule.error instanceof ApiError && schedule.error.kind === "not_found") ? (
            <ErrorState
              title="Couldn't load the schedule"
              body={queryError(schedule.error)}
              onRetry={() => void schedule.refetch()}
            />
          ) : rows.length === 0 ? (
            <Text variant="small" color="tertiary">
              No schedule yet.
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
                <MoneyText amount={row.amount} currency={bill.currency} variant="smallMedium" />
              </div>
            ))
          )}
        </SectionCard>
      </div>
    </div>
  );
}
