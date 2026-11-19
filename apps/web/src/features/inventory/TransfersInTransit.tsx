//! Transfers in transit: stock that has left one warehouse and has not arrived.
//! Each one can be received (all of it, or part) at the destination, or
//! cancelled, which sends whatever is still in transit back to the origin.
//! Cancelling cannot be undone, so it asks first in a dialog that names the
//! transfer.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Truck } from "lucide-react";
import { Button, EmptyState, Field, InlineError, Input, Skeleton } from "@finops/ui/primitives";

import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { listTransfers, type TransferRow } from "../../lib/workbench";
import type { StockItem } from "../suite/api";
import { compare, formatQty, parseDec, sub, type Dec } from "./decimal";
import { refusalSentence } from "./errors";
import { itemName, useItemNames } from "./items";
import { dateError, today, useAttempt, useMovementDefaults } from "./movementData";
import { parseQuantity, quantityError } from "./movementModel";
import { MovementDialog, PreviewPanel } from "./MovementParts";
import { cancelTransfer, receiveTransfer } from "./stockApi";
import { useWarehouseNames, warehouseName } from "./warehouses";

/** What is still in transit: shipped less received less sent back. */
function inTransit(transfer: TransferRow): Dec | null {
  const shipped = parseDec(transfer.qty_shipped, 12);
  const received = parseDec(transfer.qty_received, 12);
  const returned = parseDec(transfer.qty_returned, 12);
  return shipped && received && returned ? sub(sub(shipped, received), returned) : null;
}

function unitOf(names: Map<string, StockItem>, id: string): string {
  return names.get(id)?.base_uom ?? "";
}

export function TransfersInTransit({
  itemId,
  onDone,
}: {
  /** Limit the list to one item. */
  itemId?: string;
  onDone: (message: string) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const items = useItemNames();
  const warehouses = useWarehouseNames();
  const [receiving, setReceiving] = useState<TransferRow | null>(null);
  const [cancelling, setCancelling] = useState<TransferRow | null>(null);
  const transfers = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "inv-transit", itemId ?? "all"],
    staleTime: stale.accounts,
    queryFn: ({ signal }) =>
      listTransfers({ item_id: itemId, state: "IN_TRANSIT", limit: 100 }, { signal }),
  });
  const rows = transfers.data?.items ?? [];

  return (
    <section aria-label="Transfers in transit" className="flex flex-col gap-3">
      <h2 className="m-0 text-xl font-semibold text-text">In transit</h2>
      {transfers.isPending ? (
        <div role="status" aria-label="Loading transfers" className="flex flex-col gap-2">
          <Skeleton className="h-11 w-full" />
          <Skeleton className="h-11 w-full" />
        </div>
      ) : transfers.error ? (
        <InlineError
          message={queryError(transfers.error)}
          action={
            <Button size="compact" onClick={() => void transfers.refetch()}>
              Try again
            </Button>
          }
        />
      ) : rows.length === 0 ? (
        <EmptyState message="Nothing is in transit. Move stock to send it to another warehouse." />
      ) : (
        <ul aria-label="Transfers in transit" className="m-0 flex list-none flex-col p-0">
          {rows.map((transfer) => {
            const left = inTransit(transfer);
            const unit = unitOf(items, transfer.item_id);
            const what = itemName(items, transfer.item_id);
            const route = `${warehouseName(warehouses, transfer.from_warehouse_id)} to ${warehouseName(warehouses, transfer.to_warehouse_id)}`;
            return (
              <li
                key={transfer.transfer_id}
                className="flex flex-wrap items-center justify-between gap-3 border-b border-border py-3 last:border-b-0"
              >
                <div className="flex min-w-0 items-start gap-3">
                  <Truck
                    aria-hidden="true"
                    className="mt-1 size-4 shrink-0 stroke-icon text-text-2"
                  />
                  <div className="flex min-w-0 flex-col gap-1">
                    <span className="text-sm font-medium text-text">
                      <span className="tabular-nums">{left ? formatQty(left) : ""}</span> {unit} of{" "}
                      {what}
                    </span>
                    <span className="text-xs text-text-3">
                      {route} · In transit since{" "}
                      <span className="tabular-nums">{transfer.dispatch_date ?? ""}</span>
                    </span>
                  </div>
                </div>
                <div className="flex flex-wrap items-center gap-2">
                  <Button
                    size="compact"
                    variant="secondary"
                    aria-label={`Receive ${what}, ${route}`}
                    onClick={() => setReceiving(transfer)}
                  >
                    Receive
                  </Button>
                  <Button
                    size="compact"
                    variant="destructive"
                    aria-label={`Cancel the transfer of ${what}, ${route}`}
                    onClick={() => setCancelling(transfer)}
                  >
                    Cancel transfer
                  </Button>
                </div>
              </li>
            );
          })}
        </ul>
      )}
      {receiving ? (
        <ReceiveTransferDialog
          key={receiving.transfer_id}
          transfer={receiving}
          unit={unitOf(items, receiving.item_id)}
          what={itemName(items, receiving.item_id)}
          to={warehouseName(warehouses, receiving.to_warehouse_id)}
          onOpenChange={(open) => !open && setReceiving(null)}
          onDone={onDone}
        />
      ) : null}
      {cancelling ? (
        <CancelTransferDialog
          key={cancelling.transfer_id}
          transfer={cancelling}
          unit={unitOf(items, cancelling.item_id)}
          what={itemName(items, cancelling.item_id)}
          from={warehouseName(warehouses, cancelling.from_warehouse_id)}
          onOpenChange={(open) => !open && setCancelling(null)}
          onDone={onDone}
        />
      ) : null}
    </section>
  );
}

