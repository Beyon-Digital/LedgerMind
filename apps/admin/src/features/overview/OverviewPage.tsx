import { type ReactNode, useState } from "react";

import { Button } from "@astryxdesign/core/Button";
import { Link } from "@astryxdesign/core/Link";
import { SegmentedControl, SegmentedControlItem } from "@astryxdesign/core/SegmentedControl";
import { Skeleton } from "@astryxdesign/core/Skeleton";
import { VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";
import {
  Activity,
  Banknote,
  Bot,
  Building2,
  CircleAlert,
  CircleCheck,
  CircleMinus,
  CirclePause,
  Clock,
  CreditCard,
  DollarSign,
  Euro,
  FlaskConical,
  IndianRupee,
  JapaneseYen,
  type LucideIcon,
  PoundSterling,
  Repeat,
  Sparkles,
  SquarePlus,
  Table2,
  TestTubes,
  Type,
  UserCheck,
  UserPlus,
  Users,
  Wallet,
} from "lucide-react";

import { EvalUsageTable, UsageTable, usageRowId } from "@/components/AiUsageTables";
import { type BarItem, BarList } from "@/components/BarList";
import { type Column, DataTable } from "@/components/DataTable";
import { EmptyBlock, ErrorNotice } from "@/components/Feedback";
import { PageHeader } from "@/components/PageHeader";
import { SignupsChart } from "@/components/SignupsChart";
import { Stat } from "@/components/Stat";
import { NameCell, SectionTitle } from "@/components/Visual";
import { percent } from "@/features/usage/usage-summary";
import { useTouchSize } from "@/lib/breakpoint";
import { formatCount } from "@/lib/format";
import { formatMoney } from "@/lib/money";
import { useOverview } from "@/lib/queries";
import type { EvalUsageRow, Overview, OverviewAi, TenantUsageRank, UsageRow } from "@/lib/types";

const RANGES = [7, 30, 90] as const;

const MAX_RANGE = RANGES[RANGES.length - 1] as number;
/** Bars past this many are folded into one; the table still lists every row. */
const SHOWN = 8;

const CURRENCY_ICONS: Record<string, LucideIcon> = {
  EUR: Euro,
  GBP: PoundSterling,
  INR: IndianRupee,
  JPY: JapaneseYen,
  USD: DollarSign,
};

export function OverviewPage() {
  const touch = useTouchSize();
  const [days, setDays] = useState<number>(30);
  const query = useOverview(days);

  return (
    <VStack gap={8}>
      <PageHeader
        title="Overview"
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
        <OverviewBody
          data={query.data}
          widen={
            days < MAX_RANGE ? (
              <Button
                label={`Show ${MAX_RANGE} days`}
                variant="secondary"
                size={touch}
                onClick={() => setDays(MAX_RANGE)}
              />
            ) : undefined
          }
        />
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
            <Skeleton height="var(--spacing-8)" width="var(--spacing-8)" index={index} />
            <Skeleton height="var(--spacing-5)" width="55%" index={index} />
            <Skeleton height="var(--stat-value-h)" width="35%" index={index} />
            {hinted.has(index) ? (
              <Skeleton height="var(--spacing-5)" width="45%" index={index} />
            ) : null}
          </VStack>
        ))}
      </div>
      <VStack gap={3}>
        <Skeleton height="var(--spacing-8)" width="40%" />
        <div className="stat-grid stat-grid-auto">
          {Array.from({ length: 2 }, (_, index) => (
            <VStack key={index} gap={1} className="stat">
              <Skeleton height="var(--spacing-8)" width="var(--spacing-8)" index={index} />
              <Skeleton height="var(--spacing-5)" width="25%" index={index} />
              <Skeleton height="var(--stat-value-h)" width="45%" index={index} />
            </VStack>
          ))}
        </div>
      </VStack>
      <div className="card-grid">
        {Array.from({ length: 2 }, (_, index) => (
          <VStack key={index} gap={3} className="usage-panel">
            <Skeleton height="var(--spacing-8)" width="50%" index={index} />
            <Skeleton height="var(--chart-h)" index={index} />
          </VStack>
        ))}
      </div>
    </VStack>
  );
}

