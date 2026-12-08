import { type ReactNode, useState } from "react";

import { Button } from "@astryxdesign/core/Button";
import { Icon } from "@astryxdesign/core/Icon";
import { Link } from "@astryxdesign/core/Link";
import { MetadataList, MetadataListItem } from "@astryxdesign/core/MetadataList";
import { SegmentedControl, SegmentedControlItem } from "@astryxdesign/core/SegmentedControl";
import { Skeleton } from "@astryxdesign/core/Skeleton";
import { HStack, VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";
import {
  Activity,
  ArrowLeftRight,
  Bot,
  CalendarClock,
  CalendarDays,
  CalendarRange,
  CircleDollarSign,
  CirclePause,
  CirclePlay,
  CircleX,
  CreditCard,
  FlaskConical,
  Hash,
  Hourglass,
  Landmark,
  Layers,
  Loader,
  type LucideIcon,
  MessageSquare,
  Reply,
  Sparkles,
  Table2,
  Type,
  Unplug,
  Users,
} from "lucide-react";

import { ActionDialog } from "@/components/ActionDialog";
import { EvalUsageTable, UsageTable, usageRowId } from "@/components/AiUsageTables";
import { BarList } from "@/components/BarList";
import { DataTable } from "@/components/DataTable";
import { EmptyBlock, ErrorNotice, PanelSkeleton } from "@/components/Feedback";
import { PageHeader } from "@/components/PageHeader";
import { Stat } from "@/components/Stat";
import { StatusBadge } from "@/components/StatusBadge";
import { NameCell, SectionTitle } from "@/components/Visual";
import { useTouchSize } from "@/lib/breakpoint";
import { formatCount, formatDate, formatDateTime, intervalLabel, sentenceCase } from "@/lib/format";
import { formatMoney } from "@/lib/money";
import { useTenant, useTenantAiUsage, useTenantStatusChange } from "@/lib/queries";
import type {
  SubscriptionDetail,
  TenantAiUsage,
  TenantDetail,
  UsageRow,
  WorkspaceUnavailableReason,
} from "@/lib/types";
import {
  AssignPlanDialog,
  CancelSubscriptionDialog,
} from "@/features/subscriptions/SubscriptionDialogs";
import { RoleBadge } from "@/features/users/RoleBadge";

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
              icon={<CirclePlay aria-hidden="true" />}
              onClick={() => setDialog("reactivate")}
            />
          ) : (
            <Button
              label="Suspend tenant"
              variant="secondary"
              size={touch}
              icon={<CirclePause aria-hidden="true" />}
              onClick={() => setDialog("suspend")}
            />
          )
        }
      />

      <MetadataList label={{ position: "top" }} columns={columns} aria-label="Tenant details">
        <MetadataListItem label="Status" icon={<Icon icon={Activity} size="sm" />}>
          {<StatusBadge status={tenant.status} />}
        </MetadataListItem>
        <MetadataListItem label="Legal entity" icon={<Icon icon={Landmark} size="sm" />}>
          {sentenceCase(tenant.entity_status)}
        </MetadataListItem>
        <MetadataListItem label="Members" icon={<Icon icon={Users} size="sm" />}>
          {String(tenant.member_count)}
        </MetadataListItem>
        <MetadataListItem label="Created" icon={<Icon icon={CalendarDays} size="sm" />}>
          {formatDateTime(tenant.created_at)}
        </MetadataListItem>
        <MetadataListItem label="Tenant ID" icon={<Icon icon={Hash} size="sm" />}>
          {<Text type="code">{tenant.id}</Text>}
        </MetadataListItem>
      </MetadataList>

      <VStack gap={3} as="section" aria-labelledby="tenant-sub-heading">
        <HStack gap={3} hAlign="between" vAlign="center" wrap="wrap">
          <SectionTitle icon={CreditCard} id="tenant-sub-heading">
            Subscription
          </SectionTitle>
          <HStack gap={2}>
            <Button
              label={subscription ? "Change plan" : "Assign plan"}
              size={touch}
              variant="secondary"
              icon={
                subscription ? <ArrowLeftRight aria-hidden="true" /> : <Layers aria-hidden="true" />
              }
              onClick={() => setDialog("assign")}
            />
            {hasLiveSubscription && !subscription?.cancel_at_period_end ? (
              <Button
                label="Cancel subscription"
                variant="secondary"
                icon={<CircleX aria-hidden="true" />}
                onClick={() => setDialog("cancel")}
              />
            ) : null}
          </HStack>
        </HStack>
        {subscription ? (
          <SubscriptionSummary subscription={subscription} />
        ) : (
          <EmptyBlock
            title="This tenant has no subscription."
            icon={<CreditCard aria-hidden="true" />}
          />
        )}
      </VStack>

      <VStack gap={3} as="section" aria-labelledby="tenant-members-heading">
        <SectionTitle icon={Users} id="tenant-members-heading">
          Members
        </SectionTitle>
        {tenant.members.length === 0 ? (
          <EmptyBlock title="This tenant has no members." icon={<Users aria-hidden="true" />} />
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
                  <NameCell name={member.email}>
                    <Link href={`/users/${encodeURIComponent(member.user_id)}`} color="accent">
                      {member.email}
                    </Link>
                  </NameCell>
                ),
                cardRender: (member) => (
                  <NameCell name={member.email}>
                    <Text weight="medium" wordBreak="break-all">
                      {member.email}
                    </Text>
                  </NameCell>
                ),
              },
              {
                key: "role",
                header: "Role",
                render: (member) => <RoleBadge role={member.role} />,
              },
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

      <TenantAiUsageSection id={tenant.id} />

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

