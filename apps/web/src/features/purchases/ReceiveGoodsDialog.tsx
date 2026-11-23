//! Receive goods against an approved order: the vendor's delivery note
//! reference, the date and the quantity of each line. In the same action the
//! stock lines go into the chosen warehouse at the order price and every other
//! line (goods that are not stock, services) is booked to its own account, both
//! against goods received not invoiced. A quantity over what the order allows
//! waits for a decision and moves nothing until it is approved.

import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Field, Input, Skeleton } from "@finops/ui/primitives";

import { workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { add, compare } from "../inventory/decimal";
import {
  dateError,
  today,
  useActiveWarehouses,
  useAttempt,
  useMovementDefaults,
} from "../inventory/movementData";
import {
  AccountField,
  CannotMove,
  LocationField,
  MovementDialog,
  PreviewPanel,
  SetupFailed,
  WarehouseField,
} from "../inventory/MovementParts";
import { WAREHOUSES_PATH } from "../inventory/warehouses";
import { accountChoice, type AccountChoice } from "../items/StockTracking";
import { receiptRefusal } from "./errors";
import { orderName } from "./orderModel";
import { receiveGoods, type PoLineRow, type PurchaseOrderRow } from "./purchasesApi";
import { QuantityRows, quantityWithUnit } from "./ReceiptParts";
import {
  documentPlan,
  money,
  receiveChecks,
  receivableLines,
  receivedSentence,
  stillOnOrder,
  taken,
  type Entries,
} from "./receiveModel";

export function ReceiveGoodsDialog({
  order,
  lines,
  onOpenChange,
  onDone,
}: {
  order: Pick<PurchaseOrderRow, "po_id" | "po_ref" | "vendor_name">;
  lines: readonly PoLineRow[];
  onOpenChange: (open: boolean) => void;
  onDone: (message: string) => void;
}): React.JSX.Element {
  const client = useQueryClient();
  const receivable = receivableLines(lines);
  const warehouses = useActiveWarehouses();
  const setup = useMovementDefaults();
  const [reference, setReference] = useState("");
  const [date, setDate] = useState(today);
  const [entries, setEntries] = useState<Entries>(() =>
    // Every line starts at what is still on order: the usual delivery is all of it.
    Object.fromEntries(receivable.map((line) => [line.po_line_id, line.outstanding])),
  );
  const [warehouseId, setWarehouseId] = useState<string | null>(null);
  const [locationId, setLocationId] = useState<string | null>(null);
  // `undefined` is untouched, so the account role's default shows.
  const [account, setAccount] = useState<AccountChoice | null | undefined>(undefined);
  const [submitted, setSubmitted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const attempt = useAttempt("po-receive");

  const active = warehouses.data?.items ?? [];
  const warehouse = warehouseId ?? (active.length === 1 ? (active[0]?.warehouse_id ?? null) : null);
  const resolvedAccount =
    account !== undefined ? account : accountChoice(setup.defaults?.accounts.grni);
  const chosen = taken(receivable, entries);
  const plan = documentPlan(chosen);
  const checks = receiveChecks({
    reference,
    lines: receivable,
    entries,
    warehouse,
    grniAccount: resolvedAccount?.number ?? null,
  });
  const problems = [
    checks.reference,
    checks.quantities,
    checks.warehouse,
    checks.account,
    checks.lines,
    dateError(date),
  ].filter(Boolean);
  const overOrder = chosen.some((entry) => compare(entry.quantity, stillOnOrder(entry.line)) > 0);
  const needsStock = plan.stockLines > 0;
  const blocked = needsStock && setup.settled && !setup.costingChosen;
  const noWarehouse = needsStock && !warehouses.isPending && active.length === 0;
  const name = orderName(order);

  const save = useMutation({
    mutationFn: () =>
      receiveGoods(
        {
          po_id: order.po_id,
          doc_kind: "RECEIPT",
          receipt_ref: reference.trim(),
          doc_date: date,
          lines: plan.lines,
          warehouse_id: needsStock ? warehouse : null,
          location_id: needsStock ? locationId : null,
          book_id: setup.bookId as string,
          grni_account_number: (resolvedAccount as AccountChoice).number,
          stock_adjustment_account_number: null,
        },
        attempt.key(),
      ),
    onSuccess: async (result) => {
      attempt.succeeded();
      await client.invalidateQueries({ queryKey: workspaceKeys.tenant() });
      if (result.conflict) {
        setError(
          "A document with this reference is already recorded with different quantities. Use another reference.",
        );
        return;
      }
      onDone(receivedSentence(reference.trim(), plan, result));
      onOpenChange(false);
    },
    onError: (reason) => {
      attempt.failed(reason);
      setError(receiptRefusal(reason, "The goods could not be received. Nothing was recorded."));
    },
  });

  return (
    <MovementDialog
      title="Receive goods"
      description={`Against ${name}. Stock lines go into a warehouse; other lines are booked to their own account.`}
      formId="receive-goods-form"
      submitLabel="Receive goods"
      pendingLabel="Receiving…"
      pending={save.isPending}
      submitDisabled={blocked || noWarehouse || setup.failed || setup.bookId == null}
      locked={attempt.unconfirmed}
      onOpenChange={attempt.close(onOpenChange)}
      error={error}
      onSubmit={() => {
        setSubmitted(true);
        setError(null);
        if ((attempt.unconfirmed || problems.length === 0) && setup.bookId) save.mutate();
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
          message="There is no active warehouse to put the stock into."
          actionLabel="Open warehouses"
          onAction={() => navigate(WAREHOUSES_PATH)}
        />
      ) : null}
      {warehouses.isPending && needsStock ? <Skeleton className="h-10 w-full" /> : null}
      <Field
        label="Delivery note reference"
        required
        help="The vendor's reference for this delivery."
        error={submitted ? checks.reference : null}
      >
        {(c) => (
          <Input
            {...c}
            value={reference}
            maxLength={127}
            autoComplete="off"
            onChange={(e) => setReference(e.target.value)}
          />
        )}
      </Field>
      <Field label="Received on" required error={submitted ? dateError(date) : null}>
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
      <QuantityRows
        lines={receivable}
        entries={entries}
        showErrors={submitted}
        onChange={(id, text) => setEntries((current) => ({ ...current, [id]: text }))}
        help={(line) =>
          `${quantityWithUnit(stillOnOrder(line), line)} still on order. Leave it empty to receive none of it.`
        }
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
      {needsStock ? (
        <>
          <WarehouseField
            label="Warehouse"
            warehouses={active}
            value={warehouse}
            onChange={(id) => {
              setWarehouseId(id);
              setLocationId(null);
            }}
            error={submitted ? checks.warehouse : null}
          />
          <LocationField warehouseId={warehouse} value={locationId} onChange={setLocationId} />
        </>
      ) : null}
      <AccountField
        label="Goods received not invoiced account"
        help={
          setup.defaults?.accounts.grni && account === undefined
            ? "Filled in from your account roles."
            : "The account the value of these goods is credited to until the bill arrives."
        }
        bookId={setup.bookId}
        value={resolvedAccount}
        onChange={setAccount}
        error={submitted ? checks.account : null}
      />
      {chosen.length > 0 ? (
        <PreviewPanel
          rows={[
            ...(plan.stockLines > 0
              ? [{ label: "Into stock", value: money(plan.stockValue) }]
              : []),
            ...(plan.otherLines > 0
              ? [{ label: "Booked to accounts", value: money(plan.otherValue) }]
              : []),
            { label: "Total received", value: money(add(plan.stockValue, plan.otherValue)) },
          ]}
          note={
            overOrder
              ? "Some quantities are more than is on order. What the order does not allow waits for a decision, and nothing is posted until it is approved."
              : null
          }
        />
      ) : null}
    </MovementDialog>
  );
}
