import { type ComponentProps, type ReactNode, useMemo, useState } from "react";

import { Button } from "@astryxdesign/core/Button";
import { DateInput } from "@astryxdesign/core/DateInput";
import { Heading } from "@astryxdesign/core/Heading";
import { SegmentedControl, SegmentedControlItem } from "@astryxdesign/core/SegmentedControl";
import { Selector } from "@astryxdesign/core/Selector";
import { Skeleton } from "@astryxdesign/core/Skeleton";
import { HStack, VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";
import {
  Activity,
  ChartColumn,
  Coins,
  Download,
  type LucideIcon,
  Table2,
  Type,
} from "lucide-react";

import { type Column, DataTable } from "@/components/DataTable";
import { EmptyBlock, ErrorNotice } from "@/components/Feedback";
import { PageHeader } from "@/components/PageHeader";
import { useTouchSize } from "@/lib/breakpoint";
import { formatCredits, sumCredits, toMicro } from "@/lib/credits";
import { downloadTextFile } from "@/lib/download";
import { formatCount } from "@/lib/format";
import { useAiUsage, useProviders } from "@/lib/queries";
import type { AiUsage, AiUsageRow } from "@/lib/types";
import { buildUsageCsv } from "@/lib/usage-csv";

import { ModelBars } from "./ModelBars";
import { UsageTrend } from "./UsageTrend";
import { type Metric, byModel, periods } from "./usage-summary";

type IsoDate = NonNullable<ComponentProps<typeof DateInput>["value"]>;

/** The most rows one request may ask for; a full page means the range may hold more. */
export const USAGE_ROW_LIMIT = 500;
const DEFAULT_DAYS = 30;
const PRESETS = [7, 30, 90] as const;

const METRICS: Record<Metric, { label: string; icon: LucideIcon }> = {
  credits: { label: "Credits", icon: Coins },
  runs: { label: "Runs", icon: Activity },
  tokens: { label: "Tokens", icon: Type },
};

const isoDay = (date: Date) => date.toISOString().slice(0, 10) as IsoDate;

/** The last `days` days ending today, in UTC. */
export function defaultRange(
  now: Date = new Date(),
  days = DEFAULT_DAYS,
): { from: IsoDate; to: IsoDate } {
  const start = new Date(now.getTime() - (days - 1) * 86_400_000);
  return { from: isoDay(start), to: isoDay(now) };
}

type Line =
  | { kind: "row"; id: string; row: AiUsageRow }
  | {
      kind: "total";
      id: string;
      runs: number;
      prompt_tokens: number;
      completion_tokens: number;
      credits: string;
    };

const sum = (values: number[]) => values.reduce((total, value) => total + value, 0);

/** Server totals when it sent them, otherwise the sum of the rows shown. */
export function usageTotals(data: AiUsage): Extract<Line, { kind: "total" }> {
  const rows = data.items;
  const given = data.totals ?? {};
  return {
    kind: "total",
    id: "total",
    runs: given.runs ?? sum(rows.map((row) => row.runs)),
    prompt_tokens: given.prompt_tokens ?? sum(rows.map((row) => row.prompt_tokens)),
    completion_tokens: given.completion_tokens ?? sum(rows.map((row) => row.completion_tokens)),
    credits: given.credits ?? sumCredits(rows.map((row) => row.credits)),
  };
}

function figure(key: string, header: string, read: (line: Line) => string): Column<Line> {
  return {
    key,
    header,
    align: "end",
    render: (line) => (
      <Text hasTabularNumbers weight={line.kind === "total" ? "semibold" : "normal"}>
        {read(line)}
      </Text>
    ),
  };
}

const columns: Column<Line>[] = [
  {
    key: "day",
    header: "Day",
    card: "title",
    render: (line) =>
      line.kind === "total" ? (
        <Text weight="semibold">Total</Text>
      ) : (
        <Text className="nowrap">{line.row.day}</Text>
      ),
  },
  {
    key: "model_id",
    header: "Model",
    render: (line) =>
      line.kind === "total" ? null : (
        <Text wordBreak="break-all">{line.row.model_id ?? "Unknown model"}</Text>
      ),
  },
  figure("runs", "Runs", (line) => formatCount(line.kind === "total" ? line.runs : line.row.runs)),
  figure("prompt_tokens", "Prompt tokens", (line) =>
    formatCount(line.kind === "total" ? line.prompt_tokens : line.row.prompt_tokens),
  ),
  figure("completion_tokens", "Completion tokens", (line) =>
    formatCount(line.kind === "total" ? line.completion_tokens : line.row.completion_tokens),
  ),
  {
    ...figure("credits", "Credits", (line) =>
      formatCredits(line.kind === "total" ? line.credits : line.row.credits),
    ),
    card: "badge",
  },
];

/** One total. Choosing it draws the charts below in that measure. */
function MetricTile({
  metric,
  value,
  hint,
  isSelected,
  onSelect,
  children,
}: {
  metric: Metric;
  value: string;
  hint: string;
  isSelected: boolean;
  onSelect: (metric: Metric) => void;
  children?: ReactNode;
}) {
  const { label, icon: Icon } = METRICS[metric];
  return (
    <button
      type="button"
      className="usage-tile"
      aria-pressed={isSelected}
      onClick={() => onSelect(metric)}
    >
      <span className="usage-tile-icon" aria-hidden="true">
        <Icon />
      </span>
      <span className="usage-tile-label">
        <Text type="supporting">{label}</Text>
      </span>
      <span className="usage-tile-value">
        <Text size="2xl" weight="semibold">
          {value}
        </Text>
      </span>
      {children}
      <span className="usage-tile-hint">
        <Text type="supporting">{hint}</Text>
      </span>
    </button>
  );
}

function UsageSkeleton() {
  return (
    <VStack gap={4} role="status" aria-label="Loading AI usage" aria-busy="true">
      <div className="usage-tiles">
        {Array.from({ length: 3 }, (_, index) => (
          <Skeleton key={index} height="var(--usage-tile-h)" index={index} />
        ))}
      </div>
      <Skeleton height="var(--chart-h)" />
    </VStack>
  );
}

export function AiUsagePage() {
  const touch = useTouchSize();
  const [initial] = useState(() => defaultRange());
  const [preset, setPreset] = useState<string>(String(DEFAULT_DAYS));
  const [from, setFrom] = useState<IsoDate | undefined>(initial.from);
  const [to, setTo] = useState<IsoDate | undefined>(initial.to);
  const [model, setModel] = useState("");
  const [chosen, setChosen] = useState<Metric | null>(null);
  const [showTable, setShowTable] = useState(false);
  const providers = useProviders();

  const choosePreset = (value: string) => {
    setPreset(value);
    if (value === "custom") return;
    const range = defaultRange(new Date(), Number(value));
    setFrom(range.from);
    setTo(range.to);
  };

  const filters =
    from && to ? { from, to, ...(model ? { model_id: model } : {}), limit: USAGE_ROW_LIMIT } : null;
  const query = useAiUsage(filters);
  // A cleared date asks for nothing, so earlier figures must not stand in for it.
  const hasRange = Boolean(from && to);
  const rows = useMemo(() => (hasRange ? (query.data?.items ?? []) : []), [hasRange, query.data]);

  const totals = query.data ? usageTotals(query.data) : null;
  // Models without rates cost nothing, so fall back to runs rather than draw a flat chart.
  const metric: Metric =
    chosen ?? ((toMicro(totals?.credits ?? "0") ?? 0n) > 0n ? "credits" : "runs");
  const trend = useMemo(() => periods(rows, from ?? "", to ?? ""), [rows, from, to]);
  const models = useMemo(() => byModel(rows, metric), [rows, metric]);

  const lines: Line[] = useMemo(() => {
    if (!query.data || query.data.items.length === 0) return [];
    return [
      ...query.data.items.map((row, index) => ({
        kind: "row" as const,
        id: `${row.day}|${row.model_id}|${index}`,
        row,
      })),
      usageTotals(query.data),
    ];
  }, [query.data]);

  const modelOptions = useMemo(() => {
    const ids = new Set<string>();
    for (const provider of providers.data?.items ?? []) {
      for (const id of provider.model_ids) ids.add(id);
    }
    for (const row of rows) if (row.model_id) ids.add(row.model_id);
    if (model) ids.add(model);
    return [
      { value: "", label: "All models" },
      ...[...ids].sort().map((id) => ({ value: id, label: id })),
    ];
  }, [providers.data, rows, model]);

  const exportCsv = () => {
    if (!filters || rows.length === 0) return;
    downloadTextFile(`ai-usage_${filters.from}_${filters.to}.csv`, buildUsageCsv(rows));
  };

  const tokens = (totals?.prompt_tokens ?? 0) + (totals?.completion_tokens ?? 0);
  const perRun =
    totals && totals.runs > 0
      ? (toMicro(totals.credits) ?? 0n) / BigInt(Math.round(totals.runs))
      : 0n;
  const heading = `${METRICS[metric].label} per ${trend.unit}`;

  return (
    <VStack gap={6}>
      <PageHeader
        title="AI usage"
        actionsPlacement="inline"
        actions={
          <Button
            label="Export CSV"
            tooltip="Export CSV"
            isIconOnly
            variant="ghost"
            size={touch}
            icon={<Download aria-hidden="true" />}
            isDisabled={rows.length === 0}
            onClick={exportCsv}
          />
        }
      />
      <HStack gap={3} wrap="wrap" vAlign="end">
        <SegmentedControl label="Date range" size={touch} value={preset} onChange={choosePreset}>
          {PRESETS.map((days) => (
            <SegmentedControlItem key={days} value={String(days)} label={`${days} days`} />
          ))}
          <SegmentedControlItem value="custom" label="Custom" />
        </SegmentedControl>
        {preset === "custom" ? (
          <>
            <DateInput
              label="From"
              value={from}
              onChange={setFrom}
              max={to}
              containerClassName="filter-field"
            />
            <DateInput
              label="To"
              value={to}
              onChange={setTo}
              min={from}
              containerClassName="filter-field"
            />
          </>
        ) : null}
        <Selector
          label="Model"
          value={model}
          onChange={setModel}
          options={modelOptions}
          presentation="adaptive"
          containerClassName="filter-field"
        />
      </HStack>
      {filters === null ? (
        <EmptyBlock title="Choose a start and an end date." />
      ) : query.isError ? (
        <ErrorNotice
          error={query.error}
          title="Could not load AI usage"
          onRetry={() => void query.refetch()}
        />
      ) : query.isPending || !totals ? (
        <UsageSkeleton />
      ) : rows.length === 0 ? (
        <EmptyBlock
          title="No AI usage in this range."
          icon={<ChartColumn aria-hidden="true" />}
          action={
            preset !== "90" && preset !== "custom" ? (
              <Button label="Show 90 days" variant="secondary" onClick={() => choosePreset("90")} />
            ) : undefined
          }
        />
      ) : (
        // The last figures stay on screen, dimmed, while a new filter loads.
        <VStack gap={6} className="usage-body" data-stale={query.isPlaceholderData || undefined}>
          <div className="usage-tiles" role="group" aria-label="Totals">
            <MetricTile
              metric="credits"
              value={formatCredits(totals.credits)}
              hint={`${formatCredits(perRun)} per run`}
              isSelected={metric === "credits"}
              onSelect={setChosen}
            />
            <MetricTile
              metric="runs"
              value={formatCount(totals.runs)}
              hint={`${formatCount(models.length)} ${models.length === 1 ? "model" : "models"}`}
              isSelected={metric === "runs"}
              onSelect={setChosen}
            />
            <MetricTile
              metric="tokens"
              value={formatCount(tokens)}
              hint={`Prompt ${formatCount(totals.prompt_tokens)} · Completion ${formatCount(
                totals.completion_tokens,
              )}`}
              isSelected={metric === "tokens"}
              onSelect={setChosen}
            >
              <span className="usage-split" aria-hidden="true">
                <span style={{ flexGrow: totals.prompt_tokens }} />
                <span style={{ flexGrow: totals.completion_tokens }} />
              </span>
            </MetricTile>
          </div>
          <section className="usage-panel" aria-label={heading}>
            <Heading level={2}>{heading}</Heading>
            <UsageTrend items={trend.items} unit={trend.unit} metric={metric} label={heading} />
          </section>
          <section className="usage-panel" aria-label="By model">
            <Heading level={2}>By model</Heading>
            <ModelBars models={models} metric={metric} selected={model} onSelect={setModel} />
          </section>
          <VStack gap={3}>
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
            {showTable ? (
              <DataTable
                label="AI usage"
                columns={columns}
                rows={lines}
                getRowId={(line) => line.id}
                isPending={false}
                error={null}
                onRetry={() => void query.refetch()}
                empty={{ title: "No AI usage in this range." }}
              />
            ) : null}
          </VStack>
        </VStack>
      )}
      {rows.length >= USAGE_ROW_LIMIT ? (
        <Text type="supporting">
          {`Showing the first ${USAGE_ROW_LIMIT} rows. Narrow the date range.`}
        </Text>
      ) : null}
    </VStack>
  );
}