const AI_RANGES = [7, 30, 90] as const;

const UNAVAILABLE_ICONS: Record<WorkspaceUnavailableReason, LucideIcon> = {
  workspace_provisioning: Loader,
  workspace_failed: CircleX,
  workspace_unavailable: Unplug,
};

const UNAVAILABLE_WORDS: Record<WorkspaceUnavailableReason, string> = {
  workspace_provisioning: "This workspace is still being set up, so its AI usage cannot be read.",
  workspace_failed: "This workspace failed to set up, so its AI usage cannot be read.",
  workspace_unavailable: "This workspace's database cannot be reached, so its AI usage is unknown.",
};

function TenantAiUsageSection({ id }: { id: string }) {
  const touch = useTouchSize();
  const [days, setDays] = useState<number>(30);
  const query = useTenantAiUsage(id, days);

  return (
    <VStack gap={3} as="section" aria-labelledby="tenant-ai-heading">
      <HStack gap={3} hAlign="between" vAlign="center" wrap="wrap">
        <SectionTitle icon={Sparkles} id="tenant-ai-heading">
          AI usage
        </SectionTitle>
        <SegmentedControl
          label="AI usage range"
          size={touch}
          value={String(days)}
          onChange={(value) => setDays(Number(value))}
        >
          {AI_RANGES.map((range) => (
            <SegmentedControlItem key={range} value={String(range)} label={`${range} days`} />
          ))}
        </SegmentedControl>
      </HStack>
      {query.isPending ? (
        <TenantAiUsageSkeleton />
      ) : query.isError ? (
        <ErrorNotice
          error={query.error}
          title="Could not load AI usage"
          onRetry={() => void query.refetch()}
        />
      ) : (
        <TenantAiUsageBody
          usage={query.data}
          onShowLongest={days === 90 ? undefined : () => setDays(90)}
        />
      )}
    </VStack>
  );
}

/** The loaded layout's stat tiles and table rows, so nothing moves when data arrives. */
function TenantAiUsageSkeleton() {
  return (
    <VStack gap={6} role="status" aria-label="Loading AI usage" aria-busy="true">
      <div className="stat-grid stat-grid-auto">
        {Array.from({ length: 4 }, (_, index) => (
          <VStack key={index} gap={1} className="stat">
            <Skeleton height="var(--spacing-8)" width="var(--spacing-8)" index={index} />
            <Skeleton height="var(--spacing-5)" width="55%" index={index} />
            <Skeleton height="var(--stat-value-h)" width="35%" index={index} />
          </VStack>
        ))}
      </div>
      <PanelSkeleton lines={4} />
    </VStack>
  );
}

function TenantAiUsageBody({
  usage,
  onShowLongest,
}: {
  usage: TenantAiUsage;
  onShowLongest?: () => void;
}) {
  if (!usage.available) {
    const reason = usage.unavailable_reason ?? "workspace_unavailable";
    const ReasonIcon = UNAVAILABLE_ICONS[reason] ?? Unplug;
    return (
      <EmptyBlock
        title={UNAVAILABLE_WORDS[reason] ?? UNAVAILABLE_WORDS.workspace_unavailable}
        icon={<ReasonIcon aria-hidden="true" />}
      />
    );
  }
  if (usage.runs === 0 && usage.eval.runs === 0) {
    return (
      <EmptyBlock
        title="No AI runs in this period."
        icon={<Sparkles aria-hidden="true" />}
        action={
          onShowLongest ? (
            <Button label="Show 90 days" variant="secondary" onClick={onShowLongest} />
          ) : undefined
        }
      />
    );
  }
  const range = `Last ${usage.range_days} days`;
  return (
    <VStack gap={6}>
      {/* Token totals run long, so on a phone each figure takes the full width. */}
      <div className="stat-grid stat-grid-auto">
        <Stat label="Runs" icon={Activity} value={formatCount(usage.runs)} hint={range} />
        <Stat label="Tokens" icon={Type} value={formatCount(usage.tokens)} />
        <Stat label="Prompt tokens" icon={MessageSquare} value={formatCount(usage.prompt_tokens)} />
        <Stat label="Completion tokens" icon={Reply} value={formatCount(usage.completion_tokens)} />
      </div>
      <ModelBreakdown
        id="tenant-ai-models-heading"
        title="By provider and model"
        icon={Bot}
        barsLabel="AI tokens by model"
        rows={usage.by_provider_model}
        empty="No chat runs in this period."
        table={
          <UsageTable
            label="AI usage by provider and model"
            rows={usage.by_provider_model}
            empty="No chat runs in this period."
          />
        }
      />
      <ModelBreakdown
        id="tenant-ai-evals-heading"
        title="Eval runs"
        icon={FlaskConical}
        barsLabel="Eval tokens by model"
        rows={usage.eval.by_provider_model}
        empty="No eval runs in this period."
        table={
          <EvalUsageTable
            label="Eval runs"
            rows={usage.eval.by_provider_model}
            empty="No eval runs in this period."
          />
        }
      >
        <div className="stat-grid stat-grid-auto">
          <Stat label="Eval runs" icon={FlaskConical} value={formatCount(usage.eval.runs)} />
          <Stat label="Eval tokens" icon={Type} value={formatCount(usage.eval.tokens)} />
        </div>
      </ModelBreakdown>
    </VStack>
  );
}