function ReceiveTransferDialog({
  transfer,
  unit,
  what,
  to,
  onOpenChange,
  onDone,
}: {
  transfer: TransferRow;
  unit: string;
  what: string;
  to: string;
  onOpenChange: (open: boolean) => void;
  onDone: (message: string) => void;
}): React.JSX.Element {
  const client = useQueryClient();
  const setup = useMovementDefaults();
  const left = inTransit(transfer);
  const [qty, setQty] = useState(left ? formatQty(left) : "");
  const [date, setDate] = useState(today);
  const [submitted, setSubmitted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const attempt = useAttempt("transfer-receive");
  const quantity = parseQuantity(qty);
  const tooMuch = quantity && left ? compare(quantity, left) > 0 : false;
  const errors = {
    qty:
      quantityError(qty) ??
      (tooMuch && left ? `Only ${formatQty(left)} ${unit} is still in transit.` : null),
    date: dateError(date),
  };
  const invalid = Object.values(errors).some(Boolean);
  const remaining = quantity && left && !tooMuch ? sub(left, quantity) : null;

  const save = useMutation({
    mutationFn: () =>
      receiveTransfer(
        {
          transfer_id: transfer.transfer_id,
          // All of what is left is received without naming a quantity, so a
          // partial receipt elsewhere cannot make this one over-receive.
          qty:
            left && quantity && compare(quantity, left) === 0 ? null : formatQty(quantity as Dec),
          receive_date: date,
        },
        attempt.key(),
        setup.bookId,
      ),
    onSuccess: async () => {
      attempt.succeeded();
      await client.invalidateQueries({ queryKey: workspaceKeys.tenant() });
      onDone(`Received ${formatQty(quantity as Dec)} ${unit} of ${what} at ${to}.`);
      onOpenChange(false);
    },
    onError: (reason) => {
      attempt.failed(reason);
      setError(refusalSentence(reason, "The stock could not be received. Nothing was recorded."));
    },
  });

  return (
    <MovementDialog
      title="Receive transferred stock"
      description={`${what}, arriving at ${to}.`}
      formId="receive-transfer-form"
      submitLabel="Receive stock"
      pendingLabel="Receiving…"
      pending={save.isPending}
      locked={attempt.unconfirmed}
      onOpenChange={attempt.close(onOpenChange)}
      error={error}
      onSubmit={() => {
        setSubmitted(true);
        setError(null);
        if (attempt.unconfirmed || !invalid) save.mutate();
      }}
    >
      <Field
        label={unit ? `Quantity received (${unit})` : "Quantity received"}
        required
        help={
          left
            ? `${formatQty(left)} ${unit} is in transit. Receive part of it now and the rest later.`
            : undefined
        }
        error={submitted ? errors.qty : null}
      >
        {(c) => (
          <Input
            {...c}
            value={qty}
            inputMode="decimal"
            autoComplete="off"
            className="tabular-nums"
            onChange={(e) => setQty(e.target.value)}
          />
        )}
      </Field>
      <Field label="Received on" required error={submitted ? errors.date : null}>
        {(c) => (
          <Input
            {...c}
            type="date"
            value={date}
            className="tabular-nums"
            onChange={(e) => setDate(e.target.value)}
          />
        )}
      </Field>
      {remaining && quantity ? (
        <PreviewPanel
          rows={[
            { label: `Arrives at ${to}`, value: `${formatQty(quantity)} ${unit}` },
            { label: "Still in transit", value: `${formatQty(remaining)} ${unit}` },
          ]}
        />
      ) : null}
    </MovementDialog>
  );
}

function CancelTransferDialog({
  transfer,
  unit,
  what,
  from,
  onOpenChange,
  onDone,
}: {
  transfer: TransferRow;
  unit: string;
  what: string;
  from: string;
  onOpenChange: (open: boolean) => void;
  onDone: (message: string) => void;
}): React.JSX.Element {
  const client = useQueryClient();
  const setup = useMovementDefaults();
  const left = inTransit(transfer);
  const [error, setError] = useState<string | null>(null);
  const attempt = useAttempt("transfer-cancel");
  const save = useMutation({
    mutationFn: () =>
      cancelTransfer(
        { transfer_id: transfer.transfer_id, cancel_date: today() },
        attempt.key(),
        setup.bookId,
      ),
    onSuccess: async () => {
      attempt.succeeded();
      await client.invalidateQueries({ queryKey: workspaceKeys.tenant() });
      onDone(`Cancelled. ${left ? formatQty(left) : ""} ${unit} of ${what} went back to ${from}.`);
      onOpenChange(false);
    },
    onError: (reason) => {
      attempt.failed(reason);
      setError(
        refusalSentence(reason, "The transfer could not be cancelled. Nothing was recorded."),
      );
    },
  });

  return (
    <MovementDialog
      title={`Cancel the transfer of ${what}?`}
      description={
        left ? `${formatQty(left)} ${unit} is still in transit from ${from}.` : undefined
      }
      formId="cancel-transfer-form"
      submitLabel="Cancel transfer"
      submitVariant="destructive-confirm"
      pending={save.isPending}
      pendingLabel="Cancelling…"
      onOpenChange={attempt.close(onOpenChange)}
      error={error}
      dismissAction={
        <Button
          variant="secondary"
          disabled={save.isPending}
          onClick={() => attempt.close(onOpenChange)(false)}
        >
          Keep transfer
        </Button>
      }
      onSubmit={() => {
        setError(null);
        save.mutate();
      }}
    >
      <p className="m-0 text-sm text-text-2">
        This cannot be undone. What is still in transit goes back to {from}. Anything already
        received stays where it arrived.
      </p>
    </MovementDialog>
  );
}
