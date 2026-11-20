//! The reorder rule section of the item page: one rule per warehouse, each with
//! where the item stands against it today, and the dialogs to add, change and
//! remove a rule. A rule whose open orders are in a unit the item has no
//! conversion for is shown with that problem, not skipped.

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { CircleAlert, CircleCheck } from "lucide-react";
import { Button, EmptyState, InlineError, Skeleton } from "@finops/ui/primitives";

import { stale } from "../../lib/query";
import { queryError } from "../../lib/ui-hooks";
import { ReorderRuleDialog, RemoveRuleDialog, type RuleItem } from "./ReorderRuleDialogs";
import { getReorderSuggestions, turnaroundKeys, type ReorderLine } from "./turnaroundApi";
import {
  exceptionSentence,
  projectionSentence,
  ruleSentence,
  suggestionText,
} from "./turnaroundModel";
import { listWarehouses, stockKeys } from "./stockApi";

type Dialog = { kind: "add" } | { kind: "change" | "remove"; rule: ReorderLine };

function Standing({ line }: { line: ReorderLine }): React.JSX.Element {
  return line.due ? (
    <p className="m-0 flex items-start gap-2 text-sm font-medium text-text">
      <CircleAlert aria-hidden="true" className="mt-1 size-4 shrink-0 stroke-icon" />
      <span>At or below the reorder point. {suggestionText(line)}.</span>
    </p>
  ) : (
    <p className="m-0 flex items-start gap-2 text-sm text-text-2">
      <CircleCheck aria-hidden="true" className="mt-1 size-4 shrink-0 stroke-icon" />
      <span>Above the reorder point.</span>
    </p>
  );
}

export function ReorderRules({ item }: { item: RuleItem }): React.JSX.Element {
  const rules = useQuery({
    queryKey: turnaroundKeys.suggestions({ item_id: item.item_id, dueOnly: false }),
    staleTime: stale.overview,
    queryFn: ({ signal }) =>
      getReorderSuggestions({ item_id: item.item_id, due_only: false }, { signal }),
  });
  const active = useQuery({
    queryKey: stockKeys.warehouses("ACTIVE"),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listWarehouses({ lifecycle: "ACTIVE", limit: 200 }, { signal }),
  });
  const [dialog, setDialog] = useState<Dialog | null>(null);

  const lines = rules.data?.items ?? [];
  const exceptions = rules.data?.exceptions ?? [];
  const taken = new Set([
    ...lines.map((l) => l.warehouse_id),
    ...exceptions.map((e) => e.warehouse_id),
  ]);
  const free = (active.data?.items ?? [])
    .filter((w) => !taken.has(w.warehouse_id))
    .map((w) => ({ warehouse_id: w.warehouse_id, name: w.name }));
  const canAdd = free.length > 0;
  const none = rules.isSuccess && lines.length === 0 && exceptions.length === 0;
  const add = (
    <Button variant="secondary" disabled={!canAdd} onClick={() => setDialog({ kind: "add" })}>
      Add a reorder rule
    </Button>
  );

  return (
    <section aria-labelledby="reorder-rules-heading" className="flex flex-col gap-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="flex flex-col gap-1">
          <h2 id="reorder-rules-heading" className="m-0 text-xl font-semibold text-text">
            Reorder rules
          </h2>
          <p className="m-0 text-sm text-text-2">
            When the projected quantity at a warehouse falls to the reorder point, this item is
            listed on the Turnaround page with a quantity to order.
          </p>
        </div>
        {!none ? add : null}
      </div>
      {rules.isPending ? (
        <div role="status" aria-label="Loading reorder rules" className="flex flex-col gap-2">
          <Skeleton className="h-11 w-full" />
        </div>
      ) : rules.error ? (
        <InlineError
          message={`Reorder rules could not be loaded. ${queryError(rules.error)}`}
          action={
            <Button size="compact" onClick={() => void rules.refetch()}>
              Try again
            </Button>
          }
        />
      ) : none ? (
        <EmptyState
          message="No reorder rules for this item yet. Add one to be told when stock runs low."
          action={add}
        />
      ) : (
        <ul aria-label="Reorder rules" className="m-0 flex list-none flex-col p-0">
          {lines.map((line) => (
            <li key={line.warehouse_id} className="flex flex-col gap-2 border-b border-border py-3">
              <div className="flex flex-wrap items-center justify-between gap-3">
                <span className="text-sm font-medium text-text">{line.warehouse_name}</span>
                <div className="flex flex-wrap items-center gap-2">
                  <Button
                    size="compact"
                    variant="secondary"
                    aria-label={`Change the reorder rule at ${line.warehouse_name}`}
                    onClick={() => setDialog({ kind: "change", rule: line })}
                  >
                    Change
                  </Button>
                  <Button
                    size="compact"
                    variant="destructive"
                    aria-label={`Remove the reorder rule at ${line.warehouse_name}`}
                    onClick={() => setDialog({ kind: "remove", rule: line })}
                  >
                    Remove
                  </Button>
                </div>
              </div>
              <Standing line={line} />
              <p className="m-0 text-xs text-text-3">{ruleSentence(line)}</p>
              <p className="m-0 text-xs text-text-3">
                Projected available {line.projected} {line.uom}: {projectionSentence(line)}
              </p>
            </li>
          ))}
          {exceptions.map((exception) => (
            <li
              key={exception.warehouse_id}
              className="flex items-start gap-2 border-b border-border py-3 text-sm text-text-2"
            >
              <CircleAlert aria-hidden="true" className="mt-1 size-4 shrink-0 stroke-icon" />
              <span>
                <span className="font-medium text-text">{exception.warehouse_name}</span> cannot be
                judged. {exceptionSentence(exception)}
              </span>
            </li>
          ))}
        </ul>
      )}
      {active.error ? (
        <InlineError message={`Warehouses could not be loaded. ${queryError(active.error)}`} />
      ) : null}
      {dialog?.kind === "add" ? (
        <ReorderRuleDialog
          open
          item={item}
          existing={null}
          warehouses={free}
          onOpenChange={(open) => !open && setDialog(null)}
        />
      ) : null}
      {dialog?.kind === "change" ? (
        <ReorderRuleDialog
          key={dialog.rule.warehouse_id}
          open
          item={item}
          existing={dialog.rule}
          warehouses={[]}
          onOpenChange={(open) => !open && setDialog(null)}
        />
      ) : null}
      {dialog?.kind === "remove" ? (
        <RemoveRuleDialog
          key={dialog.rule.warehouse_id}
          open
          item={item}
          rule={dialog.rule}
          onOpenChange={(open) => !open && setDialog(null)}
        />
      ) : null}
    </section>
  );
}
