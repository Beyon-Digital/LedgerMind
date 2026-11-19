import { useState } from "react";

import { Heading } from "@astryxdesign/core/Heading";
import { Link } from "@astryxdesign/core/Link";
import { ProgressBar } from "@astryxdesign/core/ProgressBar";
import { SegmentedControl, SegmentedControlItem } from "@astryxdesign/core/SegmentedControl";
import { Skeleton } from "@astryxdesign/core/Skeleton";
import { VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";

import { EvalUsageTable, UsageTable } from "@/components/AiUsageTables";
import { type Column, DataTable } from "@/components/DataTable";
import { EmptyBlock, ErrorNotice } from "@/components/Feedback";
import { PageHeader } from "@/components/PageHeader";
import { SignupsChart } from "@/components/SignupsChart";
import { Stat } from "@/components/Stat";
import { useTouchSize } from "@/lib/breakpoint";
import { formatCount } from "@/lib/format";
import { formatMoney } from "@/lib/money";
import { useOverview } from "@/lib/queries";
import type { Overview, OverviewAi, TenantUsageRank } from "@/lib/types";

const RANGES = [7, 30, 90] as const;

/** Status colours only: the accent is kept for actions, selection and focus. */
const STATUS_VARIANT = {
  Active: "success",
  Trialing: "neutral",
  "Past due": "warning",
  Canceled: "neutral",
} as const;

export function OverviewPage() {
  const touch = useTouchSize();
  const [days, setDays] = useState<number>(30);
  const query = useOverview(days);

  return (
    <VStack gap={8}>
      <PageHeader
        title="Overview"
        description="Platform-wide activity across all tenants."
        actionsPlacement="inline"
        actions={
          <SegmentedControl
            label="Date range"
            size={touch}
            value={String(days)}
            onChange={(v) => setDays(Number(v))}
          >
            {RANGES.map((range) => (
              <SegmentedControlItem key={range} value={String(range)} label={`${range} days`} />
            ))}
          </SegmentedControl>
        }
      />
      {query.isPending ? (
        <OverviewSkeleton />
      ) : query.isError ? (
        <ErrorNotice
          error={query.error}
          title="Could not load the overview"
          onRetry={() => void query.refetch()}
        />
      ) : (
        <OverviewBody data={query.data} />
      )}
    </VStack>
  );
}

/** Same frame, cells and sections as the loaded page, so nothing moves when data arrives. */
function OverviewSkeleton() {
  const hinted = new Set([3, 6]);
  return (
    <VStack gap={8} role="status" aria-label="Loading overview" aria-busy="true">
      <div className="stat-grid">
        {Array.from({ length: 8 }, (_, index) => (
          <VStack key={index} gap={1} className="stat">
            <Skeleton height="var(--spacing-5)" width="55%" index={index} />
            <Skeleton height="var(--stat-value-h)" width="35%" index={index} />
            {hinted.has(index) ? (
              <Skeleton height="var(--spacing-5)" width="45%" index={index} />
            ) : null}
          </VStack>
        ))}
      </div>
      <VStack gap={3}>
        <Skeleton height="var(--spacing-7)" width="40%" />
        <div className="stat-grid stat-grid-auto">
          {Array.from({ length: 2 }, (_, index) => (
            <VStack key={index} gap={1} className="stat">
              <Skeleton height="var(--spacing-5)" width="25%" index={index} />
              <Skeleton height="var(--stat-value-h)" width="45%" index={index} />
            </VStack>
          ))}
        </div>
      </VStack>
      <VStack gap={3}>
        <Skeleton height="var(--spacing-7)" width="25%" />
        <Skeleton height="var(--chart-h)" />
      </VStack>
    </VStack>
  );
}

function OverviewBody({ data }: { data: Overview }) {
  const subscriptionTotal =
    data.subscriptions.trialing +
    data.subscriptions.active +
    data.subscriptions.past_due +
    data.subscriptions.canceled;
  const range = `Last ${data.range_days} days`;

  return (
    <VStack gap={8}>
      <section aria-label="Key figures">
        <div className="stat-grid">
          <Stat label="Tenants" value={formatCount(data.tenants.total)} />
          <Stat label="Active tenants" value={formatCount(data.tenants.active)} />
          <Stat label="Suspended tenants" value={formatCount(data.tenants.suspended)} />
          <Stat label="New tenants" value={formatCount(data.tenants.new_in_range)} hint={range} />
          <Stat label="Users" value={formatCount(data.users.total)} />
          <Stat label="Active users" value={formatCount(data.users.active)} />
          <Stat label="New users" value={formatCount(data.users.new_in_range)} hint={range} />
          <Stat label="Active subscriptions" value={formatCount(data.subscriptions.active)} />
        </div>
      </section>

      <VStack gap={3} as="section" aria-labelledby="mrr-heading">
        <Heading level={2} id="mrr-heading">
          Monthly recurring revenue
        </Heading>
        {data.mrr.length === 0 ? (
          <EmptyBlock
            title="No recurring revenue yet."
            description="Active and past-due subscriptions appear here."
          />
        ) : (
          <div className="stat-grid stat-grid-auto">
            {data.mrr.map((entry) => (
              <Stat
                key={entry.currency}
                label={entry.currency}
                value={formatMoney(entry.amount, entry.currency)}
              />
            ))}
          </div>
        )}
        <Text type="supporting">
          Active and past-due subscriptions, yearly prices divided by 12.
        </Text>
      </VStack>

      <VStack gap={3} as="section" aria-labelledby="signups-heading">
        <Heading level={2} id="signups-heading">
          Signups
        </Heading>
        {data.series.tenant_signups.length === 0 && data.series.user_signups.length === 0 ? (
          <EmptyBlock title="No signups in this range." />
        ) : (
          <SignupsChart tenants={data.series.tenant_signups} users={data.series.user_signups} />
        )}
      </VStack>

      <VStack gap={3} as="section" aria-labelledby="subs-heading">
        <Heading level={2} id="subs-heading">
          Subscription status
        </Heading>
        <VStack gap={3} className="narrow">
          {(
            [
              ["Active", data.subscriptions.active],
              ["Trialing", data.subscriptions.trialing],
              ["Past due", data.subscriptions.past_due],
              ["Canceled", data.subscriptions.canceled],
            ] as const
          ).map(([label, count]) => (
            <ProgressBar
              key={label}
              label={label}
              value={count}
              max={Math.max(1, subscriptionTotal)}
              hasValueLabel
              formatValueLabel={() => formatCount(count)}
              variant={STATUS_VARIANT[label]}
            />
          ))}
        </VStack>
      </VStack>

      <AiUsageSection ai={data.ai} />
    </VStack>
  );
}

function workspaces(count: number): string {
  return `${formatCount(count)} ${count === 1 ? "workspace" : "workspaces"}`;
}

/** Shown only when some workspaces were left out of the figures, and says which. */
function coverageNote(ai: OverviewAi): string | null {
  const parts: string[] = [];
  if (ai.capped) {
    parts.push(
      `AI figures cover only the ${formatCount(ai.sampled_tenants)} newest active workspaces; older ones are not counted.`,
    );
  }
  if (ai.skipped_tenants > 0) {
    parts.push(
      `${workspaces(ai.skipped_tenants)} could not be read in time and ${ai.skipped_tenants === 1 ? "is" : "are"} not counted.`,
    );
  }
  return parts.length > 0 ? parts.join(" ") : null;
}

const TOP_WORKSPACES = "Top workspaces among sampled workspaces";

const rankColumns: Column<TenantUsageRank>[] = [
  {
    key: "name",
    header: "Workspace",
    card: "title",
    render: (rank) => (
      <Link href={`/tenants/${encodeURIComponent(rank.tenant_id)}`} color="accent">
        {rank.name}
      </Link>
    ),
    cardRender: (rank) => <Text weight="medium">{rank.name}</Text>,
  },
  {
    key: "runs",
    header: "Runs",
    align: "end",
    render: (rank) => <Text hasTabularNumbers>{formatCount(rank.runs)}</Text>,
  },
  {
    key: "tokens",
    header: "Tokens",
    align: "end",
    render: (rank) => <Text hasTabularNumbers>{formatCount(rank.tokens)}</Text>,
  },
  {
    key: "eval_runs",
    header: "Eval runs",
    align: "end",
    render: (rank) => <Text hasTabularNumbers>{formatCount(rank.eval_runs)}</Text>,
  },
  {
    key: "eval_tokens",
    header: "Eval tokens",
    align: "end",
    render: (rank) => <Text hasTabularNumbers>{formatCount(rank.eval_tokens)}</Text>,
  },
];

/** Older servers send only `by_model`; the per-provider split replaces it when present. */
function ModelUsage({ ai }: { ai: OverviewAi }) {
  if (ai.by_provider_model) {
    return (
      <UsageTable
        label="AI usage by model"
        rows={ai.by_provider_model}
        empty="No model usage recorded."
      />
    );
  }
  return (
    <DataTable
      label="AI usage by model"
      rows={ai.by_model}
      getRowId={(row) => row.model_id}
      isPending={false}
      error={null}
      onRetry={() => undefined}
      empty={{ title: "No model usage recorded." }}
      columns={[
        {
          key: "model_id",
          header: "Model",
          card: "title",
          render: (row) => <Text wordBreak="break-all">{row.model_id}</Text>,
        },
        {
          key: "runs",
          header: "Runs",
          align: "end",
          render: (row) => <Text hasTabularNumbers>{formatCount(row.runs)}</Text>,
        },
        {
          key: "tokens",
          header: "Tokens",
          align: "end",
          render: (row) => <Text hasTabularNumbers>{formatCount(row.tokens)}</Text>,
        },
      ]}
    />
  );
}

function AiUsageSection({ ai }: { ai: OverviewAi }) {
  const note = coverageNote(ai);
  return (
    <VStack gap={6} as="section" aria-labelledby="ai-heading">
      <VStack gap={3}>
        <Heading level={2} id="ai-heading">
          AI usage
        </Heading>
        {/* Token totals run long, so on a phone each figure takes the full width. */}
        <div className="stat-grid stat-grid-auto">
          <Stat label="Runs" value={formatCount(ai.runs)} />
          <Stat label="Tokens" value={formatCount(ai.tokens)} />
          {ai.eval ? (
            <>
              <Stat label="Eval runs" value={formatCount(ai.eval.runs)} />
              <Stat label="Eval tokens" value={formatCount(ai.eval.tokens)} />
            </>
          ) : null}
        </div>
        {note ? <Text type="supporting">{note}</Text> : null}
      </VStack>

      <VStack gap={3}>
        <Heading level={3}>By model</Heading>
        <ModelUsage ai={ai} />
      </VStack>

      {ai.eval ? (
        <VStack gap={3}>
          <Heading level={3}>Eval runs</Heading>
          <EvalUsageTable
            label="Eval runs"
            rows={ai.eval.by_provider_model}
            empty="No eval runs in this period."
          />
        </VStack>
      ) : null}

      {ai.by_tenant ? (
        <VStack gap={3}>
          <Heading level={3}>{TOP_WORKSPACES}</Heading>
          <Text type="supporting">
            {`Ranked by chat and eval tokens among sampled workspaces, the ${formatCount(ai.sampled_tenants)} newest active ${ai.sampled_tenants === 1 ? "one" : "ones"}.`}
          </Text>
          <DataTable
            label={TOP_WORKSPACES}
            rows={ai.by_tenant}
            getRowId={(rank) => rank.tenant_id}
            getRowHref={(rank) => `/tenants/${encodeURIComponent(rank.tenant_id)}`}
            isPending={false}
            error={null}
            onRetry={() => undefined}
            empty={{ title: "No sampled workspace ran AI in this period." }}
            columns={rankColumns}
          />
        </VStack>
      ) : null}
    </VStack>
  );
}
