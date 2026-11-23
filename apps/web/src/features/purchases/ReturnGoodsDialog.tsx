//! Return goods to the vendor. Stock lines leave the warehouse they were put
//! into, at their current cost, and goods received not invoiced is relieved at
//! the order price (any difference goes to the stock adjustment account); other
//! lines have their booking reversed. It cannot be undone, so it asks first in
//! the same dialog: the final step names the order and says so, and only that
//! step's button is filled danger.

import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Button, Field, Input } from "@finops/ui/primitives";

import { workspaceKeys } from "../../lib/query";
import { add } from "../inventory/decimal";
import { dateError, today, useAttempt, useMovementDefaults } from "../inventory/movementData";
import {
  AccountField,
  MovementDialog,
  PreviewPanel,
  SetupFailed,
} from "../inventory/MovementParts";
import { accountChoice, type AccountChoice } from "../items/StockTracking";
import { receiptRefusal } from "./errors";
import { orderName } from "./orderModel";
import { receiveGoods, type PoLineRow, type PurchaseOrderRow } from "./purchasesApi";
import { QuantityRows, quantityWithUnit } from "./ReceiptParts";
import {
  documentPlan,
  money,
  returnable,
  returnableLines,
  returnChecks,
  returnedSentence,
  taken,
  type Entries,
} from "./receiveModel";

