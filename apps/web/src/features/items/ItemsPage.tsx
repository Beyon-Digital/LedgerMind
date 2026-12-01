//! The item master: what you sell and buy, with its HSN or SAC code, tax
//! category and, for goods, the stock item it is tracked as.

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Plus } from "lucide-react";
import { PageHeader } from "@finops/ui";
import { Badge, Button, EmptyState, Input, InlineError, Skeleton } from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { listCatalogItems, suiteKeys, type CatalogItem } from "../suite/api";
import { stale } from "../../lib/query";
import { queryError } from "../../lib/ui-hooks";
import { useDebouncedValue } from "../inventory/items";
import { ItemDialog } from "./ItemDialog";
import { itemDetail } from "./itemModel";

export function ItemsPage(): React.JSX.Element {
  const [search, setSearch] = useState("");
  const q = useDebouncedValue(search.trim());
  const [editing, setEditing] = useState<CatalogItem | "new" | null>(null);
  const items = useQuery({
    queryKey: suiteKeys.catalog(q),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listCatalogItems({ q: q || undefined, limit: 100 }, { signal }),
  });
  const rows = items.data?.items ?? [];

  return (
    <div className="lm-page">
      <PageHeader
        title="Items"
        actions={
          <HeaderAction icon={Plus} label="New item" primary onClick={() => setEditing("new")} />
        }
      />
      <div className="mt-4 flex max-w-reading flex-col gap-4 px-2">
        <Input
          aria-label="Search items"
          placeholder="Search by name or code"
          value={search}
          onChange={(e) => setSearch(e.target.value)}
        />
        {items.isPending ? (
          <div role="status" aria-label="Loading items" className="flex flex-col gap-2">
            <Skeleton className="h-11 w-full" />
            <Skeleton className="h-11 w-full" />
          </div>
        ) : items.error ? (
          <InlineError
            message={queryError(items.error)}
            action={
              <Button size="compact" onClick={() => void items.refetch()}>
                Try again
              </Button>
            }
          />
        ) : rows.length === 0 ? (
          <EmptyState
            message={q ? "No items match that search." : "No items yet."}
            action={
              q ? undefined : (
                <Button variant="primary" onClick={() => setEditing("new")}>
                  <Plus aria-hidden="true" />
                  New item
                </Button>
              )
            }
          />
        ) : (
          <ul aria-label="Items" className="m-0 flex list-none flex-col p-0">
            {rows.map((item) => (
              <li
                key={item.catalog_item_id}
                className="flex min-h-11 flex-wrap items-center justify-between gap-3 border-b border-border py-3 last:border-b-0"
              >
                <div className="flex min-w-0 flex-col gap-1">
                  <span className="text-sm font-medium text-text">{item.label}</span>
                  <span className="text-xs text-text-3">{itemDetail(item)}</span>
                </div>
                <div className="flex items-center gap-2">
                  <Badge tone={item.status === "ACTIVE" ? "success" : "neutral"}>
                    {item.status === "ACTIVE" ? "Active" : "Inactive"}
                  </Badge>
                  <Button
                    size="compact"
                    variant="ghost"
                    aria-label={`Edit ${item.label}`}
                    onClick={() => setEditing(item)}
                  >
                    Edit
                  </Button>
                </div>
              </li>
            ))}
          </ul>
        )}
      </div>
      {editing ? (
        <ItemDialog
          key={editing === "new" ? "new" : editing.catalog_item_id}
          item={editing === "new" ? null : editing}
          open
          onOpenChange={(o) => !o && setEditing(null)}
        />
      ) : null}
    </div>
  );
}
