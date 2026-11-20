//! Put an approved receipt into stock. A receipt that waited for a decision on
//! the extra quantity has been approved but has moved nothing yet; this puts its
//! stock lines into the chosen warehouse and books every other line to its own
//! account, against goods received not invoiced, once. Doing it again adds
//! nothing.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Field, Input, Skeleton } from "@finops/ui/primitives";

import { stale, workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { add } from "../inventory/decimal";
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
import {
  getReceiptLines,
  purchaseKeys,
  putIntoStock,
  type PoLineRow,
  type ReceiptRow,
} from "./purchasesApi";
import { money, putPlan, putSentence } from "./receiveModel";

export function PutIntoStockDialog({
  receipt,
  orderLines,
  onOpenChange,
  onDone,
}: {
  receipt: Pick<ReceiptRow, "receipt_id" | "receipt_ref" | "goods_line_count">;
  orderLines: readonly PoLineRow[];
  onOpenChange: (open: boolean) => void;
  onDone: (message: string) => void;
}): React.JSX.Element {
  const client = useQueryClient();
  const warehouses = useActiveWarehouses();
  const setup = useMovementDefaults();
  const receiptLines = useQuery({
    queryKey: purchaseKeys.receiptLines(receipt.receipt_id),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => getReceiptLines(receipt.receipt_id, { signal }),
  });
  const [date, setDate] = useState(today);
  const [warehouseId, setWarehouseId] = useState<string | null>(null);
  const [locationId, setLocationId] = useState<string | null>(null);
  const [account, setAccount] = useState<AccountChoice | null | undefined>(undefined);
  const [submitted, setSubmitted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const attempt = useAttempt("po-put-into-stock");

  const active = warehouses.data?.items ?? [];
  const warehouse = warehouseId ?? (active.length === 1 ? (active[0]?.warehouse_id ?? null) : null);
  const resolvedAccount =
    account !== undefined ? account : accountChoice(setup.defaults?.accounts.grni);
  const plan = receiptLines.data ? putPlan(receiptLines.data, orderLines) : null;
  const needsStock = (plan?.lines.length ?? 0) > 0;
  const blocked = needsStock && setup.settled && !setup.costingChosen;
  const noWarehouse = needsStock && !warehouses.isPending && active.length === 0;
  const errors = {
    warehouse: needsStock && !warehouse ? "Choose a warehouse." : null,
    account: resolvedAccount ? null : "Choose an account.",
    date: dateError(date),
    lines: plan?.withoutAccount
      ? `${plan.withoutAccount.description} has no account to book it to, so this receipt cannot be put into stock here.`
      : plan?.missing
        ? "This receipt names an order line that is no longer on the page. Reload the page."
        : null,
  };
  const invalid = Object.values(errors).some(Boolean);

  const save = useMutation({
    mutationFn: () =>
      putIntoStock(
        {
          receipt_id: receipt.receipt_id,
          warehouse_id: needsStock ? warehouse : null,
          book_id: setup.bookId as string,
          accounting_date: date,
          offset_account_number: (resolvedAccount as AccountChoice).number,
          lines: (plan?.lines ?? []).map((line) => ({ ...line, location_id: locationId })),
          accrue_only: plan?.accrueOnly ?? [],
        },
        attempt.key(),
      ),
    onSuccess: async () => {
      attempt.succeeded();
      await client.invalidateQueries({ queryKey: workspaceKeys.tenant() });
      onDone(putSentence(receipt.receipt_ref, plan as NonNullable<typeof plan>));
      onOpenChange(false);
    },
    onError: (reason) => {
      attempt.failed(reason);
      setError(
        receiptRefusal(reason, "The receipt could not be put into stock. Nothing was recorded."),
      );
    },
  });

  return (
    <MovementDialog
      title={receipt.goods_line_count > 0 ? "Put into stock" : "Record in the books"}
      description={`Receipt ${receipt.receipt_ref} was approved. Stock lines go into a warehouse; other lines are booked to their own account.`}
      formId="put-into-stock-form"
      submitLabel={receipt.goods_line_count > 0 ? "Put into stock" : "Record in the books"}
      pendingLabel="Saving…"
      pending={save.isPending}
      submitDisabled={
        !plan || blocked || noWarehouse || setup.failed || setup.bookId == null || plan.missing
      }
      locked={attempt.unconfirmed}
      onOpenChange={attempt.close(onOpenChange)}
      error={error}
      onSubmit={() => {
        setSubmitted(true);
        setError(null);
        if ((attempt.unconfirmed || !invalid) && setup.bookId) save.mutate();
      }}
    >
      {setup.failed ? <SetupFailed onRetry={setup.retry} /> : null}
      {receiptLines.isPending ? (
        <div role="status" aria-label="Reading the receipt" className="flex flex-col gap-2">
          <Skeleton className="h-10 w-full" />
          <Skeleton className="h-10 w-full" />
        </div>
      ) : null}
      {receiptLines.error ? (
        <CannotMove
          message="The receipt could not be read."
          actionLabel="Try again"
          onAction={() => void receiptLines.refetch()}
        />
      ) : null}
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
      {submitted && errors.lines ? (
        <p role="alert" className="m-0 text-sm text-danger">
          {errors.lines}
        </p>
      ) : null}
      {plan && needsStock ? (
        <>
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
        </>
      ) : null}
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
        error={submitted ? errors.account : null}
      />
      {plan ? (
        <PreviewPanel
          rows={[
            ...(plan.lines.length > 0
              ? [{ label: "Into stock", value: money(plan.stockValue) }]
              : []),
            ...(plan.accrueOnly.length > 0
              ? [{ label: "Booked to accounts", value: money(plan.otherValue) }]
              : []),
            { label: "Total", value: money(add(plan.stockValue, plan.otherValue)) },
          ]}
        />
      ) : null}
    </MovementDialog>
  );
}