/** Tokens per model as ranked bars, with every column one press away in the table. */
function ModelBreakdown({
  id,
  title,
  icon,
  barsLabel,
  rows,
  empty,
  table,
  children,
}: {
  id: string;
  title: string;
  icon: LucideIcon;
  barsLabel: string;
  rows: Pick<UsageRow, "provider_id" | "model_id" | "runs" | "tokens">[];
  empty: string;
  table: ReactNode;
  children?: ReactNode;
}) {
  const touch = useTouchSize();
  const [showTable, setShowTable] = useState(false);
  const EmptyIcon = icon;
  const ranked = [...rows].sort((a, b) => b.tokens - a.tokens);
  // The provider is only part of the name when the model id alone would not tell rows apart.
  const shared = (model: string) => rows.filter((row) => row.model_id === model).length > 1;

  return (
    <VStack gap={3} as="section" aria-labelledby={id}>
      <SectionTitle icon={icon} level={3} id={id}>
        {title}
      </SectionTitle>
      {children}
      {rows.length === 0 ? (
        <EmptyBlock title={empty} icon={<EmptyIcon aria-hidden="true" />} />
      ) : (
        <>
          <div className="usage-panel">
            <BarList
              label={barsLabel}
              items={ranked.map((row) => ({
                key: usageRowId(row),
                name: shared(row.model_id) ? `${row.model_id} · ${row.provider_id}` : row.model_id,
                icon: Bot,
                value: row.tokens,
                display: `${formatCount(row.tokens)} tokens`,
                note: `${formatCount(row.runs)} ${row.runs === 1 ? "run" : "runs"}`,
              }))}
            />
          </div>
          <div>
            <Button
              label={showTable ? "Hide table" : "Show table"}
              variant="ghost"
              size={touch}
              icon={<Table2 aria-hidden="true" />}
              aria-expanded={showTable}
              onClick={() => setShowTable((open) => !open)}
            />
          </div>
          {showTable ? table : null}
        </>
      )}
    </VStack>
  );
}

export function SubscriptionSummary({ subscription }: { subscription: SubscriptionDetail }) {
  const columns = useTouchSize() === "lg" ? "single" : "multi";
  return (
    <MetadataList label={{ position: "top" }} columns={columns} aria-label="Subscription details">
      <MetadataListItem label="Plan" icon={<Icon icon={Layers} size="sm" />}>
        {`${subscription.plan_name} (${subscription.plan_code})`}
      </MetadataListItem>
      <MetadataListItem label="Status" icon={<Icon icon={Activity} size="sm" />}>
        {
          <HStack gap={2} vAlign="center">
            <StatusBadge status={subscription.status} />
            {subscription.cancel_at_period_end ? (
              <Text type="supporting">Cancels at period end</Text>
            ) : null}
          </HStack>
        }
      </MetadataListItem>
      <MetadataListItem label="Price" icon={<Icon icon={CircleDollarSign} size="sm" />}>
        {`${formatMoney(subscription.amount, subscription.currency)} per ${intervalLabel(subscription.interval)}`}
      </MetadataListItem>
      <MetadataListItem
        label="Current period"
        icon={
          <Icon icon={subscription.interval === "YEAR" ? CalendarRange : CalendarDays} size="sm" />
        }
      >
        {`${formatDate(subscription.current_period_start)} to ${formatDate(subscription.current_period_end)}`}
      </MetadataListItem>
      {subscription.trial_ends_at ? (
        <MetadataListItem label="Trial ends" icon={<Icon icon={Hourglass} size="sm" />}>
          {formatDate(subscription.trial_ends_at)}
        </MetadataListItem>
      ) : null}
      {subscription.canceled_at ? (
        <MetadataListItem label="Canceled" icon={<Icon icon={CalendarClock} size="sm" />}>
          {formatDate(subscription.canceled_at)}
        </MetadataListItem>
      ) : null}
    </MetadataList>
  );
}
