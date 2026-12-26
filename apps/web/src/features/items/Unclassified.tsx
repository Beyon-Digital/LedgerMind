//! Items with no HSN or SAC code, or one that cannot be right, and the history
//! of an item's codes.

import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  indiaTaxApi,
  indiaTaxRefusal,
  type ItemClassification,
  type UnclassifiedItem,
} from "@finops/api-client";
import { Button, EmptyState, IconChip, InlineError, Skeleton } from "@finops/ui/primitives";

import { useMembers } from "../../lib/done-for-you-hooks";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { suiteKeys } from "../suite/api";
import { ClassifyDialog } from "./ClassifyDialog";
import { rateLabel } from "./itemModel";

const LIMIT = 200;

export function useUnclassified(enabled: boolean) {
  const tenant = useActiveTenant();
  return useQuery({
    queryKey: [...workspaceKeys.tax(tenant), "unclassified-items"],
    queryFn: ({ signal }) => indiaTaxApi.unclassifiedItems({ limit: LIMIT }, { signal }),
    staleTime: stale.feed,
    enabled,
  });
}

function why(item: UnclassifiedItem): string {
  if (item.problem === "not_classified")
    return item.item_kind === "SERVICE" ? "No SAC code" : "No HSN code";
  return `${item.hsn_sac ?? ""}: ${indiaTaxRefusal(item.problem) ?? "This code can’t be used."}`;
}

export function UnclassifiedList(): React.JSX.Element {
  const client = useQueryClient();
  const query = useUnclassified(true);
  const [open, setOpen] = useState<UnclassifiedItem | null>(null);
  if (query.isPending)
    return (
      <div role="status" aria-label="Loading items" className="flex flex-col gap-2">
        <Skeleton className="h-11 w-full" />
        <Skeleton className="h-11 w-full" />
      </div>
    );
  if (query.error)
    return (
      <InlineError
        message={queryError(query.error)}
        action={
          <Button size="compact" onClick={() => void query.refetch()}>
            Try again
          </Button>
        }
      />
    );
  const { items, truncated } = query.data;
  if (items.length === 0) return <EmptyState icon="check" message="Every item has a code." />;
  return (
    <>
      <ul aria-label="Unclassified items" className="m-0 flex list-none flex-col p-0">
        {items.map((item) => (
          <li
            key={item.catalog_item_id}
            className="flex min-h-11 items-center justify-between gap-3 border-b border-border py-3 last:border-b-0"
          >
            <div className="flex min-w-0 items-center gap-3">
              <IconChip icon={item.item_kind === "SERVICE" ? "tool" : "package"} size="sm" />
              <div className="flex min-w-0 flex-col gap-1">
                <span className="text-sm font-medium text-text">{item.label}</span>
                <span className="text-xs text-text-3">
                  {item.sku} · {why(item)}
                </span>
              </div>
            </div>
            <Button
              size="compact"
              aria-label={`Classify ${item.label}`}
              onClick={() => setOpen(item)}
            >
              Classify
            </Button>
          </li>
        ))}
      </ul>
      {truncated ? <p className="text-sm text-text-2">First {LIMIT} items</p> : null}
      {open ? (
        <ClassifyDialog
          key={open.catalog_item_id}
          item={open}
          onSaved={async () => {
            await Promise.all([
              query.refetch(),
              client.invalidateQueries({ queryKey: suiteKeys.root() }),
            ]);
          }}
          onClose={() => setOpen(null)}
        />
      ) : null}
    </>
  );
}

function change(entry: ItemClassification): string {
  const code = entry.hsn_sac ?? "No code";
  return entry.tax_category ? `${code} · ${rateLabel(entry.tax_category)}` : code;
}

/** Who gave the item each of its codes, newest first. */
export function ClassificationHistory({ itemId }: { itemId: string }): React.JSX.Element | null {
  const tenant = useActiveTenant();
  const members = useMembers();
  const history = useQuery({
    queryKey: [...workspaceKeys.tax(tenant), "item-classifications", itemId],
    queryFn: ({ signal }) => indiaTaxApi.itemClassifications(itemId, { signal }),
    staleTime: stale.feed,
  });
  if (!history.data?.length) return null;
  const nameOf = (id: string | null) => {
    const member = members.data?.find((m) => m.user_id === id);
    return member ? (member.is_you ? "you" : member.label) : null;
  };
  return (
    <div className="flex flex-col gap-1">
      <span className="text-sm font-medium text-text">Code history</span>
      <ul className="flex flex-col divide-y divide-border">
        {history.data.map((entry) => {
          const approver = nameOf(entry.approved_by_id);
          const by =
            entry.origin === "MODEL"
              ? `Suggested by Copilot${approver ? `, approved by ${approver}` : ""}`
              : approver
                ? `Changed by ${approver}`
                : "Changed by hand";
          return (
            <li key={entry.classification_id} className="flex flex-col gap-1 py-2">
              <span className="text-sm tabular-nums text-text">{change(entry)}</span>
              <span className="text-xs text-text-3">
                {by}
                {entry.created_at ? ` · ${shortDate(entry.created_at)}` : ""}
              </span>
              {entry.rationale ? (
                <span className="text-xs text-text-3">{entry.rationale}</span>
              ) : null}
            </li>
          );
        })}
      </ul>
    </div>
  );
}
