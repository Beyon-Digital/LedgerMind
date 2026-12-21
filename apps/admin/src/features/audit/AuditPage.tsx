import { useState } from "react";

import { Button } from "@astryxdesign/core/Button";
import { CodeBlock } from "@astryxdesign/core/CodeBlock";
import { Collapsible } from "@astryxdesign/core/Collapsible";
import { VStack } from "@astryxdesign/core/Stack";
import { Text } from "@astryxdesign/core/Text";
import {
  Archive,
  Ban,
  Building2,
  CirclePause,
  CirclePlay,
  Coins,
  CreditCard,
  DatabaseZap,
  HandCoins,
  KeyRound,
  Layers,
  LayersPlus,
  LogOut,
  type LucideIcon,
  Pencil,
  Radar,
  ScrollText,
  SearchX,
  SlidersHorizontal,
  Sparkles,
  Star,
  Tag,
  TagX,
  Trash2,
  User,
  UserCheck,
  UserX,
} from "lucide-react";

import { type Column, DataTable } from "@/components/DataTable";
import { EmptyBlock } from "@/components/Feedback";
import { FilterBar } from "@/components/FilterBar";
import { PageHeader } from "@/components/PageHeader";
import { type ChipTone, NameCell } from "@/components/Visual";
import { formatDateTime } from "@/lib/format";
import { useBreakpoint } from "@/lib/breakpoint";
import { flattenPages, useDebouncedValue } from "@/lib/hooks";
import { useAuditList } from "@/lib/queries";
import type { AuditEntry } from "@/lib/types";

/** The picture for each action the server records. The action code beside it says the same. */
const ACTIONS: Record<string, [LucideIcon, ChipTone]> = {
  "ai_credits.adjust": [Coins, "warning"],
  "ai_credits.grant": [HandCoins, "success"],
  "ai_provider.create": [Sparkles, "success"],
  "ai_provider.delete": [Trash2, "error"],
  "ai_provider.discover_models": [Radar, "accent"],
  "ai_provider.seed_from_env": [DatabaseZap, "accent"],
  "ai_provider.set_default": [Star, "accent"],
  "ai_provider.update": [SlidersHorizontal, "accent"],
  "plan.archive": [Archive, "muted"],
  "setting.delete": [Trash2, "error"],
  "setting.update": [SlidersHorizontal, "accent"],
  "plan.create": [LayersPlus, "success"],
  "plan.update": [Pencil, "accent"],
  "price.archive": [TagX, "muted"],
  "price.create": [Tag, "success"],
  "session.revoke": [LogOut, "error"],
  "subscription.cancel": [Ban, "error"],
  "subscription.set": [CreditCard, "accent"],
  "tenant.reactivate": [CirclePlay, "success"],
  "tenant.suspend": [CirclePause, "error"],
  "user.activate": [UserCheck, "success"],
  "user.deactivate": [UserX, "error"],
};

/** An action added since then still shows what kind of thing it touched. */
const SUBJECTS: Record<string, LucideIcon> = {
  ai_credits: Coins,
  ai_provider: Sparkles,
  plan: Layers,
  price: Tag,
  session: KeyRound,
  subscription: CreditCard,
  tenant: Building2,
  user: User,
};

function actionChip(action: string): { icon: LucideIcon; tone: ChipTone } {
  const [icon, tone] = ACTIONS[action] ?? [
    SUBJECTS[action.split(".")[0] ?? ""] ?? ScrollText,
    "accent" as const,
  ];
  return { icon, tone };
}

const columns: Column<AuditEntry>[] = [
  {
    key: "action",
    header: "Action",
    card: "title",
    render: (entry) => (
      <NameCell {...actionChip(entry.action)}>
        <Text type="code">{entry.action}</Text>
      </NameCell>
    ),
  },
  {
    key: "created",
    header: "When",
    render: (entry) => <Text className="nowrap">{formatDateTime(entry.created_at)}</Text>,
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
  const empty = {
    title: filtered ? "No entries match these filters." : "No admin actions recorded yet.",
    action: filtered ? (
      <Button label="Clear filters" variant="secondary" onClick={clearFilters} />
    ) : undefined,
  };
  const EmptyIcon = filtered ? SearchX : ScrollText;
  const isEmpty = !query.isPending && !query.error && rows.length === 0;

  return (
    <VStack gap={6}>
      <PageHeader title="Audit log" />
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
      {isEmpty ? (
        <EmptyBlock {...empty} icon={<EmptyIcon aria-hidden="true" />} />
      ) : (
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
          empty={empty}
          hasMore={query.hasNextPage}
          isLoadingMore={query.isFetchingNextPage}
          onLoadMore={() => void query.fetchNextPage()}
        />
      )}
    </VStack>
  );
}
