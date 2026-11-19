import { Text } from "@astryxdesign/core/Text";

import { formatCount } from "@/lib/format";
import type { EvalUsageRow, UsageRow } from "@/lib/types";

import { type Column, DataTable } from "./DataTable";

/** Provider codes and model ids have no spaces, so they break anywhere rather than overflow. */
function Identifier({ value }: { value: string }) {
  return <Text wordBreak="break-all">{value}</Text>;
}

function Figure({ value }: { value: number }) {
  return <Text hasTabularNumbers>{formatCount(value)}</Text>;
}

function figure<T>(key: string, header: string, read: (row: T) => number): Column<T> {
  return { key, header, align: "end", render: (row) => <Figure value={read(row)} /> };
}

/** The same row id the server groups on: one row per (provider, model) pair. */
export function usageRowId(row: { provider_id: string; model_id: string }): string {
  return `${row.provider_id}/${row.model_id}`;
}

function identityColumns<T extends { provider_id: string; model_id: string }>(): Column<T>[] {
  return [
    {
      key: "model_id",
      header: "Model",
      card: "title",
      render: (row) => <Identifier value={row.model_id} />,
    },
    {
      key: "provider_id",
      header: "Provider",
      render: (row) => <Identifier value={row.provider_id} />,
    },
  ];
}

interface UsageTableProps<T> {
  label: string;
  rows: T[];
  empty: string;
}

/** Chat and trigger runs by provider and model, with the prompt and completion split. */
export function UsageTable({ label, rows, empty }: UsageTableProps<UsageRow>) {
  return (
    <DataTable
      label={label}
      rows={rows}
      getRowId={usageRowId}
      isPending={false}
      error={null}
      onRetry={() => undefined}
      empty={{ title: empty }}
      columns={[
        ...identityColumns<UsageRow>(),
        figure<UsageRow>("runs", "Runs", (row) => row.runs),
        figure<UsageRow>("tokens", "Tokens", (row) => row.tokens),
        figure<UsageRow>("prompt_tokens", "Prompt", (row) => row.prompt_tokens),
        figure<UsageRow>("completion_tokens", "Completion", (row) => row.completion_tokens),
      ]}
    />
  );
}

/** Eval runs by provider and model, kept apart from chat usage. */
export function EvalUsageTable({ label, rows, empty }: UsageTableProps<EvalUsageRow>) {
  return (
    <DataTable
      label={label}
      rows={rows}
      getRowId={usageRowId}
      isPending={false}
      error={null}
      onRetry={() => undefined}
      empty={{ title: empty }}
      columns={[
        ...identityColumns<EvalUsageRow>(),
        figure<EvalUsageRow>("runs", "Runs", (row) => row.runs),
        figure<EvalUsageRow>("tokens", "Tokens", (row) => row.tokens),
      ]}
    />
  );
}
