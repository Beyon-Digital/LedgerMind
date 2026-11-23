//! New sales order, or the edit of a draft: a customer, dates, an optional
//! reference, an optional warehouse (needed to reserve stock) and lines. Saving
//! runs `sales.order.create` or `sales.order.update`, which keeps a draft; the
//! person confirms it from the order page. Orders are in the books' own currency.
//! The total is worked out here in exact decimals that follow the server's
//! rounding, and the server's own total is what the order page shows afterwards.

import { useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Plus, X } from "lucide-react";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  EntityPicker,
  Field,
  InlineError,
  Input,
  Select,
  Textarea,
  type PickerItem,
} from "@finops/ui/primitives";

import { usePrimaryBook } from "../../lib/finance";
import { getPreferences } from "../../lib/preferences";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { formatMoney } from "../inventory/decimal";
import { isOutcomeUnknown } from "../inventory/errors";
import { today, useActiveWarehouses } from "../inventory/movementData";
import { newAttemptKey } from "../suite/api";
import { ItemPicker } from "../suite/ItemPicker";
import { salesRefusal } from "./errors";
import {
  createSalesOrder,
  salesKeys,
  searchCustomers,
  updateSalesOrder,
  type SalesOrderDetail,
} from "./salesApi";
import {
  MEMO_MAX,
  ORDER_REF_MAX,
  blankLine,
  hasErrors,
  lineAmount,
  lineValuesOf,
  orderTotal,
  toOrderInput,
  validateOrder,
  withItem,
  type LineValues,
  type OrderValues,
} from "./salesModel";

const NO_WAREHOUSE = "none";

interface Props {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Called with the order's id once it is saved. */
  onSaved: (orderId: string) => void;
  /** The draft being changed; without it the dialog makes a new order. */
  draft?: SalesOrderDetail;
}

