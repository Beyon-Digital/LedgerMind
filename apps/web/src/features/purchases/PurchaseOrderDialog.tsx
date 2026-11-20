//! New purchase order: a vendor, a currency, an optional reference and lines.
//! Saving runs `procurement.po.create`, which makes a draft; the person submits
//! it for approval from the order page. A line whose item is tracked in stock
//! needs no account (the stock account comes from the item); every other line
//! says which account its cost belongs to. The total is worked out here in exact
//! decimals that follow the server's rounding, and the server's own total is what
//! the order page shows afterwards.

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
  type PickerItem,
} from "@finops/ui/primitives";

import { usePrimaryBook } from "../../lib/finance";
import { getPreferences } from "../../lib/preferences";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { formatMoney } from "../inventory/decimal";
import { isOutcomeUnknown } from "../inventory/errors";
import { searchExpenseAccounts, searchVendors } from "../money-out/billEntry";
import { newAttemptKey } from "../suite/api";
import { ItemPicker } from "../suite/ItemPicker";
import { orderRefusal } from "./errors";
import {
  PO_REF_MAX,
  blankLine,
  hasErrors,
  isStockTracked,
  lineAmount,
  orderTotal,
  toOrderInput,
  validateOrder,
  withItem,
  type LineValues,
  type OrderValues,
  type PurchaseOrderPrefill,
} from "./orderModel";
import { createPurchaseOrder, purchaseKeys } from "./purchasesApi";

const CURRENCIES = [
  "INR",
  "USD",
  "EUR",
  "GBP",
  "AUD",
  "CAD",
  "SGD",
  "AED",
  "JPY",
  "CHF",
  "CNY",
  "HKD",
  "NZD",
  "ZAR",
] as const;

const KIND_OPTIONS = [
  { value: "GOODS", label: "Goods" },
  { value: "SERVICE", label: "Service" },
] as const;

interface Props {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Called with the new order's id once it is saved. */
  onCreated: (poId: string) => void;
  /** Start from this vendor, currency and first line (a reorder suggestion). */
  prefill?: PurchaseOrderPrefill;
}

