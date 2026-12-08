//! The reorder list on the Turnaround page: every item and warehouse whose
//! projected available quantity is at or below its reorder point, with how much
//! to order, who from and at what approved price. Each row offers "Draft
//! purchase order", which opens the new-order form filled in for the person to
//! review and save. Rules that could not be judged are listed after, each with
//! what to do. Rows stack below the page's own width, as columns above it.

import { useState } from "react";
import { CircleAlert, FilePlus, Plus } from "@finops/ui/icons";
import { Button, EmptyState, IconChip, InlineError, Skeleton } from "@finops/ui/primitives";

import { navigate } from "../../lib/router";
import { queryError } from "../../lib/ui-hooks";
import { PurchaseOrderDialog } from "../purchases/PurchaseOrderDialog";
import type { PurchaseOrderPrefill } from "../purchases/orderModel";
import { orderPath } from "../purchases/purchasePaths";
import { listCatalogItems } from "../suite/api";
import { QTY_SCALE, formatQty, parseDec, sign } from "./decimal";
import type { ReorderException, ReorderLine, ReorderSuggestions } from "./turnaroundApi";
import {
  daysText,
  exceptionSentence,
  projectionSentence,
  reorderPrefill,
  suggestionText,
} from "./turnaroundModel";
import { formatAmount } from "@finops/api-client";

const qty = (text: string): string => {
  const parsed = parseDec(text, QTY_SCALE, true);
  return parsed ? formatQty(parsed) : text;
};

function Figure({
  label,
  children,
  className,
}: {
  label: string;
  children: React.ReactNode;
  className?: string;
}): React.JSX.Element {
  return (
    <div
      className={`flex items-baseline justify-between gap-3 @3xl:block @3xl:text-right ${className ?? ""}`}
    >
      <span className="text-xs text-text-3 @3xl:sr-only">{label}</span>
      <span className="text-sm tabular-nums text-text">{children}</span>
    </div>
  );
}

function vendorLine(line: ReorderLine): string {
  if (!line.preferred_vendor_party_id) return "No preferred vendor";
  const vendor = line.vendor_name ?? "The preferred vendor";
  const price = line.last_price
    ? `approved price ${formatAmount(line.last_price, line.currency)}`
    : "no approved price";
  return `${vendor} · ${price} · lead time ${daysText(String(line.lead_time_days))}`;
}

function SuggestionRow({
  line,
  onDraft,
  busy,
  problem,
}: {
  line: ReorderLine;
  onDraft: (line: ReorderLine) => void;
  busy: boolean;
  problem: string | null;
}): React.JSX.Element {
  const projected = parseDec(line.projected, QTY_SCALE, true);
  const out = projected != null && sign(projected) <= 0;
  return (
    <li className="flex flex-col gap-2 border-b border-border py-3">
      <div className="grid grid-cols-1 gap-3 @3xl:grid-cols-12 @3xl:items-center">
        <div className="flex min-w-0 items-center gap-3 @3xl:col-span-4">
          {/* Running out reads differently from merely low. */}
          <IconChip icon={out ? "warning" : "package"} size="sm" tone={out ? "danger" : "accent"} />
          <div className="flex min-w-0 flex-col gap-1">
            <span className="text-sm font-medium text-text">{line.item_name}</span>
            <span className="text-xs text-text-3">
              {line.sku} · {line.warehouse_name}
            </span>
          </div>
        </div>
        <Figure label="Projected available" className="@3xl:col-span-2">
          {qty(line.projected)} {line.uom}
        </Figure>
        <Figure label="Reorder point" className="@3xl:col-span-2">
          {qty(line.reorder_point)} {line.uom}
        </Figure>
        <Figure label="Suggested order" className="@3xl:col-span-2">
          <span className="font-medium">{suggestionText(line)}</span>
        </Figure>
        <div className="@3xl:col-span-2 @3xl:text-right">
          <Button
            variant="secondary"
            size="compact"
            disabled={busy}
            aria-label={`Draft purchase order for ${line.item_name} at ${line.warehouse_name}`}
            onClick={() => onDraft(line)}
          >
            <FilePlus aria-hidden="true" />
            {busy ? "Opening…" : "Draft purchase order"}
          </Button>
        </div>
      </div>
      <p className="m-0 text-xs text-text-3">{projectionSentence(line)}</p>
      <p className="m-0 text-xs text-text-3">{vendorLine(line)}</p>
      {problem ? <InlineError message={problem} /> : null}
    </li>
  );
}

