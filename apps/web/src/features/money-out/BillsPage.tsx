import { useState } from "react";
import { useInfiniteQuery } from "@tanstack/react-query";

import { Button, DataCard, MoneyText, PageHeader, RecordRow, Segmented, Text } from "@finops/ui";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { moneyOutReads } from "./api";

const LIFECYCLES = [
  { value: "", label: "All" },
  { value: "received", label: "Received" },
  { value: "submitted", label: "Submitted" },
  { value: "approved", label: "Approved" },
  { value: "posted", label: "Posted" },
] as const;

type LifecycleFilter = (typeof LIFECYCLES)[number]["value"];

const LIFECYCLE_TONES: Record<string, "neutral" | "accent" | "success" | "warning" | "danger"> = {
  RECEIVED: "neutral",
  SUBMITTED: "accent",
  APPROVED: "warning",
  POSTED: "success",
  REJECTED: "danger",
  CANCELLED: "neutral",
  DUPLICATE: "danger",
};

/** Bills intake list — the entry point for flow.document's back half and
 * flow.bill. Not a design-map screen of its own; it exists so the lane's
 * bill-review / duplicate / approved surfaces are reachable. */
export function BillsPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const [lifecycle, setLifecycle] = useState<LifecycleFilter>("");
  const bills = useInfiniteQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "bills", lifecycle],
    staleTime: stale.feed,
    queryFn: ({ pageParam }) =>
      moneyOutReads.listBills({
        lifecycle: (lifecycle || undefined) as
          | "received"
          | "submitted"
          | "approved"
          | "rejected"
          | "posted"
          | "cancelled"
          | "duplicate"
          | undefined,
        cursor: pageParam || undefined,
        limit: 50,
      }),
    initialPageParam: "",
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const items = bills.data?.pages.flatMap((page) => page.items) ?? [];

  return (
    <div className="lm-page">
      <PageHeader
        title="Bills"
        subtitle="Vendor bills from document to posting — approval is not settlement."
        actions={
          <div style={{ display: "flex", gap: 8 }}>
            <Button variant="secondary" onClick={() => navigate("/app/money/bills/new")}>
              Enter a bill
            </Button>
            <Button icon="plus" onClick={() => navigate("/app/money/documents/new")}>
              Add a bill document
            </Button>
          </div>
        }
      />
      <Segmented
        options={LIFECYCLES.map((entry) => ({ value: entry.value, label: entry.label }))}
        value={lifecycle}
        onChange={setLifecycle}
        aria-label="Filter bills by status"
      />
      <DataCard
        title="Registered bills"
        subtitle={`${items.length} shown`}
        loading={bills.isLoading}
        error={bills.error ? { message: queryError(bills.error) } : null}
        onRetry={() => void bills.refetch()}
        empty={{
          title: "No bills here yet",
          body: "Upload a supplier bill document, or enter a bill by hand. Either way you review it before it goes for approval.",
          action: (
            <Button icon="upload" onClick={() => navigate("/app/money/documents/new")}>
              Add a document
            </Button>
          ),
        }}
        footer={
          bills.hasNextPage ? (
            <Button
              variant="ghost"
              size="sm"
              onClick={() => void bills.fetchNextPage()}
              loading={bills.isFetchingNextPage}
            >
              Load more bills
            </Button>
          ) : undefined
        }
      >
        {items.map((bill) => (
          <RecordRow
            key={bill.bill_id}
            icon="receipt"
            title={bill.vendor_reference}
            subtitle={shortDate(bill.vendor_invoice_date)}
            trailingTop={<MoneyText amount={bill.declared_total} variant="smallMedium" />}
            trailingBottom={
              bill.document_number ? (
                <Text variant="caption" color="tertiary">
                  {bill.document_number}
                </Text>
              ) : undefined
            }
            status={{
              label:
                bill.duplicate_state === "SUSPECT"
                  ? "Possible duplicate"
                  : bill.lifecycle.charAt(0) + bill.lifecycle.slice(1).toLowerCase(),
              tone:
                bill.duplicate_state === "SUSPECT"
                  ? "warning"
                  : (LIFECYCLE_TONES[bill.lifecycle] ?? "neutral"),
            }}
            onClick={() =>
              navigate(
                bill.duplicate_state === "SUSPECT"
                  ? `/app/money/bills/${bill.bill_id}/duplicate`
                  : bill.lifecycle === "POSTED"
                    ? `/app/money/bills/${bill.bill_id}/approved`
                    : `/app/money/bills/${bill.bill_id}`,
              )
            }
          />
        ))}
      </DataCard>
    </div>
  );
}
