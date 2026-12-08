//! Write stock off, or revalue it: `inventory.adjust` of kind `QTY` (a negative
//! quantity at the current unit cost) or `VALUE` (value moves, quantity does
//! not), each with a required reason that is written on the journal entry. A
//! write-off cannot be undone, so it asks first in the same dialog: the final
//! step names the stock and says what cannot be undone, and only that step's
//! button is filled danger.

import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Button, Field, Input, Skeleton } from "@finops/ui/primitives";

import { workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { formatMoney, formatQty, negate, sign } from "./decimal";
import { isOutcomeUnknown, refusalSentence } from "./errors";
import {
  dateError,
  today,
  useActiveWarehouses,
  useBalanceReading,
  useAttempt,
  useMovementDefaults,
  type MovementItem,
} from "./movementData";
import {
  outflowOutcome,
  outflowShortfall,
  parseQuantity,
  parseValueChange,
  quantityError,
  reasonError,
  resultSentence,
  revaluationOutcome,
  signedMoney,
  valueChangeError,
  REASON_MAX,
} from "./movementModel";
import {
  CannotMove,
  LocationField,
  MovementDialog,
  Preview,
  SetupFailed,
  WarehouseField,
} from "./MovementParts";
import { adjustStock, type StockAccount } from "./stockApi";
import { WAREHOUSES_PATH } from "./warehouses";
import { useBaseCurrency } from "../../lib/base-currency";
import { formatAmount } from "@finops/api-client";

interface Props {
  item: MovementItem;
  /** The item's own stock adjustment account, used when the workspace has not
   * mapped the stock adjustment role. */
  adjustmentFallback: StockAccount | null;
  initialWarehouseId?: string | null;
  onOpenChange: (open: boolean) => void;
  onDone: (message: string) => void;
}

export function WriteOffDialog(props: Props): React.JSX.Element {
  return <AdjustValueDialog {...props} mode="write-off" />;
}

export function RevalueDialog(props: Props): React.JSX.Element {
  return <AdjustValueDialog {...props} mode="revalue" />;
}

function AdjustValueDialog({
  item,
  adjustmentFallback,
  initialWarehouseId,
  mode,
  onOpenChange,
  onDone,
}: Props & { mode: "write-off" | "revalue" }): React.JSX.Element {
  const client = useQueryClient();
  const base = useBaseCurrency();
  const warehouses = useActiveWarehouses();
  const setup = useMovementDefaults();
  const [warehouseId, setWarehouseId] = useState<string | null>(initialWarehouseId ?? null);
  const [locationId, setLocationId] = useState<string | null>(null);
  const [amount, setAmount] = useState("");
  const [reason, setReason] = useState("");
  const [date, setDate] = useState(today);
  const [step, setStep] = useState<"form" | "confirm">("form");
  const [submitted, setSubmitted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const attempt = useAttempt("stock-adjust");
  const writeOff = mode === "write-off";

  const active = warehouses.data?.items ?? [];
  const warehouse = warehouseId ?? (active.length === 1 ? (active[0]?.warehouse_id ?? null) : null);
  const warehouseLabel = active.find((w) => w.warehouse_id === warehouse)?.name ?? "the warehouse";
  const balance = useBalanceReading(item.item_id, warehouse, locationId);
  const offset = setup.defaults?.accounts.stock_adjustment ?? adjustmentFallback;
  const quantity = writeOff ? parseQuantity(amount) : null;
  const change = writeOff ? null : parseValueChange(amount);

  const errors = {
    warehouse: warehouse ? null : "Choose a warehouse.",
    amount: writeOff ? quantityError(amount, "quantity to write off") : valueChangeError(amount),
    reason: reasonError(reason),
    date: dateError(date),
  };

  // What the balance can bear, from the stock as it was just read.
  let problem: string | null = null;
  let outcome: ReturnType<typeof outflowOutcome> | null = null;
  if (balance.status === "ready") {
    const reading = balance.reading;
    if (writeOff && quantity) {
      problem = outflowShortfall(reading, quantity, item.base_uom);
      if (!problem) outcome = outflowOutcome(reading, quantity);
    } else if (change) {
      const after = revaluationOutcome(reading, change);
      if (sign(reading.quantity) <= 0) {
        problem = "There is no stock here to revalue.";
      } else if (sign(after.valueAfter) < 0) {
        problem = `That would take the stock's value below zero. The most you can take off is ${formatAmount(formatMoney(reading.value), base)}.`;
      } else {
        outcome = after;
      }
    }
  }

  const invalid = Object.values(errors).some(Boolean) || problem != null;
  const blocked = setup.settled && !setup.costingChosen;
  const noAccount = setup.settled && !offset;
  const noWarehouse = !warehouses.isPending && active.length === 0;

  const rows =
    outcome && balance.status === "ready"
      ? [
          {
            label: writeOff ? "Value written off" : "Value change",
            value: writeOff
              ? formatAmount(formatMoney(negate(outcome.valueChange)), base)
              : signedMoney(outcome.valueChange, base),
          },
          { label: "On hand after", value: `${formatQty(outcome.quantityAfter)} ${item.base_uom}` },
          {
            label: "Stock value after",
            value: formatAmount(formatMoney(outcome.valueAfter), base),
          },
        ]
      : null;

  const save = useMutation({
    mutationFn: () => {
      if (!offset) throw new Error("The adjustment could not be prepared.");
      return adjustStock(
        {
          item_id: item.item_id,
          warehouse_id: warehouse as string,
          location_id: locationId,
          kind: writeOff ? "QTY" : "VALUE",
          qty_delta: writeOff && quantity ? formatQty(negate(quantity)) : null,
          value_delta: !writeOff && change ? formatMoney(change) : null,
          offset_account_number: offset.account_number,
          accounting_date: date,
          book_id: setup.bookId as string,
          reason: reason.trim(),
          expected_balance_version: null,
        },
        attempt.key(),
      );
    },
    onSuccess: async (result) => {
      attempt.succeeded();
      await client.invalidateQueries({ queryKey: workspaceKeys.tenant() });
      const done = writeOff
        ? `Wrote off ${formatQty(quantity as NonNullable<typeof quantity>)} ${item.base_uom} of ${item.name}`
        : `Revalued ${item.name}`;
      onDone(resultSentence(done, item.base_uom, result, base));
      onOpenChange(false);
    },
    onError: (refusal) => {
      attempt.failed(refusal);
      // An unknown outcome stays on the screen that was submitted, so the next
      // submit sends the same command; a refusal goes back to the form.
      if (!isOutcomeUnknown(refusal)) setStep("form");
      setError(
        refusalSentence(
          refusal,
          writeOff
            ? "The stock could not be written off. Nothing was recorded."
            : "The stock could not be revalued. Nothing was recorded.",
        ),
      );
    },
  });

  const submit = () => {
    setSubmitted(true);
    setError(null);
    if (setup.bookId == null) return;
    if (attempt.unconfirmed) {
      save.mutate();
      return;
    }
    if (invalid || balance.status !== "ready") return;
    if (writeOff) setStep("confirm");
    else save.mutate();
  };

  if (step === "confirm" && quantity && outcome) {
    return (
      <MovementDialog
        title={`Write off ${formatQty(quantity)} ${item.base_uom} of ${item.name}?`}
        description={`From ${warehouseLabel}.`}
        formId="write-off-confirm-form"
        submitLabel="Write off stock"
        submitVariant="destructive-confirm"
        pending={save.isPending}
        pendingLabel="Writing off…"
        onOpenChange={attempt.close(onOpenChange)}
        error={error}
        onSubmit={() => {
          setError(null);
          save.mutate();
        }}
        dismissAction={
          <Button
            variant="secondary"
            disabled={save.isPending || attempt.unconfirmed}
            onClick={() => setStep("form")}
          >
            Back
          </Button>
        }
      >
        <p className="m-0 text-sm text-text-2">
          This cannot be undone:{" "}
          <span className="whitespace-nowrap tabular-nums">
            {formatAmount(formatMoney(negate(outcome.valueChange)), base)}
          </span>{" "}
          posts to{" "}
          {offset ? `${offset.account_number} ${offset.account_name}` : "the adjustment account"}.
        </p>
        <p className="m-0 text-sm text-text-2">
          Dated <span className="whitespace-nowrap tabular-nums">{date}</span>. Reason:{" "}
          {reason.trim()}
        </p>
      </MovementDialog>
    );
  }

  return (
    <MovementDialog
      title={writeOff ? "Write off stock" : "Revalue stock"}
      description={`${item.name}, ${item.sku}`}
      formId="adjust-stock-form"
      submitLabel={writeOff ? "Review write-off" : "Post revaluation"}
      submitVariant={writeOff ? "secondary" : "primary"}
      pending={save.isPending}
      pendingLabel="Posting…"
      submitDisabled={blocked || noAccount || noWarehouse || setup.failed || setup.bookId == null}
      locked={attempt.unconfirmed}
      onOpenChange={attempt.close(onOpenChange)}
      error={error}
      onSubmit={submit}
    >
      {setup.failed ? <SetupFailed onRetry={setup.retry} /> : null}
      {blocked ? (
        <CannotMove
          message="Choose a costing method first."
          actionLabel="Open warehouses"
          onAction={() => navigate(WAREHOUSES_PATH)}
        />
      ) : null}
      {noAccount ? (
        <CannotMove
          message="No stock adjustment account set."
          actionLabel="Open warehouses"
          onAction={() => navigate(WAREHOUSES_PATH)}
        />
      ) : null}
      {noWarehouse ? (
        <CannotMove
          message="No active warehouse."
          actionLabel="Open warehouses"
          onAction={() => navigate(WAREHOUSES_PATH)}
        />
      ) : null}
      {warehouses.isPending ? <Skeleton className="h-10 w-full" /> : null}
      <WarehouseField
        label="Warehouse"
        warehouses={active}
        value={warehouse}
        onChange={(id) => {
          setWarehouseId(id);
          setLocationId(null);
        }}
        error={submitted ? errors.warehouse : null}
      />
      <LocationField warehouseId={warehouse} value={locationId} onChange={setLocationId} />
      <Field
        label={writeOff ? `Quantity to write off (${item.base_uom})` : "Change in value"}
        required
        error={submitted ? (errors.amount ?? problem) : null}
      >
        {(c) => (
          <Input
            {...c}
            value={amount}
            inputMode="decimal"
            autoComplete="off"
            placeholder={writeOff ? undefined : "Minus lowers value"}
            className="tabular-nums"
            onChange={(e) => setAmount(e.target.value)}
          />
        )}
      </Field>
      <Field label="Reason" required error={submitted ? errors.reason : null}>
        {(c) => (
          <Input
            {...c}
            value={reason}
            maxLength={REASON_MAX}
            autoComplete="off"
            onChange={(e) => setReason(e.target.value)}
          />
        )}
      </Field>
      <Field label="Dated" required error={submitted ? errors.date : null}>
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
      <Preview balance={balance} rows={rows} />
    </MovementDialog>
  );
}
