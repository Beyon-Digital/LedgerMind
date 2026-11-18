import { useState } from "react";

import { Button } from "@astryxdesign/core/Button";
import { CodeBlock } from "@astryxdesign/core/CodeBlock";
import { Collapsible } from "@astryxdesign/core/Collapsible";
import { VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";

import { type Column, DataTable } from "@/components/DataTable";
import { FilterBar } from "@/components/FilterBar";
import { PageHeader } from "@/components/PageHeader";
import { formatDateTime } from "@/lib/format";
import { useBreakpoint } from "@/lib/breakpoint";
import { flattenPages, useDebouncedValue } from "@/lib/hooks";
import { useAuditList } from "@/lib/queries";
import type { AuditEntry } from "@/lib/types";

const columns: Column<AuditEntry>[] = [
  {
    key: "created",
    header: "When",
    render: (entry) => <Text className="nowrap">{formatDateTime(entry.created_at)}</Text>,
  },
  {
    key: "action",
    header: "Action",
    card: "badge",
    render: (entry) => <Text type="code">{entry.action}</Text>,
  },
  {
    key: "target",
    header: "Target",
    cardRender: (entry) => (
      <Text maxLines={1}>
        {entry.target_type} {entry.target_id}
      </Text>
    ),
    render: (entry) => (
      <VStack gap={0.5}>
        <Text>{entry.target_type}</Text>
        <Text type="supporting" maxLines={1}>
          {entry.target_id}
        </Text>
      </VStack>
    ),
  },
  {
    key: "actor",
    header: "Actor",
    card: "hidden",
    render: (entry) => (
      <Text type="supporting" maxLines={1}>
        {entry.actor_id}
      </Text>
    ),
  },
  {
    key: "payload",
    header: "Payload",
    card: "actions",
    render: (entry) => (
      <Collapsible
        defaultIsOpen={false}
        trigger={
          <span className="touch-row">
            <Text>View payload</Text>
          </span>
        }
      >
        <CodeBlock
          code={JSON.stringify(entry.payload, null, 2)}
          language="json"
          isWrapped
          size="sm"
        />
      </Collapsible>
    ),
  },
];

export function AuditPage() {
  const layout = useBreakpoint();
  const [actor, setActor] = useState("");
  const [action, setAction] = useState("");
  const debouncedActor = useDebouncedValue(actor.trim());
  const debouncedAction = useDebouncedValue(action.trim());
  const query = useAuditList({
    actor: debouncedActor || undefined,
    action: debouncedAction || undefined,
  });
  const rows = flattenPages(query.data?.pages);
  const filtered = Boolean(debouncedActor || debouncedAction);
  const clearFilters = () => {
    setActor("");
    setAction("");
  };

  return (
    <VStack gap={6}>
      <PageHeader
        title="Audit log"
        description="Every change made from this console, newest first."
      />
      <FilterBar
        fields={[
          {
            id: "actor",
            label: "Actor",
            kind: "text",
            value: actor,
            onChange: setActor,
            placeholder: "User ID",
          },
          {
            id: "action",
            label: "Action",
            kind: "text",
            value: action,
            onChange: setAction,
            placeholder: "For example tenant.suspend",
          },
        ]}
        onClear={clearFilters}
      />
      <DataTable
        label="Audit log"
        presentation={layout === "desktop" ? "table" : "cards"}
        columns={columns}
        rows={rows}
        getRowId={(entry) => entry.id}
        isPending={query.isPending}
        error={query.error}
        onRetry={() =>
          void (query.isError && rows.length > 0 ? query.fetchNextPage() : query.refetch())
        }
        empty={{
          title: filtered ? "No entries match these filters." : "No admin actions recorded yet.",
          action: filtered ? (
            <Button label="Clear filters" variant="secondary" onClick={clearFilters} />
          ) : undefined,
        }}
        hasMore={query.hasNextPage}
        isLoadingMore={query.isFetchingNextPage}
        onLoadMore={() => void query.fetchNextPage()}
      />
    </VStack>
  );
}
