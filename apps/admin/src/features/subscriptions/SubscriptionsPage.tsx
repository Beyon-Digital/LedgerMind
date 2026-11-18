import { useState } from "react";

import { Button } from "@astryxdesign/core/Button";
import { Link } from "@astryxdesign/core/Link";
import { HStack, VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";

import { BillingTabs } from "@/components/BillingTabs";
import { type Column, DataTable } from "@/components/DataTable";
import { FilterBar } from "@/components/FilterBar";
import { PageHeader } from "@/components/PageHeader";
import { StatusBadge } from "@/components/StatusBadge";
import { formatDate, intervalLabel } from "@/lib/format";
import { useBreakpoint, useTouchSize } from "@/lib/breakpoint";
import { flattenPages } from "@/lib/hooks";
import { formatMoney } from "@/lib/money";
import { useSubscriptionList } from "@/lib/queries";
import type { SubscriptionDetail, SubscriptionStatus } from "@/lib/types";

import { AssignPlanDialog, CancelSubscriptionDialog } from "./SubscriptionDialogs";

const STATUS_OPTIONS = [
  { value: "", label: "All statuses" },
  { value: "TRIALING", label: "Trialing" },
  { value: "ACTIVE", label: "Active" },
  { value: "PAST_DUE", label: "Past due" },
  { value: "CANCELED", label: "Canceled" },
];

type Dialog = { kind: "change" | "cancel"; subscription: SubscriptionDetail };

export function SubscriptionsPage() {
  const layout = useBreakpoint();
  const touch = useTouchSize();
  const [status, setStatus] = useState("");
  const [dialog, setDialog] = useState<Dialog | null>(null);
  const query = useSubscriptionList({
    status: (status || undefined) as SubscriptionStatus | undefined,
  });
  const rows = flattenPages(query.data?.pages);

  const columns: Column<SubscriptionDetail>[] = [
    {
      key: "tenant",
      header: "Tenant",
      card: "title",
      cardRender: (subscription) => <Text weight="medium">{subscription.tenant_name}</Text>,
      render: (subscription) => (
        <Link href={`/tenants/${encodeURIComponent(subscription.tenant_id)}`} color="accent">
          {subscription.tenant_name}
        </Link>
      ),
    },
    {
      key: "plan",
      header: "Plan",
      render: (subscription) => <Text>{subscription.plan_name}</Text>,
    },
    {
      key: "status",
      header: "Status",
      card: "badge",
      render: (subscription) => (
        <VStack gap={1}>
          <StatusBadge status={subscription.status} />
          {subscription.cancel_at_period_end ? (
            <Text type="supporting">Cancels at period end</Text>
          ) : null}
        </VStack>
      ),
    },
    {
      key: "price",
      header: "Price",
      align: "end",
      render: (subscription) => (
        <Text hasTabularNumbers>
          {formatMoney(subscription.amount, subscription.currency)} /{" "}
          {intervalLabel(subscription.interval)}
        </Text>
      ),
    },
    {
      key: "period",
      header: "Period ends",
      render: (subscription) => (
        <Text className="nowrap">{formatDate(subscription.current_period_end)}</Text>
      ),
    },
    {
      key: "actions",
      header: "",
      align: "end",
      minWidth: 220,
      card: "actions",
      render: (subscription) =>
        subscription.status === "CANCELED" ? null : (
          <HStack gap={1} hAlign="end">
            <Button
              label="Change plan"
              size={touch === "lg" ? "lg" : "sm"}
              variant="ghost"
              onClick={() => setDialog({ kind: "change", subscription })}
            />
            {subscription.cancel_at_period_end ? null : (
              <Button
                label="Cancel"
                size={touch === "lg" ? "lg" : "sm"}
                variant="ghost"
                tooltip={`Cancel the subscription for ${subscription.tenant_name}`}
                onClick={() => setDialog({ kind: "cancel", subscription })}
              />
            )}
          </HStack>
        ),
    },
  ];

  return (
    <VStack gap={6}>
      <BillingTabs current="subscriptions" />
      <PageHeader
        title="Subscriptions"
        description="Commercial state only. Changes here do not charge a payment method."
      />
      <FilterBar
        fields={[
          {
            id: "status",
            label: "Status",
            kind: "select",
            value: status,
            onChange: setStatus,
            options: STATUS_OPTIONS,
          },
        ]}
        onClear={() => setStatus("")}
      />
      <DataTable
        label="Subscriptions"
        presentation={layout === "desktop" ? "table" : "cards"}
        columns={columns}
        rows={rows}
        getRowId={(subscription) => subscription.id}
        getRowHref={(subscription) => `/tenants/${encodeURIComponent(subscription.tenant_id)}`}
        isPending={query.isPending}
        error={query.error}
        onRetry={() =>
          void (query.isError && rows.length > 0 ? query.fetchNextPage() : query.refetch())
        }
        empty={{
          title: status ? "No subscriptions have this status." : "No subscriptions yet.",
          description: status ? undefined : "Assign a plan to a tenant from its detail page.",
          action: status ? (
            <Button label="Show all statuses" variant="secondary" onClick={() => setStatus("")} />
          ) : undefined,
        }}
        hasMore={query.hasNextPage}
        isLoadingMore={query.isFetchingNextPage}
        onLoadMore={() => void query.fetchNextPage()}
      />
      {dialog?.kind === "change" ? (
        <AssignPlanDialog
          tenantId={dialog.subscription.tenant_id}
          tenantName={dialog.subscription.tenant_name}
          current={dialog.subscription}
          onClose={() => setDialog(null)}
        />
      ) : null}
      {dialog?.kind === "cancel" ? (
        <CancelSubscriptionDialog
          tenantId={dialog.subscription.tenant_id}
          tenantName={dialog.subscription.tenant_name}
          onClose={() => setDialog(null)}
        />
      ) : null}
    </VStack>
  );
}