function OverviewBody({ data, widen }: { data: Overview; widen: ReactNode }) {
  const range = `Last ${data.range_days} days`;

  return (
    <VStack gap={8}>
      <section aria-label="Key figures">
        <div className="stat-grid">
          <Stat icon={Building2} label="Tenants" value={formatCount(data.tenants.total)} />
          <Stat
            icon={CircleCheck}
            label="Active tenants"
            value={formatCount(data.tenants.active)}
          />
          <Stat
            icon={CirclePause}
            label="Suspended tenants"
            value={formatCount(data.tenants.suspended)}
          />
          <Stat
            icon={SquarePlus}
            label="New tenants"
            value={formatCount(data.tenants.new_in_range)}
            hint={range}
          />
          <Stat icon={Users} label="Users" value={formatCount(data.users.total)} />
          <Stat icon={UserCheck} label="Active users" value={formatCount(data.users.active)} />
          <Stat
            icon={UserPlus}
            label="New users"
            value={formatCount(data.users.new_in_range)}
            hint={range}
          />
          <Stat
            icon={CreditCard}
            label="Active subscriptions"
            value={formatCount(data.subscriptions.active)}
          />
        </div>
      </section>

      <VStack gap={3} as="section" aria-labelledby="mrr-heading">
        <SectionTitle icon={Repeat} id="mrr-heading">
          Monthly recurring revenue
        </SectionTitle>
        {data.mrr.length === 0 ? (
          <EmptyBlock
            title="No recurring revenue yet."
            icon={<Wallet aria-hidden="true" />}
            action={<Button label="View subscriptions" variant="secondary" href="/subscriptions" />}
          />
        ) : (
          <div className="stat-grid stat-grid-auto">
            {data.mrr.map((entry) => (
              <Stat
                key={entry.currency}
                icon={CURRENCY_ICONS[entry.currency] ?? Banknote}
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

      <div className="card-grid">
        <section className="usage-panel" aria-labelledby="signups-heading">
          <SectionTitle icon={UserPlus} id="signups-heading">
            Signups
          </SectionTitle>
          {data.series.tenant_signups.length === 0 && data.series.user_signups.length === 0 ? (
            <EmptyBlock
              title="No signups in this range."
              icon={<UserPlus aria-hidden="true" />}
              action={widen}
            />
          ) : (
            <SignupsChart tenants={data.series.tenant_signups} users={data.series.user_signups} />
          )}
        </section>

        <section className="usage-panel" aria-labelledby="subs-heading">
          <SectionTitle icon={CreditCard} id="subs-heading">
            Subscription status
          </SectionTitle>
          <BarList label="Subscription status" items={statusBars(data.subscriptions)} />
        </section>
      </div>

      <AiUsageSection ai={data.ai} widen={widen} />
    </VStack>
  );
}

/** One bar per status, in lifecycle order, with its share of all subscriptions. */
function statusBars(counts: Overview["subscriptions"]): BarItem[] {
  const statuses = [
    ["Active", CircleCheck, counts.active],
    ["Trialing", Clock, counts.trialing],
    ["Past due", CircleAlert, counts.past_due],
    ["Canceled", CircleMinus, counts.canceled],
  ] as const;
  const whole = BigInt(statuses.reduce((sum, [, , count]) => sum + count, 0));
  return statuses.map(([name, icon, count]) => ({
    key: name,
    name,
    icon,
    value: count,
    display: formatCount(count),
    note: percent(BigInt(count), whole),
  }));
}

interface ModelTokens {
  key: string;
  name: string;
  runs: number;
  tokens: number;
}

const runsLabel = (runs: number) => `${formatCount(runs)} ${runs === 1 ? "run" : "runs"}`;

/** Models ranked by tokens, the long tail folded into one bar. */
function tokenBars(rows: ModelTokens[], icon: LucideIcon): BarItem[] {
  const bar = ({ key, name, runs, tokens }: ModelTokens): BarItem => ({
    key,
    name,
    icon,
    value: tokens,
    display: `${formatCount(tokens)} tokens`,
    note: runsLabel(runs),
  });
  const ranked = [...rows].sort((a, b) => b.tokens - a.tokens || a.key.localeCompare(b.key));
  const rest = ranked.slice(SHOWN);
  const items = ranked.slice(0, SHOWN).map(bar);
  if (rest.length > 0) {
    items.push(
      bar({
        key: "more",
        name: `${rest.length} more models`,
        runs: rest.reduce((sum, row) => sum + row.runs, 0),
        tokens: rest.reduce((sum, row) => sum + row.tokens, 0),
      }),
    );
  }
  return items;
}

const pairBar = (row: UsageRow | EvalUsageRow): ModelTokens => ({
  key: usageRowId(row),
  name: `${row.model_id} · ${row.provider_id}`,
  runs: row.runs,
  tokens: row.tokens,
});

/**
 * A comparison drawn as bars, with every column one tap away in its table. With nothing to
 * compare it says so instead.
 */
function Comparison({
  id,
  icon,
  title,
  note,
  bars,
  empty,
  table,
}: {
  id: string;
  icon: LucideIcon;
  title: string;
  note?: string;
  bars: BarItem[];
  empty: { title: string; icon: LucideIcon; action: ReactNode };
  table: ReactNode;
}) {
  const touch = useTouchSize();
  const [showTable, setShowTable] = useState(false);
  const EmptyIcon = empty.icon;
  return (
    <VStack gap={3} as="section" aria-labelledby={id}>
      <div className="usage-panel">
        <SectionTitle icon={icon} level={3} id={id}>
          {title}
        </SectionTitle>
        {note ? <Text type="supporting">{note}</Text> : null}
        {bars.length === 0 ? (
          <EmptyBlock
            title={empty.title}
            icon={<EmptyIcon aria-hidden="true" />}
            action={empty.action}
          />
        ) : (
          <BarList label={title} items={bars} />
        )}
      </div>
      {bars.length > 0 ? (
        <>
          <div>
            <Button
              label={showTable ? "Hide table" : "Show table"}
              variant="ghost"
              size={touch}
              icon={<Table2 aria-hidden="true" />}
              aria-expanded={showTable}
              aria-describedby={id}
              onClick={() => setShowTable((open) => !open)}
            />
          </div>
          {showTable ? table : null}
        </>
      ) : null}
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

const tenantHref = (id: string) => `/tenants/${encodeURIComponent(id)}`;

/** The server's own order: chat and eval tokens together. */
function workspaceBars(ranks: TenantUsageRank[]): BarItem[] {
  return ranks.map((rank) => ({
    key: rank.tenant_id,
    name: rank.name,
    icon: Building2,
    href: tenantHref(rank.tenant_id),
    value: rank.tokens + rank.eval_tokens,
    display: `${formatCount(rank.tokens + rank.eval_tokens)} tokens`,
    note: runsLabel(rank.runs + rank.eval_runs),
  }));
}

const rankColumns: Column<TenantUsageRank>[] = [
  {
    key: "name",
    header: "Workspace",
    card: "title",
    render: (rank) => (
      <NameCell name={rank.name}>
        <Link href={tenantHref(rank.tenant_id)} color="accent">
          {rank.name}
        </Link>
      </NameCell>
    ),
    cardRender: (rank) => (
      <NameCell name={rank.name}>
        <Text weight="medium">{rank.name}</Text>
      </NameCell>
    ),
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
          render: (row) => (
            <NameCell icon={Bot}>
              <Text wordBreak="break-all">{row.model_id}</Text>
            </NameCell>
          ),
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

function AiUsageSection({ ai, widen }: { ai: OverviewAi; widen: ReactNode }) {
  const note = coverageNote(ai);
  const models = ai.by_provider_model
    ? ai.by_provider_model.map(pairBar)
    : ai.by_model.map(({ model_id, runs, tokens }) => ({
        key: model_id,
        name: model_id,
        runs,
        tokens,
      }));
  return (
    <VStack gap={6} as="section" aria-labelledby="ai-heading">
      <VStack gap={3}>
        <SectionTitle icon={Sparkles} id="ai-heading">
          AI usage
        </SectionTitle>
        {/* Token totals run long, so on a phone each figure takes the full width. */}
        <div className="stat-grid stat-grid-auto">
          <Stat icon={Activity} label="Runs" value={formatCount(ai.runs)} />
          <Stat icon={Type} label="Tokens" value={formatCount(ai.tokens)} />
          {ai.eval ? (
            <>
              <Stat icon={FlaskConical} label="Eval runs" value={formatCount(ai.eval.runs)} />
              <Stat icon={TestTubes} label="Eval tokens" value={formatCount(ai.eval.tokens)} />
            </>
          ) : null}
        </div>
        {note ? <Text type="supporting">{note}</Text> : null}
      </VStack>

      <Comparison
        id="ai-models-heading"
        icon={Bot}
        title="By model"
        bars={tokenBars(models, Bot)}
        empty={{ title: "No model usage recorded.", icon: Bot, action: widen }}
        table={<ModelUsage ai={ai} />}
      />

      {ai.eval ? (
        <Comparison
          id="ai-evals-heading"
          icon={FlaskConical}
          title="Eval runs"
          bars={tokenBars(ai.eval.by_provider_model.map(pairBar), FlaskConical)}
          empty={{ title: "No eval runs in this period.", icon: FlaskConical, action: widen }}
          table={
            <EvalUsageTable
              label="Eval runs"
              rows={ai.eval.by_provider_model}
              empty="No eval runs in this period."
            />
          }
        />
      ) : null}

      {ai.by_tenant ? (
        <Comparison
          id="ai-workspaces-heading"
          icon={Building2}
          title={TOP_WORKSPACES}
          note={`Ranked by chat and eval tokens among sampled workspaces, the ${formatCount(ai.sampled_tenants)} newest active ${ai.sampled_tenants === 1 ? "one" : "ones"}.`}
          bars={workspaceBars(ai.by_tenant)}
          empty={{
            title: "No sampled workspace ran AI in this period.",
            icon: Building2,
            action: widen,
          }}
          table={
            <DataTable
              label={TOP_WORKSPACES}
              rows={ai.by_tenant}
              getRowId={(rank) => rank.tenant_id}
              getRowHref={(rank) => tenantHref(rank.tenant_id)}
              isPending={false}
              error={null}
              onRetry={() => undefined}
              empty={{ title: "No sampled workspace ran AI in this period." }}
              columns={rankColumns}
            />
          }
        />
      ) : null}
    </VStack>
  );
}
