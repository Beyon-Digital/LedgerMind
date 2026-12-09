import { useState } from "react";

import { Button } from "@astryxdesign/core/Button";
import { Link } from "@astryxdesign/core/Link";
import { VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";
import { SearchX, Users } from "lucide-react";

import { type Column, DataTable } from "@/components/DataTable";
import { EmptyBlock } from "@/components/Feedback";
import { FilterBar } from "@/components/FilterBar";
import { PageHeader } from "@/components/PageHeader";
import { StatusBadge } from "@/components/StatusBadge";
import { NameCell } from "@/components/Visual";
import { formatCount, formatDate } from "@/lib/format";
import { flattenPages, useDebouncedValue } from "@/lib/hooks";
import { useUserList } from "@/lib/queries";
import type { AdminUser } from "@/lib/types";

const ACTIVE_OPTIONS = [
  { value: "", label: "All users" },
  { value: "true", label: "Active" },
  { value: "false", label: "Inactive" },
];

export function userName(user: Pick<AdminUser, "first_name" | "last_name" | "email">): string {
  return `${user.first_name} ${user.last_name}`.trim() || user.email;
}

const columns: Column<AdminUser>[] = [
  {
    key: "name",
    header: "User",
    card: "title",
    render: (user) => (
      <NameCell name={userName(user)} tone={user.is_active ? "accent" : "muted"}>
        <Link href={`/users/${encodeURIComponent(user.id)}`} color="accent">
          {userName(user)}
        </Link>
      </NameCell>
    ),
    cardRender: (user) => (
      <NameCell name={userName(user)} tone={user.is_active ? "accent" : "muted"}>
        <Text weight="medium">{userName(user)}</Text>
      </NameCell>
    ),
  },
  {
    key: "email",
    header: "Email",
    render: (user) => (
      <Text maxLines={1} wordBreak="break-all">
        {user.email}
      </Text>
    ),
  },
  {
    key: "status",
    header: "Status",
    card: "badge",
    render: (user) => <StatusBadge status={user.is_active ? "ACTIVE" : "INACTIVE"} />,
  },
  {
    key: "tenants",
    header: "Tenants",
    align: "end",
    render: (user) => <Text hasTabularNumbers>{formatCount(user.tenant_count)}</Text>,
  },
  {
    key: "created",
    header: "Created",
    render: (user) => <Text className="nowrap">{formatDate(user.created_at)}</Text>,
  },
];

export function UsersPage() {
  const [search, setSearch] = useState("");
  const [active, setActive] = useState("");
  const debouncedSearch = useDebouncedValue(search.trim());
  const query = useUserList({
    search: debouncedSearch || undefined,
    is_active: active === "" ? undefined : active === "true",
  });
  const rows = flattenPages(query.data?.pages);
  const filtered = Boolean(debouncedSearch || active);
  const clearFilters = () => {
    setSearch("");
    setActive("");
  };

  return (
    <VStack gap={6}>
      <PageHeader title="Users" />
      <FilterBar
        search={{
          label: "Search users",
          value: search,
          onChange: setSearch,
          placeholder: "Name or email",
        }}
        fields={[
          {
            id: "active",
            label: "Status",
            kind: "select",
            value: active,
            onChange: setActive,
            options: ACTIVE_OPTIONS,
          },
        ]}
        onClear={clearFilters}
      />
      {!query.isPending && !query.error && rows.length === 0 ? (
        filtered ? (
          <EmptyBlock
            title="No users match these filters."
            icon={<SearchX aria-hidden="true" />}
            action={<Button label="Clear filters" variant="secondary" onClick={clearFilters} />}
          />
        ) : (
          <EmptyBlock title="No users yet." icon={<Users aria-hidden="true" />} />
        )
      ) : (
        <DataTable
          label="Users"
          columns={columns}
          rows={rows}
          getRowId={(user) => user.id}
          getRowHref={(user) => `/users/${encodeURIComponent(user.id)}`}
          isPending={query.isPending}
          error={query.error}
          onRetry={() =>
            void (query.isError && rows.length > 0 ? query.fetchNextPage() : query.refetch())
          }
          empty={{ title: "No users yet." }}
          hasMore={query.hasNextPage}
          isLoadingMore={query.isFetchingNextPage}
          onLoadMore={() => void query.fetchNextPage()}
        />
      )}
    </VStack>
  );
}