export function SalesOrderDialog({ open, onOpenChange, onSaved, draft }: Props): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const book = usePrimaryBook();
  const warehouses = useActiveWarehouses();
  const prefs = useQuery({
    queryKey: workspaceKeys.preferences(tenant),
    queryFn: ({ signal }) => getPreferences({ signal }),
    staleTime: stale.accounts,
  });
  const rowIds = useRef(0);
  const nextLine = () => blankLine(rowIds.current++);
  const editing = draft !== undefined;
  const [customer, setCustomer] = useState<PickerItem | null>(
    draft?.customer_name ? { id: draft.party_id, label: draft.customer_name } : null,
  );
  const [orderDate, setOrderDate] = useState(draft?.order_date ?? today());
  const [requestedDate, setRequestedDate] = useState(draft?.requested_date ?? "");
  const [reference, setReference] = useState(draft?.order_ref ?? "");
  const [warehouse, setWarehouse] = useState<string | null>(draft?.warehouse_id ?? null);
  const [reserveStock, setReserveStock] = useState(draft?.reserve_stock ?? false);
  const [memo, setMemo] = useState(draft?.memo ?? "");
  const [lines, setLines] = useState<LineValues[]>(() =>
    draft && draft.lines.length > 0
      ? draft.lines.map((line) => lineValuesOf(line, rowIds.current++))
      : [nextLine()],
  );
  const [submitted, setSubmitted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  /** The command may or may not have been recorded; the form then waits for the
   * same submit rather than letting the person change what was sent. */
  const [unknown, setUnknown] = useState(false);
  const key = useRef(newAttemptKey(editing ? "so-update" : "so-create"));

  const currency = prefs.data?.base_currency ?? null;
  const values: OrderValues = {
    customer,
    orderDate,
    requestedDate,
    reference,
    warehouse,
    reserveStock,
    memo,
    lines,
  };
  const errors = validateOrder(values);
  const bookId = book.data ?? null;
  const noBook = !book.isLoading && !book.isError && bookId == null;
  const total = orderTotal(lines);
  const activeWarehouses = warehouses.data?.items ?? [];

  const save = useMutation({
    mutationFn: async () => {
      const input = toOrderInput(values, bookId as string);
      if (draft) {
        await updateSalesOrder(
          { ...input, sales_order_id: draft.sales_order_id, expected_version: draft.row_version },
          key.current,
        );
        return draft.sales_order_id;
      }
      return (await createSalesOrder(input, key.current)).sales_order_id;
    },
    onSuccess: async (orderId) => {
      key.current = newAttemptKey(editing ? "so-update" : "so-create");
      await client.invalidateQueries({ queryKey: salesKeys.root() });
      onOpenChange(false);
      onSaved(orderId);
    },
    onError: (reason) => {
      if (isOutcomeUnknown(reason)) setUnknown(true);
      else key.current = newAttemptKey(editing ? "so-update" : "so-create");
      setError(
        salesRefusal(
          reason,
          editing
            ? "The order could not be saved. Nothing was changed."
            : "The order could not be created. Try again.",
        ),
      );
    },
  });

  const update = (rowId: number, patch: Partial<LineValues>) =>
    setLines((prev) => prev.map((l) => (l.rowId === rowId ? { ...l, ...patch } : l)));
  const locked = save.isPending || unknown;

  const close = (next: boolean) => {
    if (save.isPending) return;
    if (!next && unknown) void client.invalidateQueries({ queryKey: salesKeys.root() });
    onOpenChange(next);
  };

  return (
    <Dialog open={open} onOpenChange={close}>
      {open ? (
        <DialogContent
          size="lg"
          title={editing ? "Edit sales order" : "New sales order"}
          description={
            editing
              ? "Changing a draft replaces its terms and lines."
              : "It is saved as a draft. You confirm it from the order page."
          }
          footer={
            <>
              <DialogClose asChild>
                <Button variant="secondary" disabled={save.isPending}>
                  Cancel
                </Button>
              </DialogClose>
              <Button
                variant="primary"
                type="submit"
                form="sales-order-form"
                disabled={save.isPending || book.isLoading || bookId == null}
              >
                {save.isPending
                  ? "Saving…"
                  : unknown
                    ? "Try again"
                    : editing
                      ? "Save changes"
                      : "Create order"}
              </Button>
            </>
          }
        >
          <form
            id="sales-order-form"
            noValidate
            className="flex flex-col gap-6"
            onSubmit={(event) => {
              event.preventDefault();
              event.stopPropagation();
              setSubmitted(true);
              setError(null);
              if (hasErrors(errors) || bookId == null) return;
              save.mutate();
            }}
          >
            <div className="flex flex-col gap-4">
              <Field label="Customer" required error={submitted ? errors.customer : null}>
                {(c) => (
                  <EntityPicker<PickerItem>
                    {...c}
                    value={customer}
                    onChange={setCustomer}
                    search={(query, signal) => searchCustomers(query, { signal })}
                    placeholder="Choose a customer"
                    searchPlaceholder="Search customers"
                    emptyText="No customers found"
                    disabled={locked}
                  />
                )}
              </Field>
              <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                <Field label="Order date" required error={submitted ? errors.orderDate : null}>
                  {(c) => (
                    <Input
                      {...c}
                      type="date"
                      value={orderDate}
                      className="tabular-nums"
                      disabled={locked}
                      onChange={(e) => setOrderDate(e.target.value)}
                    />
                  )}
                </Field>
                <Field
                  label="Delivery wanted by"
                  help="Optional."
                  error={submitted ? errors.requestedDate : null}
                >
                  {(c) => (
                    <Input
                      {...c}
                      type="date"
                      value={requestedDate}
                      className="tabular-nums"
                      disabled={locked}
                      onChange={(e) => setRequestedDate(e.target.value)}
                    />
                  )}
                </Field>
                <Field
                  label="Customer's reference"
                  help="Optional. Each reference can be used once per customer."
                  error={submitted ? errors.reference : null}
                >
                  {(c) => (
                    <Input
                      {...c}
                      value={reference}
                      maxLength={ORDER_REF_MAX}
                      autoComplete="off"
                      disabled={locked}
                      onChange={(e) => setReference(e.target.value)}
                    />
                  )}
                </Field>
                <Field
                  label="Warehouse"
                  help="Optional. Needed to reserve stock. You can still deliver from another warehouse."
                  error={submitted ? errors.warehouse : null}
                >
                  {(c) => (
                    <Select
                      {...c}
                      value={warehouse ?? NO_WAREHOUSE}
                      onValueChange={(id) => setWarehouse(id === NO_WAREHOUSE ? null : id)}
                      options={[
                        { value: NO_WAREHOUSE, label: "No warehouse" },
                        ...activeWarehouses.map((w) => ({ value: w.warehouse_id, label: w.name })),
                      ]}
                      disabled={locked || warehouses.isPending}
                    />
                  )}
                </Field>
              </div>
              <label className="flex min-h-10 items-start gap-2 text-sm text-text">
                <input
                  type="checkbox"
                  className="mt-1 size-4 accent-accent"
                  checked={reserveStock}
                  disabled={locked}
                  onChange={(e) => setReserveStock(e.target.checked)}
                />
                <span className="flex flex-col">
                  <span className="font-medium">Reserve stock when the order is confirmed</span>
                  <span className="text-xs text-text-3">
                    Holds the stock lines at the warehouse so it cannot be sold twice.
                  </span>
                </span>
              </label>
              <Field label="Note" help="Optional." error={submitted ? errors.memo : null}>
                {(c) => (
                  <Textarea
                    {...c}
                    value={memo}
                    maxLength={MEMO_MAX}
                    rows={2}
                    disabled={locked}
                    onChange={(e) => setMemo(e.target.value)}
                  />
                )}
              </Field>
            </div>

            <section aria-labelledby="so-lines-heading" className="flex flex-col gap-4">
              <h3 id="so-lines-heading" className="m-0 text-lg font-medium text-text">
                Lines
              </h3>
              <ul className="m-0 flex list-none flex-col p-0">
                {lines.map((line, index) => {
                  const lineErrors = submitted ? errors.lines[index] : undefined;
                  const amount = lineAmount(line);
                  return (
                    <li
                      key={line.rowId}
                      role="group"
                      aria-label={`Line ${index + 1}`}
                      className="flex flex-col gap-3 border-b border-border py-4 first:pt-0"
                    >
                      <ItemPicker
                        value={line.item}
                        disabled={locked}
                        help="Optional. Fills the description, unit and price."
                        onChange={(choice) =>
                          setLines((prev) =>
                            prev.map((l) =>
                              l.rowId === line.rowId ? withItem(l, choice, currency) : l,
                            ),
                          )
                        }
                      />
                      <div className="flex items-end gap-2">
                        <Field
                          label="Description"
                          required
                          className="min-w-0 flex-1"
                          error={lineErrors?.description}
                        >
                          {(c) => (
                            <Input
                              {...c}
                              value={line.description}
                              autoComplete="off"
                              disabled={locked}
                              onChange={(e) => update(line.rowId, { description: e.target.value })}
                            />
                          )}
                        </Field>
                        <Button
                          variant="ghost"
                          size="icon"
                          aria-label={`Remove line ${index + 1}`}
                          disabled={locked || lines.length <= 1}
                          onClick={() =>
                            setLines((prev) => prev.filter((l) => l.rowId !== line.rowId))
                          }
                        >
                          <X />
                        </Button>
                      </div>
                      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                        <Field label="Quantity" required error={lineErrors?.quantity}>
                          {(c) => (
                            <Input
                              {...c}
                              inputMode="decimal"
                              value={line.quantity}
                              autoComplete="off"
                              disabled={locked}
                              className="tabular-nums"
                              onChange={(e) => update(line.rowId, { quantity: e.target.value })}
                            />
                          )}
                        </Field>
                        <Field label="Unit" help="For example EA or KG." error={lineErrors?.uom}>
                          {(c) => (
                            <Input
                              {...c}
                              value={line.uom}
                              autoComplete="off"
                              disabled={locked}
                              onChange={(e) => update(line.rowId, { uom: e.target.value })}
                            />
                          )}
                        </Field>
                        <Field
                          label={`Unit price${currency ? ` (${currency})` : ""}`}
                          required
                          error={lineErrors?.unitPrice}
                        >
                          {(c) => (
                            <Input
                              {...c}
                              inputMode="decimal"
                              value={line.unitPrice}
                              autoComplete="off"
                              disabled={locked}
                              className="tabular-nums"
                              onChange={(e) => update(line.rowId, { unitPrice: e.target.value })}
                            />
                          )}
                        </Field>
                        <Field label="Discount (%)" help="Optional." error={lineErrors?.discount}>
                          {(c) => (
                            <Input
                              {...c}
                              inputMode="decimal"
                              value={line.discount}
                              autoComplete="off"
                              disabled={locked}
                              className="tabular-nums"
                              onChange={(e) => update(line.rowId, { discount: e.target.value })}
                            />
                          )}
                        </Field>
                      </div>
                      {line.stock ? (
                        <p className="m-0 text-xs text-text-3">
                          Tracked in stock. It is delivered from a warehouse.
                        </p>
                      ) : null}
                      {amount ? (
                        <p className="m-0 text-right text-sm text-text-2">
                          Line total{" "}
                          <span className="font-medium tabular-nums text-text">
                            {formatMoney(amount)}
                          </span>
                        </p>
                      ) : null}
                    </li>
                  );
                })}
              </ul>
              {submitted && errors.noLines ? <InlineError message={errors.noLines} /> : null}
              <div className="flex flex-wrap items-center justify-between gap-3">
                <Button
                  variant="secondary"
                  disabled={locked}
                  onClick={() => setLines((prev) => [...prev, nextLine()])}
                >
                  <Plus aria-hidden="true" />
                  Add line
                </Button>
                <p className="m-0 text-sm text-text-2">
                  Order total{" "}
                  <span className="text-base font-semibold tabular-nums text-text">
                    {total ?? "–"}
                  </span>
                  {currency ? ` ${currency}` : ""}
                </p>
              </div>
            </section>

            {book.isError ? (
              <InlineError
                message={`Could not check this workspace's books. ${queryError(book.error)}`}
                action={
                  <Button size="compact" onClick={() => void book.refetch()}>
                    Try again
                  </Button>
                }
              />
            ) : null}
            {noBook ? (
              <InlineError message="This workspace has no accounting book yet, so orders cannot be saved." />
            ) : null}
            {error ? <InlineError message={error} /> : null}
          </form>
        </DialogContent>
      ) : null}
    </Dialog>
  );
}
