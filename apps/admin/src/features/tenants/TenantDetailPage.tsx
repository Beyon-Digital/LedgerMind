import { useState } from "react";

import { Button } from "@astryxdesign/core/Button";
import { Heading } from "@astryxdesign/core/Heading";
import { Link } from "@astryxdesign/core/Link";
import { MetadataList, MetadataListItem } from "@astryxdesign/core/MetadataList";
import { HStack, VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";

import { ActionDialog } from "@/components/ActionDialog";
import { DataTable } from "@/components/DataTable";
import { EmptyBlock, ErrorNotice, PanelSkeleton } from "@/components/Feedback";
import { PageHeader } from "@/components/PageHeader";
import { StatusBadge } from "@/components/StatusBadge";
import { useTouchSize } from "@/lib/breakpoint";
import { formatDate, formatDateTime, intervalLabel, sentenceCase } from "@/lib/format";
import { formatMoney } from "@/lib/money";
import { useTenant, useTenantStatusChange } from "@/lib/queries";
import type { SubscriptionDetail, TenantDetail } from "@/lib/types";
import {
  AssignPlanDialog,
  CancelSubscriptionDialog,
} from "@/features/subscriptions/SubscriptionDialogs";

type Dialogs = "suspend" | "reactivate" | "assign" | "cancel" | null;

export function TenantDetailPage({ id }: { id: string }) {
  const query = useTenant(id);

  return (
    <VStack gap={6}>
      {query.isPending ? (
        <div role="status" aria-label="Loading tenant" aria-busy="true">
          <PageHeader title="Tenant" back={{ href: "/tenants", label: "Tenants" }} />
          <PanelSkeleton lines={5} />
        </div>
      ) : query.isError ? (
        <>
          <PageHeader title="Tenant" back={{ href: "/tenants", label: "Tenants" }} />
          <ErrorNotice
            error={query.error}
            title="Could not load this tenant"
            onRetry={() => void query.refetch()}
          />
        </>
      ) : (
        <TenantDetailBody tenant={query.data} />
      )}
    </VStack>
  );
}

function TenantDetailBody({ tenant }: { tenant: TenantDetail }) {
  const touch = useTouchSize();
  const columns = touch === "lg" ? "single" : "multi";
  const [dialog, setDialog] = useState<Dialogs>(null);
  const statusChange = useTenantStatusChange(tenant.id);
  const suspended = tenant.status === "SUSPENDED";
  const closeDialog = () => {
    statusChange.reset();
    setDialog(null);
  };
  const subscription = tenant.subscription;
  const hasLiveSubscription = Boolean(subscription && subscription.status !== "CANCELED");

  return (
    <VStack gap={8}>
      <PageHeader
        title={tenant.name}
        description={`${tenant.tier} tier in ${tenant.region}`}
        back={{ href: "/tenants", label: "Tenants" }}
        actions={
          suspended ? (
            <Button
              label="Reactivate tenant"
              variant="primary"
              size={touch}
              onClick={() => setDialog("reactivate")}
            />
          ) : (
            <Button
              label="Suspend tenant"
              variant="secondary"
              size={touch}
              onClick={() => setDialog("suspend")}
            />
          )
        }
      />

      <MetadataList label={{ position: "top" }} columns={columns} aria-label="Tenant details">
        <MetadataListItem label="Status">{<StatusBadge status={tenant.status} />}</MetadataListItem>
        <MetadataListItem label="Legal entity">
          {sentenceCase(tenant.entity_status)}
        </MetadataListItem>
        <MetadataListItem label="Members">{String(tenant.member_count)}</MetadataListItem>
        <MetadataListItem label="Created">{formatDateTime(tenant.created_at)}</MetadataListItem>
        <MetadataListItem label="Tenant ID">
          {<Text type="code">{tenant.id}</Text>}
        </MetadataListItem>
      </MetadataList>

      <VStack gap={3} as="section" aria-labelledby="tenant-sub-heading">
        <HStack gap={3} hAlign="between" vAlign="center" wrap="wrap">
          <Heading level={2} id="tenant-sub-heading">
            Subscription
          </Heading>
          <HStack gap={2}>
            <Button
              label={subscription ? "Change plan" : "Assign plan"}
              size={touch}
              variant="secondary"
              onClick={() => setDialog("assign")}
            />
            {hasLiveSubscription && !subscription?.cancel_at_period_end ? (
              <Button
                label="Cancel subscription"
                variant="secondary"
                onClick={() => setDialog("cancel")}
              />
            ) : null}
          </HStack>
        </HStack>
        {subscription ? (
          <SubscriptionSummary subscription={subscription} />
        ) : (
          <EmptyBlock title="This tenant has no subscription." />
        )}
      </VStack>

      <VStack gap={3} as="section" aria-labelledby="tenant-members-heading">
        <Heading level={2} id="tenant-members-heading">
          Members
        </Heading>
        {tenant.members.length === 0 ? (
          <EmptyBlock title="This tenant has no members." />
        ) : (
          <DataTable
            label="Tenant members"
            rows={tenant.members}
            getRowId={(member) => member.user_id}
            getRowHref={(member) => `/users/${encodeURIComponent(member.user_id)}`}
            isPending={false}
            error={null}
            onRetry={() => undefined}
            empty={{ title: "This tenant has no members." }}
            columns={[
              {
                key: "email",
                header: "Email",
                card: "title",
                render: (member) => (
                  <Link href={`/users/${encodeURIComponent(member.user_id)}`} color="accent">
                    {member.email}
                  </Link>
                ),
                cardRender: (member) => (
                  <Text weight="medium" wordBreak="break-all">
                    {member.email}
                  </Text>
                ),
              },
              { key: "role", header: "Role", render: (member) => <Text>{member.role}</Text> },
              {
                key: "granted_scopes",
                header: "Scopes",
                render: (member) => (
                  <Text type="supporting">
                    {member.granted_scopes.length > 0
                      ? member.granted_scopes.join(", ")
                      : "Role defaults"}
                  </Text>
                ),
              },
            ]}
          />
        )}
      </VStack>

      {dialog === "suspend" || dialog === "reactivate" ? (
        <ActionDialog
          title={dialog === "suspend" ? "Suspend tenant" : "Reactivate tenant"}
          description={
            dialog === "suspend"
              ? `Members of ${tenant.name} lose access until the tenant is reactivated.`
              : `Members of ${tenant.name} regain access.`
          }
          confirmLabel={dialog === "suspend" ? "Suspend tenant" : "Reactivate tenant"}
          destructive={dialog === "suspend"}
          requireReason
          isPending={statusChange.isPending}
          error={statusChange.error}
          onClose={closeDialog}
          onConfirm={(reason) =>
            statusChange.mutate({ action: dialog, reason }, { onSuccess: closeDialog })
          }
        />
      ) : null}
      {dialog === "assign" ? (
        <AssignPlanDialog
          tenantId={tenant.id}
          tenantName={tenant.name}
          current={subscription}
          onClose={() => setDialog(null)}
        />
      ) : null}
      {dialog === "cancel" ? (
        <CancelSubscriptionDialog
          tenantId={tenant.id}
          tenantName={tenant.name}
          onClose={() => setDialog(null)}
        />
      ) : null}
    </VStack>
  );
}

export function SubscriptionSummary({ subscription }: { subscription: SubscriptionDetail }) {
  const columns = useTouchSize() === "lg" ? "single" : "multi";
  return (
    <MetadataList label={{ position: "top" }} columns={columns} aria-label="Subscription details">
      <MetadataListItem label="Plan">{`${subscription.plan_name} (${subscription.plan_code})`}</MetadataListItem>
      <MetadataListItem label="Status">
        {
          <HStack gap={2} vAlign="center">
            <StatusBadge status={subscription.status} />
            {subscription.cancel_at_period_end ? (
              <Text type="supporting">Cancels at period end</Text>
            ) : null}
          </HStack>
        }
      </MetadataListItem>
      <MetadataListItem label="Price">{`${formatMoney(subscription.amount, subscription.currency)} per ${intervalLabel(subscription.interval)}`}</MetadataListItem>
      <MetadataListItem label="Current period">{`${formatDate(subscription.current_period_start)} to ${formatDate(subscription.current_period_end)}`}</MetadataListItem>
      {subscription.trial_ends_at ? (
        <MetadataListItem label="Trial ends">
          {formatDate(subscription.trial_ends_at)}
        </MetadataListItem>
      ) : null}
      {subscription.canceled_at ? (
        <MetadataListItem label="Canceled">{formatDate(subscription.canceled_at)}</MetadataListItem>
      ) : null}
    </MetadataList>
  );
}
