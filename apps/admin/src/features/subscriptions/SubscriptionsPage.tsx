import { type ComponentProps, useState } from "react";

import { Button } from "@astryxdesign/core/Button";
import { Link } from "@astryxdesign/core/Link";
import { HStack, VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";
import { ToggleButton } from "@astryxdesign/core/ToggleButton";
import {
  ArrowLeftRight,
  Building2,
  CircleAlert,
  CircleCheck,
  CircleMinus,
  CircleX,
  Clock,
  CreditCard,
  Layers,
  SearchX,
} from "lucide-react";

import { BillingTabs } from "@/components/BillingTabs";
import { type Column, DataTable } from "@/components/DataTable";
import type { EmptyBlock } from "@/components/Feedback";
import { PageHeader } from "@/components/PageHeader";
import { StatusBadge } from "@/components/StatusBadge";
import { NameCell } from "@/components/Visual";
import { formatDate, intervalLabel } from "@/lib/format";
import { useBreakpoint, useTouchSize } from "@/lib/breakpoint";
import { flattenPages } from "@/lib/hooks";
import { formatMoney } from "@/lib/money";
import { useSubscriptionList } from "@/lib/queries";
import type { SubscriptionDetail, SubscriptionStatus } from "@/lib/types";

import { intervalIcon } from "../plans/interval-icon";
import { AssignPlanDialog, CancelSubscriptionDialog } from "./SubscriptionDialogs";

/** The status filter. Each status carries the same picture as its badge. */
const STATUS_OPTIONS = [
  { value: "", label: "All statuses", icon: Layers },
  { value: "TRIALING", label: "Trialing", icon: Clock },
  { value: "ACTIVE", label: "Active", icon: CircleCheck },
  { value: "PAST_DUE", label: "Past due", icon: CircleAlert },
  { value: "CANCELED", label: "Canceled", icon: CircleMinus },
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
      minWidth: 200,
      cardRender: (subscription) => (
        <NameCell name={subscription.tenant_name}>
          <Text weight="medium">{subscription.tenant_name}</Text>
        </NameCell>
      ),
      render: (subscription) => (
        <NameCell name={subscription.tenant_name}>
          <Link href={`/tenants/${encodeURIComponent(subscription.tenant_id)}`} color="accent">
            {subscription.tenant_name}
          </Link>
        </NameCell>
      ),
    },
    {
      key: "plan",
      header: "Plan",
      render: (subscription) => (
        <NameCell icon={intervalIcon(subscription.interval)} tone="muted">
          <Text>{subscription.plan_name}</Text>
        </NameCell>
      ),
      cardRender: (subscription) => <Text>{subscription.plan_name}</Text>,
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
      minWidth: 300,
      card: "actions",
      render: (subscription) =>
        subscription.status === "CANCELED" ? null : (
          <HStack gap={1} hAlign="end">
            <Button
              label="Change plan"
              size={touch === "lg" ? "lg" : "sm"}
              variant="ghost"
              icon={<ArrowLeftRight aria-hidden="true" />}
              onClick={() => setDialog({ kind: "change", subscription })}
            />
            {subscription.cancel_at_period_end ? null : (
              <Button
                label="Cancel"
                size={touch === "lg" ? "lg" : "sm"}
                variant="ghost"
                icon={<CircleX aria-hidden="true" />}
                tooltip={`Cancel the subscription for ${subscription.tenant_name}`}
                onClick={() => setDialog({ kind: "cancel", subscription })}
              />
            )}
          </HStack>
        ),
    },
  ];

  const empty: ComponentProps<typeof EmptyBlock> = status
    ? {
        title: "No subscriptions have this status.",
        icon: <SearchX aria-hidden="true" />,
        action: (
          <Button label="Show all statuses" variant="secondary" onClick={() => setStatus("")} />
        ),
      }
    : {
        title: "No subscriptions yet.",
        icon: <CreditCard aria-hidden="true" />,
        action: (
          <Button
            label="View tenants"
            variant="secondary"
            icon={<Building2 aria-hidden="true" />}
            href="/tenants"
          />
        ),
      };

  return (
    <VStack gap={6}>
      <BillingTabs current="subscriptions" />
      <PageHeader
        title="Subscriptions"
        description="Commercial state only. Changes here do not charge a payment method."
      />
      <HStack gap={2} wrap="wrap" role="group" aria-label="Status">
        {STATUS_OPTIONS.map((option) => (
          <ToggleButton
            key={option.value}
            label={option.label}
            size={touch}
            icon={<option.icon aria-hidden="true" />}
            isPressed={status === option.value}
            onPressedChange={() => setStatus(option.value)}
          />
        ))}
      </HStack>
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
        empty={empty}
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
