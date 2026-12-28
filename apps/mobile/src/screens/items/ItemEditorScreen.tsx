//! One item: a new one is asked for a step at a time, one that exists is a page
//! of its parts. The code is the item's key, so it cannot change once the item
//! exists. Goods can be tracked in stock from here.

import React, { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { useLocalSearchParams, useRouter } from "expo-router";
import {
  Button,
  CardShell,
  EmptyState,
  ErrorState,
  FormField,
  Notice,
  Segmented,
} from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import { RecordSkeleton } from "../../components/skeletons";
import { askRoute } from "../../lib/ask-context";
import { findCatalogItem, suiteKeys, type CatalogItem } from "../../lib/items";
import { stale } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  DescriptionField,
  KINDS,
  NameAndCode,
  PriceFields,
  StockFields,
  TaxFields,
  useItemForm,
  type ItemKind,
} from "./item-form";
import { NewItemWizard } from "./NewItemWizard";

function ItemPage({ item }: { item: CatalogItem }): React.JSX.Element {
  const form = useItemForm(item);
  return (
    <>
      <CardShell title="Details">
        <NameAndCode form={form} />
        <FormField label="Kind">
          <Segmented<ItemKind>
            value={form.kind}
            onChange={(kind) => form.set({ kind })}
            options={[...KINDS]}
          />
        </FormField>
        <DescriptionField form={form} />
      </CardShell>
      <CardShell title="Price">
        <PriceFields form={form} />
      </CardShell>
      <CardShell title="Tax">
        <TaxFields form={form} />
      </CardShell>
      {form.kind === "GOOD" ? (
        <CardShell title="Stock">
          <StockFields form={form} />
        </CardShell>
      ) : null}
      {form.problem ? (
        <Notice
          tone={form.unlinked ? "warning" : "danger"}
          action={
            form.unlinked ? (
              <Button
                variant="secondary"
                size="sm"
                loading={form.saving}
                onPress={form.link}
              >
                Link
              </Button>
            ) : undefined
          }
        >
          {form.problem}
        </Notice>
      ) : null}
      {form.maySave ? (
        <Button
          block
          size="lg"
          loading={form.saving}
          disabled={form.saving || form.unlinked}
          onPress={() => form.submit()}
        >
          Save
        </Button>
      ) : null}
    </>
  );
}

function ItemRecord({ id }: { id: string }): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  // Reloading starts the form again from what the server holds.
  const [generation, setGeneration] = useState(0);
  const item = useQuery({
    queryKey: suiteKeys(tenant).catalogItem(id),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => findCatalogItem(id, { signal }),
  });
  const reload = async () => {
    await item.refetch();
    setGeneration((g) => g + 1);
  };
  const found = item.data;

  return (
    <ScreenShell
      route="/items"
      title="Edit item"
      headerActions={[
        ...(found
          ? [
              {
                icon: "sparkles" as const,
                label: `Ask Copilot about ${found.label}`,
                onPress: () =>
                  router.push(
                    askRoute({
                      kind: "item",
                      id: found.catalog_item_id,
                      label: found.label,
                    }) as never,
                  ),
              },
            ]
          : []),
        {
          icon: "refresh" as const,
          label: "Refresh",
          onPress: () => void reload(),
        },
      ]}
    >
      {item.isPending ? (
        <RecordSkeleton label="Loading item" />
      ) : item.error ? (
        <ErrorState
          title="The item could not be loaded"
          body={queryError(item.error)}
          onRetry={() => void item.refetch()}
        />
      ) : !found ? (
        <EmptyState icon="package" title="Item not found." />
      ) : (
        <ItemPage key={`${id}-${generation}`} item={found} />
      )}
    </ScreenShell>
  );
}

export function ItemEditorScreen(): React.JSX.Element {
  const { id } = useLocalSearchParams<{ id: string }>();
  return !id || id === "new" ? <NewItemWizard /> : <ItemRecord id={id} />;
}
