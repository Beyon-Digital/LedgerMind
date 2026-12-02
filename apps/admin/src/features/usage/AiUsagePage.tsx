import { type ComponentProps, useMemo, useState } from "react";

import { Button } from "@astryxdesign/core/Button";
import { DateInput } from "@astryxdesign/core/DateInput";
import { Selector } from "@astryxdesign/core/Selector";
import { HStack, VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";
import { Download } from "lucide-react";

import { type Column, DataTable } from "@/components/DataTable";
import { EmptyBlock } from "@/components/Feedback";
import { PageHeader } from "@/components/PageHeader";
import { useTouchSize } from "@/lib/breakpoint";
import { formatCredits, sumCredits } from "@/lib/credits";
import { downloadTextFile } from "@/lib/download";
import { formatCount } from "@/lib/format";
import { useAiUsage, useProviders } from "@/lib/queries";
import type { AiUsage, AiUsageRow } from "@/lib/types";
import { buildUsageCsv } from "@/lib/usage-csv";

type IsoDate = NonNullable<ComponentProps<typeof DateInput>["value"]>;

/** The most rows one request asks for; a full page means the range may hold more. */
export const USAGE_ROW_LIMIT = 200;
const DEFAULT_DAYS = 30;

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
  const rows = data.rows;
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
      line.kind === "total" ? null : <Text wordBreak="break-all">{line.row.model_id}</Text>,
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

export function AiUsagePage() {
  const touch = useTouchSize();
  const [initial] = useState(() => defaultRange());
  const [from, setFrom] = useState<IsoDate | undefined>(initial.from);
  const [to, setTo] = useState<IsoDate | undefined>(initial.to);
  const [model, setModel] = useState("");
  const providers = useProviders();

  const filters =
    from && to ? { from, to, ...(model ? { model_id: model } : {}), limit: USAGE_ROW_LIMIT } : null;
  const query = useAiUsage(filters);
  const rows = query.data?.rows ?? [];

  const lines: Line[] = useMemo(() => {
    if (!query.data || query.data.rows.length === 0) return [];
    return [
      ...query.data.rows.map((row, index) => ({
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
    for (const row of rows) ids.add(row.model_id);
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

  return (
    <VStack gap={6}>
      <PageHeader
        title="AI usage"
        actions={
          <Button
            label="Export CSV"
            variant="secondary"
            size={touch}
            icon={<Download aria-hidden="true" />}
            isDisabled={rows.length === 0}
            onClick={exportCsv}
          />
        }
      />
      <HStack gap={3} wrap="wrap" vAlign="end">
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
      ) : (
        <DataTable
          label="AI usage"
          columns={columns}
          rows={lines}
          getRowId={(line) => line.id}
          isPending={query.isPending}
          error={query.error}
          onRetry={() => void query.refetch()}
          empty={{ title: "No AI usage in this range." }}
        />
      )}
      {rows.length >= USAGE_ROW_LIMIT ? (
        <Text type="supporting">
          {`Showing the first ${USAGE_ROW_LIMIT} rows. Narrow the date range.`}
        </Text>
      ) : null}
    </VStack>
  );
}
