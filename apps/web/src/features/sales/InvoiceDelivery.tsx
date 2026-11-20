//! Delivery on the invoice page: for an issued invoice with goods tracked in
//! stock, where delivery stands in words, each stock line with what was invoiced,
//! delivered, returned and is still to deliver, a Deliver goods action that issues
//! stock and posts cost of goods sold, and the deliveries so far, each of which can
//! be corrected by a return. Returned quantity is shown apart: a return restocks
//! the goods but never reopens the delivery state. An invoice with no such lines
//! shows nothing here.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  CircleCheck,
  CircleDashed,
  PackageCheck,
  PackageOpen,
  type LucideIcon,
} from "lucide-react";
import { DataCard } from "@finops/ui";
import { Badge, Button, Field, Input, InlineError, Skeleton } from "@finops/ui/primitives";

import { workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { queryError } from "../../lib/ui-hooks";
import { formatQty } from "../inventory/decimal";
import {
  dateError,
  today,
  useActiveWarehouses,
  useAttempt,
  useMovementDefaults,
} from "../inventory/movementData";
import {
  CannotMove,
  LocationField,
  MovementDialog,
  MovementNotice,
  PreviewPanel,
  SetupFailed,
  WarehouseField,
} from "../inventory/MovementParts";
import { WAREHOUSES_PATH } from "../inventory/warehouses";
import { DeliveryList, QuantityBoxes } from "./DeliveryParts";
import { DeliveryReturnDialog } from "./DeliveryReturnDialog";
import { salesRefusal } from "./errors";
import {
  fulfilInvoice,
  getInvoiceFulfilment,
  listDeliveries,
  salesKeys,
  type DeliveryRow,
  type FulfilmentState,
  type InvoiceFulfilment,
  type InvoiceStockLine,
} from "./salesApi";
import {
  chosenRows,
  deliveredSentence,
  fulfilmentWords,
  invoiceDeliverableLines,
  invoiceRows,
  quantityChecks,
  stateAfter,
  type Entries,
} from "./salesModel";

const STATE_ICONS: Record<FulfilmentState, LucideIcon> = {
  NOT_STARTED: CircleDashed,
  PARTIAL: PackageOpen,
  FULFILLED: PackageCheck,
  CANCELLED: CircleCheck,
};

function StateBadge({ state }: { state: FulfilmentState }): React.JSX.Element {
  const Icon = STATE_ICONS[state];
  return (
    <Badge tone={state === "FULFILLED" ? "success" : "neutral"} className="gap-1">
      <Icon aria-hidden="true" className="size-4 stroke-icon" />
      {fulfilmentWords(state)}
    </Badge>
  );
}

/** One quantity of a stock line, labelled on the stacked layout and announced
 * under the column headers. */
function Quantity({ label, value }: { label: string; value: string }): React.JSX.Element {
  return (
    <div className="flex items-baseline justify-between gap-3 @3xl:col-span-2 @3xl:justify-end">
      <span className="text-xs text-text-3 @3xl:sr-only">{label}</span>
      <span className="text-sm tabular-nums text-text wrap-anywhere">{value}</span>
    </div>
  );
}

const COLUMN_HEADS = ["Invoiced", "Delivered", "Returned", "To deliver"] as const;

function StockLines({ lines }: { lines: readonly InvoiceStockLine[] }): React.JSX.Element {
  return (
    <div className="@container flex flex-col">
      <div
        aria-hidden="true"
        className="hidden grid-cols-12 gap-3 border-b border-border pb-2 text-xs text-text-3 @3xl:grid"
      >
        <span className="col-span-4">Description</span>
        {COLUMN_HEADS.map((head) => (
          <span key={head} className="col-span-2 text-right">
            {head}
          </span>
        ))}
      </div>
      <ul aria-label="Goods to deliver" className="m-0 flex list-none flex-col p-0">
        {lines.map((line) => (
          <li
            key={line.line_id}
            className="grid grid-cols-1 gap-2 border-b border-border py-3 @3xl:grid-cols-12 @3xl:items-baseline @3xl:gap-3"
          >
            <div className="flex min-w-0 flex-col gap-1 @3xl:col-span-4">
              <span className="text-sm font-medium text-text">{line.description}</span>
              <span className="text-xs text-text-3">
                {[line.item_name, line.uom_code].filter(Boolean).join(" · ")}
              </span>
            </div>
            <Quantity label="Invoiced" value={line.quantity} />
            <Quantity label="Delivered" value={line.delivered_qty} />
            <Quantity label="Returned" value={line.returned_qty} />
            <Quantity label="To deliver" value={line.to_deliver} />
          </li>
        ))}
      </ul>
    </div>
  );
}

function InvoiceDeliverDialog({
  fulfilment,
  onOpenChange,
  onDone,
}: {
  fulfilment: InvoiceFulfilment;
  onOpenChange: (open: boolean) => void;
  onDone: (message: string) => void;
}): React.JSX.Element {
  const client = useQueryClient();
  const open = invoiceDeliverableLines(fulfilment.lines);
  const rows = invoiceRows(fulfilment.lines);
  const warehouses = useActiveWarehouses();
  const setup = useMovementDefaults();
  const [date, setDate] = useState(today);
  const [entries, setEntries] = useState<Entries>(() =>
    // Every line starts at what is still to deliver: the usual delivery is all of it.
    Object.fromEntries(rows.map((row) => [row.id, formatQty(row.ceiling)])),
  );
  const [warehouseId, setWarehouseId] = useState<string | null>(null);
  const [locationId, setLocationId] = useState<string | null>(null);
  const [submitted, setSubmitted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const attempt = useAttempt("inv-deliver");

  const active = warehouses.data?.items ?? [];
  const warehouse = warehouseId ?? (active.length === 1 ? (active[0]?.warehouse_id ?? null) : null);
  const chosen = chosenRows(rows, entries);
  const checks = quantityChecks(rows, entries);
  const warehouseError = warehouse ? null : "Choose the warehouse to deliver from.";
  const problems = [checks.lines, checks.quantities, warehouseError, dateError(date)].filter(
    Boolean,
  );
  const blocked = setup.settled && !setup.costingChosen;
  const noWarehouse = !warehouses.isPending && active.length === 0;
  const name = fulfilment.invoice_number ? `invoice ${fulfilment.invoice_number}` : "this invoice";

  const save = useMutation({
    mutationFn: () =>
      fulfilInvoice(
        {
          header_id: fulfilment.header_id,
          expected_fulfillment_version: fulfilment.fulfillment_version,
          state: stateAfter(fulfilment.lines, entries),
          warehouse_id: warehouse as string,
          location_id: locationId,
          delivery_date: date,
          book_id: fulfilment.book_id,
          lines: chosen.map(({ row, quantity }) => ({
            line_id: row.id,
            qty: formatQty(quantity),
          })),
        },
        attempt.key(),
      ),
    onSuccess: async (result) => {
      attempt.succeeded();
      await client.invalidateQueries({ queryKey: workspaceKeys.tenant() });
      onDone(deliveredSentence(result, "delivery"));
      onOpenChange(false);
    },
    onError: (reason) => {
      attempt.failed(reason);
      setError(salesRefusal(reason, "The goods could not be delivered. Nothing was recorded."));
    },
  });

  return (
    <MovementDialog
      title="Deliver goods"
      description={`Against ${name}. Each line leaves the warehouse at cost, and cost of goods sold is posted.`}
      formId="deliver-invoice-form"
      submitLabel="Deliver goods"
      pendingLabel="Delivering…"
      pending={save.isPending}
      submitDisabled={blocked || noWarehouse || setup.failed || open.length === 0}
      locked={attempt.unconfirmed}
      onOpenChange={attempt.close(onOpenChange)}
      error={error}
      onSubmit={() => {
        setSubmitted(true);
        setError(null);
        if (attempt.unconfirmed || problems.length === 0) save.mutate();
      }}
    >
      {setup.failed ? <SetupFailed onRetry={setup.retry} /> : null}
      {blocked ? (
        <CannotMove
          message="Stock cannot move until you choose how it is valued."
          actionLabel="Open warehouses"
          onAction={() => navigate(WAREHOUSES_PATH)}
        />
      ) : null}
      {noWarehouse ? (
        <CannotMove
          message="There is no active warehouse to deliver from."
          actionLabel="Open warehouses"
          onAction={() => navigate(WAREHOUSES_PATH)}
        />
      ) : null}
      {warehouses.isPending ? <Skeleton className="h-10 w-full" /> : null}
      <Field label="Delivered on" required error={submitted ? dateError(date) : null}>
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
      <QuantityBoxes
        rows={rows}
        entries={entries}
        showErrors={submitted}
        onChange={(id, text) => setEntries((current) => ({ ...current, [id]: text }))}
      />
      {submitted && checks.quantities ? (
        <p role="alert" className="m-0 text-sm text-danger">
          {checks.quantities}
        </p>
      ) : null}
      {submitted && checks.lines ? (
        <p role="alert" className="m-0 text-sm text-danger">
          {checks.lines}
        </p>
      ) : null}
      <WarehouseField
        label="Deliver from"
        warehouses={active}
        value={warehouse}
        onChange={(id) => {
          setWarehouseId(id);
          setLocationId(null);
        }}
        error={submitted ? warehouseError : null}
      />
      <LocationField warehouseId={warehouse} value={locationId} onChange={setLocationId} />
      {chosen.length > 0 ? (
        <PreviewPanel
          rows={[{ label: "Lines delivered", value: String(chosen.length) }]}
          note={`Stock leaves at its current cost. Cost of goods sold is posted on ${date}. ${
            stateAfter(fulfilment.lines, entries) === "FULFILLED"
              ? "This completes the delivery of the invoice."
              : "Some of the invoice is still to deliver afterwards."
          }`}
        />
      ) : null}
    </MovementDialog>
  );
}

/** The delivery section of an issued invoice's page. It appears only once the
 * invoice is known to have goods tracked in stock. */
export function InvoiceDeliveryPanel({ headerId }: { headerId: string }): React.JSX.Element | null {
  const fulfilment = useQuery({
    queryKey: salesKeys.invoice(headerId),
    staleTime: 0,
    queryFn: ({ signal }) => getInvoiceFulfilment(headerId, { signal }),
  });
  const deliveries = useQuery({
    queryKey: salesKeys.deliveries(headerId),
    staleTime: 0,
    enabled: fulfilment.data != null && fulfilment.data.lines.length > 0,
    queryFn: ({ signal }) => listDeliveries({ header_id: headerId }, { signal }),
  });
  const [delivering, setDelivering] = useState(false);
  const [returning, setReturning] = useState<DeliveryRow | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  // Most invoices have no goods tracked in stock, so nothing is shown (not even a
  // skeleton that would vanish) until the read says this one does.
  if (fulfilment.isPending) return null;
  if (fulfilment.error) {
    return (
      <DataCard title="Delivery">
        <InlineError
          message={queryError(fulfilment.error)}
          action={
            <Button size="compact" onClick={() => void fulfilment.refetch()}>
              Try again
            </Button>
          }
        />
      </DataCard>
    );
  }
  const data = fulfilment.data;
  if (!data || data.lines.length === 0) return null;
  const canDeliver =
    (data.state === "NOT_STARTED" || data.state === "PARTIAL") &&
    invoiceDeliverableLines(data.lines).length > 0;

  return (
    <DataCard title="Delivery">
      <div className="flex flex-col gap-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <StateBadge state={data.state} />
          {canDeliver ? (
            <Button variant="secondary" onClick={() => setDelivering(true)}>
              Deliver goods
            </Button>
          ) : null}
        </div>
        {notice ? <MovementNotice message={notice} onDismiss={() => setNotice(null)} /> : null}
        <StockLines lines={data.lines} />
        <div className="flex flex-col gap-2">
          <h3 className="m-0 text-lg font-medium text-text">Deliveries and returns</h3>
          {deliveries.isPending ? (
            <div role="status" aria-label="Loading the deliveries">
              <Skeleton className="h-11 w-full" />
            </div>
          ) : deliveries.error ? (
            <InlineError
              message={queryError(deliveries.error)}
              action={
                <Button size="compact" onClick={() => void deliveries.refetch()}>
                  Try again
                </Button>
              }
            />
          ) : (deliveries.data ?? []).length === 0 ? (
            <p className="m-0 text-sm text-text-2">Nothing has been delivered yet.</p>
          ) : (
            <DeliveryList deliveries={deliveries.data ?? []} returnable onReturn={setReturning} />
          )}
        </div>
      </div>
      {delivering ? (
        <InvoiceDeliverDialog
          fulfilment={data}
          onOpenChange={(open) => !open && setDelivering(false)}
          onDone={setNotice}
        />
      ) : null}
      {returning ? (
        <DeliveryReturnDialog
          delivery={returning}
          onOpenChange={(open) => !open && setReturning(null)}
          onDone={setNotice}
        />
      ) : null}
    </DataCard>
  );
}