export function PurchaseOrderDialog({
  open,
  onOpenChange,
  onCreated,
  prefill,
}: Props): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const book = usePrimaryBook();
  const prefs = useQuery({
    queryKey: workspaceKeys.preferences(tenant),
    queryFn: ({ signal }) => getPreferences({ signal }),
    staleTime: stale.accounts,
  });
  const rowIds = useRef(0);
  const nextLine = () => blankLine(rowIds.current++);
  const [vendor, setVendor] = useState<PickerItem | null>(prefill?.vendor ?? null);
  const [currency, setCurrency] = useState<string | null>(prefill?.currency ?? null);
  const [reference, setReference] = useState("");
  const [lines, setLines] = useState<LineValues[]>(() => [{ ...nextLine(), ...prefill?.line }]);
  const [submitted, setSubmitted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  /** The command may or may not have been recorded; the form then waits for
   * the same submit rather than letting the person change what was sent. */
  const [unknown, setUnknown] = useState(false);
  const key = useRef(newAttemptKey("po-create"));

  const effectiveCurrency = currency ?? prefs.data?.base_currency ?? null;
  const currencyCodes: string[] = [...CURRENCIES];
  if (effectiveCurrency && !currencyCodes.includes(effectiveCurrency)) {
    currencyCodes.push(effectiveCurrency);
  }
  const values: OrderValues = { vendor, currency: effectiveCurrency, reference, lines };
  const errors = validateOrder(values);
  const bookId = book.data ?? null;
  const noBook = !book.isLoading && !book.isError && bookId == null;
  const total = orderTotal(lines);

  const save = useMutation({
    mutationFn: () => createPurchaseOrder(toOrderInput(values, bookId as string), key.current),
    onSuccess: async ({ po_id }) => {
      key.current = newAttemptKey("po-create");
      await client.invalidateQueries({ queryKey: purchaseKeys.root() });
      onOpenChange(false);
      onCreated(po_id);
    },
    onError: (reason) => {
      if (isOutcomeUnknown(reason)) setUnknown(true);
      else key.current = newAttemptKey("po-create");
      setError(orderRefusal(reason, "The order could not be created. Try again."));
    },
  });

  const update = (rowId: number, patch: Partial<LineValues>) =>
    setLines((prev) => prev.map((l) => (l.rowId === rowId ? { ...l, ...patch } : l)));
  const locked = save.isPending || unknown;

  const close = (next: boolean) => {
    if (save.isPending) return;
    if (!next && unknown) void client.invalidateQueries({ queryKey: purchaseKeys.root() });
    onOpenChange(next);
  };

  return (
    <Dialog open={open} onOpenChange={close}>
      {open ? (
        <DialogContent
          size="lg"
          title="New purchase order"
          description={
            prefill
              ? `${prefill.note} Review it, then save. It is saved as a draft and nothing is sent to the vendor.`
              : "It is saved as a draft. You submit it for approval from the order page."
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
                form="purchase-order-form"
                disabled={save.isPending || book.isLoading || bookId == null}
              >
                {save.isPending ? "Creating…" : unknown ? "Try again" : "Create order"}
              </Button>
            </>
          }
        >
          <form
            id="purchase-order-form"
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
              <Field label="Vendor" required error={submitted ? errors.vendor : null}>
                {(c) => (
                  <EntityPicker<PickerItem>
                    {...c}
                    value={vendor}
                    onChange={setVendor}
                    search={(query, signal) => searchVendors(query, { signal })}
                    placeholder="Choose a vendor"
                    searchPlaceholder="Search vendors"
                    emptyText="No vendors found"
                    disabled={locked}
                  />
                )}
              </Field>
              <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                <Field label="Currency" required error={submitted ? errors.currency : null}>
                  {(c) => (
                    <Select
                      {...c}
                      value={effectiveCurrency ?? ""}
                      onValueChange={setCurrency}
                      options={currencyCodes.map((code) => ({ value: code, label: code }))}
                      placeholder={prefs.isLoading ? "Loading" : "Choose a currency"}
                      disabled={locked}
                    />
                  )}
                </Field>
                <Field
                  label="Your reference"
                  help="Optional. Each reference can be used once."
                  error={submitted ? errors.reference : null}
                >
                  {(c) => (
                    <Input
                      {...c}
                      value={reference}
                      maxLength={PO_REF_MAX}
                      autoComplete="off"
                      disabled={locked}
                      onChange={(e) => setReference(e.target.value)}
                    />
                  )}
                </Field>
              </div>
            </div>

            <section aria-labelledby="po-lines-heading" className="flex flex-col gap-4">
              <h3 id="po-lines-heading" className="m-0 text-lg font-medium text-text">
                Lines
              </h3>
              <ul className="m-0 flex list-none flex-col p-0">
                {lines.map((line, index) => {
                  const lineErrors = submitted ? errors.lines[index] : undefined;
                  const tracked = isStockTracked(line);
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
                        help="Optional. Fills the description and unit."
                        onChange={(choice) =>
                          setLines((prev) =>
                            prev.map((l) => (l.rowId === line.rowId ? withItem(l, choice) : l)),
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
                          label={`Unit price${effectiveCurrency ? ` (${effectiveCurrency})` : ""}`}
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
                        <Field
                          label="Over-receipt tolerance (%)"
                          help="Optional. How much more than ordered can arrive without a decision."
                          error={lineErrors?.tolerance}
                        >
                          {(c) => (
                            <Input
                              {...c}
                              inputMode="decimal"
                              value={line.tolerance}
                              autoComplete="off"
                              disabled={locked}
                              className="tabular-nums"
                              onChange={(e) => update(line.rowId, { tolerance: e.target.value })}
                            />
                          )}
                        </Field>
                      </div>
                      {tracked ? (
                        <p className="m-0 text-xs text-text-3">
                          Tracked in stock. The stock account comes from the item.
                        </p>
                      ) : (
                        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                          <Field label="Type">
                            {(c) => (
                              <Select
                                {...c}
                                value={line.kind}
                                onValueChange={(kind) =>
                                  update(line.rowId, {
                                    kind: kind === "SERVICE" ? "SERVICE" : "GOODS",
                                  })
                                }
                                options={KIND_OPTIONS}
                                disabled={locked}
                              />
                            )}
                          </Field>
                          <Field
                            label="Account"
                            required
                            help="Where the cost goes once it arrives."
                            error={lineErrors?.account}
                          >
                            {(c) => (
                              <EntityPicker<PickerItem>
                                {...c}
                                value={line.account}
                                onChange={(account) => update(line.rowId, { account })}
                                search={(query, signal) =>
                                  searchExpenseAccounts(query, bookId, { signal })
                                }
                                placeholder="Choose an account"
                                searchPlaceholder="Search accounts"
                                emptyText="No expense accounts found"
                                disabled={locked || bookId == null}
                              />
                            )}
                          </Field>
                        </div>
                      )}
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
                  {effectiveCurrency ? ` ${effectiveCurrency}` : ""}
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