export function ReturnGoodsDialog({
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
  const returnables = returnableLines(lines);
  const setup = useMovementDefaults();
  const [step, setStep] = useState<"form" | "confirm">("form");
  const [reference, setReference] = useState("");
  const [date, setDate] = useState(today);
  const [entries, setEntries] = useState<Entries>({});
  const [grni, setGrni] = useState<AccountChoice | null | undefined>(undefined);
  const [adjustment, setAdjustment] = useState<AccountChoice | null | undefined>(undefined);
  const [submitted, setSubmitted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const attempt = useAttempt("po-return");

  const grniAccount = grni !== undefined ? grni : accountChoice(setup.defaults?.accounts.grni);
  const adjustmentAccount =
    adjustment !== undefined
      ? adjustment
      : accountChoice(setup.defaults?.accounts.stock_adjustment);
  const chosen = taken(returnables, entries);
  const plan = documentPlan(chosen);
  const checks = returnChecks({
    reference,
    lines: returnables,
    entries,
    grniAccount: grniAccount?.number ?? null,
    adjustmentAccount: adjustmentAccount?.number ?? null,
  });
  const problems = [
    checks.reference,
    checks.quantities,
    checks.account,
    checks.adjustment,
    dateError(date),
  ].filter(Boolean);
  const name = orderName(order);

  const save = useMutation({
    mutationFn: () =>
      receiveGoods(
        {
          po_id: order.po_id,
          doc_kind: "RETURN",
          receipt_ref: reference.trim(),
          doc_date: date,
          lines: plan.lines,
          warehouse_id: null,
          location_id: null,
          book_id: setup.bookId as string,
          grni_account_number: (grniAccount as AccountChoice).number,
          stock_adjustment_account_number:
            plan.stockLines > 0 ? (adjustmentAccount?.number ?? null) : null,
        },
        attempt.key(),
      ),
    onSuccess: async (result) => {
      attempt.succeeded();
      await client.invalidateQueries({ queryKey: workspaceKeys.tenant() });
      if (result.conflict) {
        setStep("form");
        setError(
          "A document with this reference is already recorded with different quantities. Use another reference.",
        );
        return;
      }
      onDone(
        result.deduplicated
          ? `${reference.trim()} was already recorded, so nothing was added.`
          : returnedSentence(reference.trim(), plan),
      );
      onOpenChange(false);
    },
    onError: (reason) => {
      attempt.failed(reason);
      setError(receiptRefusal(reason, "The return could not be recorded. Nothing was recorded."));
    },
  });

  if (step === "confirm") {
    return (
      <MovementDialog
        title={`Return goods on ${name}?`}
        description={`To ${order.vendor_name ?? "the vendor"}, dated ${date}.`}
        formId="return-goods-confirm-form"
        submitLabel="Return goods"
        submitVariant="destructive-confirm"
        pending={save.isPending}
        pendingLabel="Returning…"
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
        <ul aria-label="Goods to return" className="m-0 flex list-none flex-col gap-1 p-0">
          {chosen.map((entry) => (
            <li key={entry.line.po_line_id} className="text-sm text-text">
              <span className="tabular-nums">{quantityWithUnit(entry.quantity, entry.line)}</span>{" "}
              {entry.line.description}
            </li>
          ))}
        </ul>
        <p className="m-0 text-sm text-text-2">
          This cannot be undone.
          {plan.stockLines > 0
            ? " Stock leaves the warehouse it was put into, at its current cost."
            : ""}{" "}
          <span className="tabular-nums">{money(add(plan.stockValue, plan.otherValue))}</span> is
          taken off goods received not invoiced. To bring the goods back you would have to receive
          them again.
        </p>
      </MovementDialog>
    );
  }

  return (
    <MovementDialog
      title="Return goods"
      description={`Send goods on ${name} back to ${order.vendor_name ?? "the vendor"}. Only goods that are held and not yet billed can go back.`}
      formId="return-goods-form"
      submitLabel="Review return"
      submitVariant="secondary"
      pending={false}
      pendingLabel="Returning…"
      submitDisabled={setup.failed || setup.bookId == null}
      locked={attempt.unconfirmed}
      onOpenChange={attempt.close(onOpenChange)}
      error={error}
      onSubmit={() => {
        setSubmitted(true);
        setError(null);
        if (problems.length === 0 && setup.bookId) setStep("confirm");
      }}
    >
      {setup.failed ? <SetupFailed onRetry={setup.retry} /> : null}
      <Field
        label="Return note reference"
        required
        help="Your reference for this return."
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
      <Field label="Returned on" required error={submitted ? dateError(date) : null}>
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
        lines={returnables}
        entries={entries}
        showErrors={submitted}
        onChange={(id, text) => setEntries((current) => ({ ...current, [id]: text }))}
        help={(line) =>
          `${quantityWithUnit(returnable(line), line)} can go back. Leave it empty to return none of it.`
        }
        ceiling={returnable}
      />
      {submitted && checks.quantities ? (
        <p role="alert" className="m-0 text-sm text-danger">
          {checks.quantities}
        </p>
      ) : null}
      <AccountField
        label="Goods received not invoiced account"
        help={
          setup.defaults?.accounts.grni && grni === undefined
            ? "Filled in from your account roles."
            : "The account that is debited to take these goods off what you owe."
        }
        bookId={setup.bookId}
        value={grniAccount}
        onChange={setGrni}
        error={submitted ? checks.account : null}
      />
      {plan.stockLines > 0 ? (
        <AccountField
          label="Stock adjustment account"
          help={
            setup.defaults?.accounts.stock_adjustment && adjustment === undefined
              ? "Filled in from your account roles. It takes any difference between the order price and the stock's cost."
              : "It takes any difference between the order price and the stock's cost."
          }
          bookId={setup.bookId}
          value={adjustmentAccount}
          onChange={setAdjustment}
          error={submitted ? checks.adjustment : null}
        />
      ) : null}
      {chosen.length > 0 ? (
        <PreviewPanel
          rows={[
            ...(plan.stockLines > 0
              ? [{ label: "Out of stock, at the order price", value: money(plan.stockValue) }]
              : []),
            ...(plan.otherLines > 0
              ? [{ label: "Booking reversed", value: money(plan.otherValue) }]
              : []),
            {
              label: "Off goods received not invoiced",
              value: money(add(plan.stockValue, plan.otherValue)),
            },
          ]}
          note="Stock leaves at its cost, which can differ from the order price. The difference is posted to the stock adjustment account."
        />
      ) : null}
    </MovementDialog>
  );
}
