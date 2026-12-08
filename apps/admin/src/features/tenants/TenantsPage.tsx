import { useState } from "react";

import { Button } from "@astryxdesign/core/Button";
import { HStack, VStack } from "@astryxdesign/core/Stack";
import { Link } from "@astryxdesign/core/Link";
import { Text } from "@astryxdesign/core/Text";
import { Building2, SearchX } from "lucide-react";

import { type Column, DataTable } from "@/components/DataTable";
import { EmptyBlock } from "@/components/Feedback";
import { FilterBar } from "@/components/FilterBar";
import { PageHeader } from "@/components/PageHeader";
import { StatusBadge } from "@/components/StatusBadge";
import { NameCell } from "@/components/Visual";
import { formatCount, formatDate } from "@/lib/format";
import { flattenPages, useDebouncedValue } from "@/lib/hooks";
import { useTenantList } from "@/lib/queries";
import type { Tenant, TenantStatus } from "@/lib/types";

const STATUS_OPTIONS = [
  { value: "", label: "All statuses" },
  { value: "ACTIVE", label: "Active" },
  { value: "PROVISIONING", label: "Provisioning" },
  { value: "FAILED", label: "Failed" },
  { value: "SUSPENDED", label: "Suspended" },
];

const columns: Column<Tenant>[] = [
  {
    key: "name",
    header: "Tenant",
    card: "title",
    minWidth: 220,
    render: (tenant) => (
      <NameCell name={tenant.name}>
        <Link href={`/tenants/${encodeURIComponent(tenant.id)}`} color="accent">
          {tenant.name}
        </Link>
      </NameCell>
    ),
    cardRender: (tenant) => (
      <NameCell name={tenant.name}>
        <Text weight="medium">{tenant.name}</Text>
      </NameCell>
    ),
  },
  {
    key: "status",
    header: "Status",
    card: "badge",
    render: (tenant) => <StatusBadge status={tenant.status} />,
  },
  {
    key: "plan",
    header: "Plan",
    cardRender: (tenant) =>
      tenant.subscription ? (
        <HStack gap={1} vAlign="center">
          <Text>{tenant.subscription.plan_name}</Text>
          <StatusBadge status={tenant.subscription.status} />
        </HStack>
      ) : (
        <Text color="secondary">No plan</Text>
      ),
    render: (tenant) =>
      tenant.subscription ? (
        <VStack gap={1} hAlign="start">
          <Text>{tenant.subscription.plan_name}</Text>
          <StatusBadge status={tenant.subscription.status} />
        </VStack>
      ) : (
        <Text color="secondary">No plan</Text>
      ),
  },
  {
    key: "tier",
    header: "Tier",
    card: "hidden",
    render: (tenant) => (
      <VStack gap={0.5}>
        <Text>{tenant.tier}</Text>
        <Text type="supporting">{tenant.region}</Text>
      </VStack>
    ),
  },
  {
    key: "members",
    header: "Members",
    align: "end",
    card: "meta",
    render: (tenant) => <Text hasTabularNumbers>{formatCount(tenant.member_count)}</Text>,
  },
  {
    key: "created",
    header: "Created",
    card: "hidden",
    render: (tenant) => <Text className="nowrap">{formatDate(tenant.created_at)}</Text>,
  },
];

export function TenantsPage() {
  const [search, setSearch] = useState("");
  const [status, setStatus] = useState("");
  const debouncedSearch = useDebouncedValue(search.trim());
  const query = useTenantList({
    search: debouncedSearch || undefined,
    status: (status || undefined) as TenantStatus | undefined,
  });
  const rows = flattenPages(query.data?.pages);
  const filtered = Boolean(debouncedSearch || status);
  const clearFilters = () => {
    setSearch("");
    setStatus("");
  };

  return (
    <VStack gap={6}>
      <PageHeader title="Tenants" />
      <FilterBar
        search={{
          label: "Search tenants",
          value: search,
          onChange: setSearch,
          placeholder: "Name",
        }}
        fields={[
          {
            id: "status",
            label: "Status",
            kind: "select",
            value: status,
            onChange: setStatus,
            options: STATUS_OPTIONS,
          },
        ]}
        onClear={clearFilters}
      />
      {!query.isPending && !query.error && rows.length === 0 ? (
        filtered ? (
          <EmptyBlock
            title="No tenants match these filters."
            icon={<SearchX aria-hidden="true" />}
            action={<Button label="Clear filters" variant="secondary" onClick={clearFilters} />}
          />
        ) : (
          <EmptyBlock title="No tenants yet." icon={<Building2 aria-hidden="true" />} />
        )
      ) : (
        <DataTable
          label="Tenants"
          columns={columns}
          rows={rows}
          getRowId={(tenant) => tenant.id}
          getRowHref={(tenant) => `/tenants/${encodeURIComponent(tenant.id)}`}
          isPending={query.isPending}
          error={query.error}
          onRetry={() =>
            void (query.isError && rows.length > 0 ? query.fetchNextPage() : query.refetch())
          }
          empty={{ title: "No tenants yet." }}
          hasMore={query.hasNextPage}
          isLoadingMore={query.isFetchingNextPage}
          onLoadMore={() => void query.fetchNextPage()}
        />
      )}
    </VStack>
  );
}