function ExceptionRow({ exception }: { exception: ReorderException }): React.JSX.Element {
  return (
    <li className="flex items-start gap-2 border-b border-border py-3 text-sm text-text-2">
      <CircleAlert aria-hidden="true" className="mt-1 size-4 shrink-0 stroke-icon" />
      <span>
        <span className="font-medium text-text">
          {exception.item_name} at {exception.warehouse_name}
        </span>{" "}
        cannot be judged. {exceptionSentence(exception)}
      </span>
    </li>
  );
}

export function ReorderList({
  data,
  loading,
  error,
  onRetry,
}: {
  data: ReorderSuggestions | undefined;
  loading: boolean;
  error: unknown;
  onRetry: () => void;
}): React.JSX.Element {
  const [prefill, setPrefill] = useState<PurchaseOrderPrefill | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [problem, setProblem] = useState<{ key: string; message: string } | null>(null);
  const rowKey = (line: ReorderLine) => `${line.item_id}:${line.warehouse_id}`;

  const draft = async (line: ReorderLine) => {
    const key = rowKey(line);
    setBusy(key);
    setProblem(null);
    try {
      const page = await listCatalogItems({ q: line.sku, status: "ACTIVE", limit: 25 });
      const catalog = page.items.find((item) => item.inv_item_id === line.item_id);
      if (!catalog) {
        setProblem({
          key,
          message: `${line.item_name} is not in your item list as an active stock item, so it cannot go on an order. Add it under Items and track its stock.`,
        });
        return;
      }
      setPrefill(reorderPrefill(line, catalog));
    } catch (reason) {
      setProblem({
        key,
        message: `The order could not be opened. ${queryError(reason)}`,
      });
    } finally {
      setBusy(null);
    }
  };

  if (loading) {
    return (
      <div role="status" aria-label="Loading the reorder list" className="flex flex-col gap-2">
        <Skeleton className="h-11 w-full" />
        <Skeleton className="h-11 w-full" />
      </div>
    );
  }
  if (error) {
    return (
      <InlineError
        message={`The reorder list could not be loaded. ${queryError(error)}`}
        action={
          <Button size="compact" onClick={onRetry}>
            Try again
          </Button>
        }
      />
    );
  }
  const items = data?.items ?? [];
  const exceptions = data?.exceptions ?? [];
  return (
    <div className="@container flex flex-col">
      {items.length === 0 ? (
        <EmptyState
          icon="success"
          message="Nothing to reorder."
          action={
            <Button variant="secondary" onClick={() => navigate("/app/tools/inventory")}>
              <Plus aria-hidden="true" />
              Set a reorder rule
            </Button>
          }
        />
      ) : (
        <>
          <div
            aria-hidden="true"
            className="hidden grid-cols-12 gap-3 border-b border-border px-0 pb-2 text-xs text-text-3 @3xl:grid"
          >
            <span className="col-span-4">Item</span>
            <span className="col-span-2 text-right">Projected</span>
            <span className="col-span-2 text-right">Reorder point</span>
            <span className="col-span-2 text-right">Suggested</span>
            <span className="col-span-2" />
          </div>
          <ul aria-label="Items to reorder" className="m-0 flex list-none flex-col p-0">
            {items.map((line) => (
              <SuggestionRow
                key={rowKey(line)}
                line={line}
                onDraft={(l) => void draft(l)}
                busy={busy === rowKey(line)}
                problem={problem?.key === rowKey(line) ? problem.message : null}
              />
            ))}
          </ul>
        </>
      )}
      {exceptions.length > 0 ? (
        <ul aria-label="Rules that could not be judged" className="m-0 flex list-none flex-col p-0">
          {exceptions.map((exception) => (
            <ExceptionRow
              key={`${exception.item_id}:${exception.warehouse_id}`}
              exception={exception}
            />
          ))}
        </ul>
      ) : null}
      {prefill ? (
        <PurchaseOrderDialog
          open
          prefill={prefill}
          onOpenChange={(open) => !open && setPrefill(null)}
          onCreated={(poId) => navigate(orderPath(poId))}
        />
      ) : null}
    </div>
  );
}
