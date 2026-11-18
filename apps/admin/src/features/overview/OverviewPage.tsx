import { useState } from "react";

import { Heading } from "@astryxdesign/core/Heading";
import { ProgressBar } from "@astryxdesign/core/ProgressBar";
import { SegmentedControl, SegmentedControlItem } from "@astryxdesign/core/SegmentedControl";
import { Skeleton } from "@astryxdesign/core/Skeleton";
import { VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";

import { DataTable } from "@/components/DataTable";
import { EmptyBlock, ErrorNotice } from "@/components/Feedback";
import { PageHeader } from "@/components/PageHeader";
import { SignupsChart } from "@/components/SignupsChart";
import { Stat } from "@/components/Stat";
import { useTouchSize } from "@/lib/breakpoint";
import { formatCount } from "@/lib/format";
import { formatMoney } from "@/lib/money";
import { useOverview } from "@/lib/queries";
import type { Overview } from "@/lib/types";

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

      <VStack gap={3} as="section" aria-labelledby="ai-heading">
        <Heading level={2} id="ai-heading">
          AI usage
        </Heading>
        <div className="stat-grid stat-grid-auto">
          <Stat label="Runs" value={formatCount(data.ai.runs)} />
          <Stat label="Tokens" value={formatCount(data.ai.tokens)} />
        </div>
        {data.ai.by_model.length === 0 ? (
          <EmptyBlock
            title="No model usage recorded."
            description="Counts are best effort and read zero when usage data is unavailable."
          />
        ) : (
          <DataTable
            label="AI usage by model"
            rows={data.ai.by_model}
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
                render: (row) => <Text>{row.model_id}</Text>,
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
        )}
      </VStack>
    </VStack>
  );
}
