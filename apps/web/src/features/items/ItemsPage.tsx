//! The item master: what you sell and buy, with its HSN or SAC code, tax
//! category and, for goods, the stock item it is tracked as.

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Plus } from "@finops/ui/icons";
import { PageHeader } from "@finops/ui";
import {
  Badge,
  Button,
  ChoiceTiles,
  EmptyState,
  IconChip,
  Input,
  InlineError,
  Skeleton,
} from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { listCatalogItems, suiteKeys, type CatalogItem } from "../suite/api";
import { stale } from "../../lib/query";
import { queryError } from "../../lib/ui-hooks";
import { useDebouncedValue } from "../inventory/items";
import { useNewParam } from "../../lib/new-param";
import { ItemDialog } from "./ItemDialog";
import { itemDetail } from "./itemModel";
import { UnclassifiedList, useUnclassified } from "./Unclassified";
import { useIndia } from "../india/useIndia";

export function ItemsPage(): React.JSX.Element {
  const [search, setSearch] = useState("");
  const q = useDebouncedValue(search.trim());
  const [editing, setEditing] = useState<CatalogItem | "new" | null>(null);
  useNewParam(() => setEditing("new"));
  const items = useQuery({
    queryKey: suiteKeys.catalog(q),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listCatalogItems({ q: q || undefined, limit: 100 }, { signal }),
  });
  const rows = items.data?.items ?? [];
  const india = useIndia();
  const [show, setShow] = useState<"all" | "unclassified">("all");
  const missing = useUnclassified(india.visible);
  const count = missing.data?.items.length ?? 0;
  const unclassified = india.visible && show === "unclassified";

  return (
    <div className="lm-page">
      <PageHeader
        title="Items"
        actions={
          <HeaderAction icon={Plus} label="New item" primary onClick={() => setEditing("new")} />
        }
      />
      <div className="mt-4 flex max-w-reading flex-col gap-4 px-2">
        {count > 0 || unclassified ? (
          <ChoiceTiles<"all" | "unclassified">
            layout="bar"
            label="Which items"
            value={show}
            onChange={setShow}
            options={[
              { value: "all", label: "All items", icon: "package" },
              {
                value: "unclassified",
                label: `Unclassified (${count}${missing.data?.truncated ? "+" : ""})`,
                icon: "tax",
              },
            ]}
            className="grid-cols-2 md:grid-cols-2 lg:grid-cols-2"
          />
        ) : null}
        {unclassified ? null : rows.length > 0 || q || items.isPending ? (
          <Input
            aria-label="Search items"
            placeholder="Search by name or code"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
        ) : null}
        {unclassified ? (
          <UnclassifiedList />
        ) : items.isPending ? (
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
            icon={q ? "search" : "package"}
            message={q ? "No items match that search." : "No items yet."}
          />
        ) : (
          <ul aria-label="Items" className="m-0 flex list-none flex-col p-0">
            {rows.map((item) => (
              <li
                key={item.catalog_item_id}
                className="flex min-h-11 flex-wrap items-center justify-between gap-3 border-b border-border py-3 last:border-b-0"
              >
                <div className="flex min-w-0 items-center gap-3">
                  {/* A service, goods counted in stock, or goods that are not. */}
                  <IconChip
                    icon={
                      item.item_kind === "SERVICE"
                        ? "tool"
                        : item.inv_item_id
                          ? "inventory"
                          : "package"
                    }
                    size="sm"
                  />
                  <div className="flex min-w-0 flex-col gap-1">
                    <span className="text-sm font-medium text-text">{item.label}</span>
                    <span className="text-xs text-text-3">{itemDetail(item)}</span>
                  </div>
                </div>
                <div className="flex items-center gap-2">
                  {item.status === "ACTIVE" ? null : <Badge tone="neutral">Inactive</Badge>}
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
