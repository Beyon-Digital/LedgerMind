//! The reorder rule dialogs on the item page: set a rule (reorder point, reorder
//! quantity, lead time and an optional preferred vendor) for one warehouse, and
//! remove one behind a confirm dialog. Both run `inventory.replenishment.set`
//! under the version the person read, so a rule someone else changed is not
//! overwritten without a word.

import { useRef, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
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

import { searchVendors } from "../money-out/billEntry";
import { newAttemptKey } from "../suite/api";
import { isOutcomeUnknown, refusalSentence } from "./errors";
import { setReplenishment, turnaroundKeys, type ReorderLine } from "./turnaroundApi";
import {
  LEAD_TIME_MAX,
  blankRule,
  hasRuleErrors,
  toRuleInput,
  validateRule,
  valuesOf,
  type RuleValues,
} from "./turnaroundModel";

export interface RuleItem {
  item_id: string;
  name: string;
  base_uom: string;
}

export interface WarehouseChoice {
  warehouse_id: string;
  name: string;
}

interface DialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}

/** Set or change the rule of one warehouse. `existing` is the rule being
 * changed; without it the dialog adds a rule to one of `warehouses` (the active
 * warehouses that have none). */
export function ReorderRuleDialog({
  item,
  existing,
  warehouses,
  open,
  onOpenChange,
}: DialogProps & {
  item: RuleItem;
  existing: ReorderLine | null;
  warehouses: WarehouseChoice[];
}): React.JSX.Element {
  const client = useQueryClient();
  const [values, setValues] = useState<RuleValues>(() =>
    existing
      ? valuesOf(existing)
      : blankRule(warehouses.length === 1 ? (warehouses[0]?.warehouse_id ?? "") : ""),
  );
  const [submitted, setSubmitted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // The command may or may not have been recorded; the form then waits for the
  // same submit rather than letting the person change what was sent.
  const [unknown, setUnknown] = useState(false);
  const key = useRef(newAttemptKey("replenishment"));
  const errors = validateRule(values, existing === null);
  const patch = (next: Partial<RuleValues>) => setValues((prev) => ({ ...prev, ...next }));

  const save = useMutation({
    mutationFn: () =>
      setReplenishment(toRuleInput(values, item.item_id, existing?.rule_version ?? 0), key.current),
    onSuccess: async () => {
      key.current = newAttemptKey("replenishment");
      await client.invalidateQueries({ queryKey: turnaroundKeys.root() });
      onOpenChange(false);
    },
    onError: (reason) => {
      if (isOutcomeUnknown(reason)) setUnknown(true);
      else key.current = newAttemptKey("replenishment");
      setError(refusalSentence(reason, "The rule could not be saved. Try again."));
    },
  });
  const locked = save.isPending || unknown;
  const warehouseName =
    existing?.warehouse_name ??
    warehouses.find((w) => w.warehouse_id === values.warehouseId)?.name ??
    "";

  const close = (next: boolean) => {
    if (save.isPending) return;
    if (!next && unknown) void client.invalidateQueries({ queryKey: turnaroundKeys.root() });
    onOpenChange(next);
  };

  return (
    <Dialog open={open} onOpenChange={close}>
      {open ? (
        <DialogContent
          title={
            existing
              ? `Change the reorder rule at ${existing.warehouse_name}`
              : "Add a reorder rule"
          }
          description={`When ${item.name} falls to the reorder point, it appears on the Turnaround page with a quantity to order. Quantities are in ${item.base_uom}.`}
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
                form="reorder-rule-form"
                disabled={save.isPending}
              >
                {save.isPending ? "Saving…" : unknown ? "Try again" : "Save rule"}
              </Button>
            </>
          }
        >
          <form
            id="reorder-rule-form"
            noValidate
            className="flex flex-col gap-4"
            onSubmit={(event) => {
              event.preventDefault();
              event.stopPropagation();
              setSubmitted(true);
              setError(null);
              if (hasRuleErrors(errors)) return;
              save.mutate();
            }}
          >
            {existing ? (
              <p className="m-0 text-sm text-text-2">
                Warehouse: <span className="font-medium text-text">{warehouseName}</span>
              </p>
            ) : (
              <Field label="Warehouse" required error={submitted ? errors.warehouse : null}>
                {(c) => (
                  <Select
                    {...c}
                    value={values.warehouseId || null}
                    onValueChange={(warehouseId) => patch({ warehouseId })}
                    options={warehouses.map((w) => ({ value: w.warehouse_id, label: w.name }))}
                    placeholder="Choose a warehouse"
                    disabled={locked}
                  />
                )}
              </Field>
            )}
            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
              <Field
                label={`Reorder point (${item.base_uom})`}
                required
                help="Reorder when the projected quantity falls to this or below."
                error={submitted ? errors.point : null}
              >
                {(c) => (
                  <Input
                    {...c}
                    inputMode="decimal"
                    value={values.point}
                    autoComplete="off"
                    disabled={locked}
                    className="tabular-nums"
                    onChange={(e) => patch({ point: e.target.value })}
                  />
                )}
              </Field>
              <Field
                label={`Reorder quantity (${item.base_uom})`}
                required
                help="Orders are placed in whole multiples of this."
                error={submitted ? errors.qty : null}
              >
                {(c) => (
                  <Input
                    {...c}
                    inputMode="decimal"
                    value={values.qty}
                    autoComplete="off"
                    disabled={locked}
                    className="tabular-nums"
                    onChange={(e) => patch({ qty: e.target.value })}
                  />
                )}
              </Field>
              <Field
                label="Lead time (days)"
                required
                help={`Whole days from approval to arrival, up to ${LEAD_TIME_MAX}.`}
                error={submitted ? errors.lead : null}
              >
                {(c) => (
                  <Input
                    {...c}
                    inputMode="numeric"
                    value={values.lead}
                    autoComplete="off"
                    disabled={locked}
                    className="tabular-nums"
                    onChange={(e) => patch({ lead: e.target.value })}
                  />
                )}
              </Field>
              <Field
                label="Preferred vendor"
                help="Optional. A reorder draft starts with this vendor."
              >
                {(c) => (
                  <EntityPicker<PickerItem>
                    {...c}
                    value={values.vendor}
                    onChange={(vendor) => patch({ vendor })}
                    search={(query, signal) => searchVendors(query, { signal })}
                    placeholder="No preferred vendor"
                    searchPlaceholder="Search vendors"
                    emptyText="No vendors found"
                    clearable
                    disabled={locked}
                  />
                )}
              </Field>
            </div>
            {error ? <InlineError message={error} /> : null}
          </form>
        </DialogContent>
      ) : null}
    </Dialog>
  );
}

/** Remove a rule: the item stops appearing in reorder suggestions at that
 * warehouse. It can be added again. */
export function RemoveRuleDialog({
  item,
  rule,
  open,
  onOpenChange,
}: DialogProps & { item: RuleItem; rule: ReorderLine }): React.JSX.Element {
  const client = useQueryClient();
  const [error, setError] = useState<string | null>(null);
  const [unknown, setUnknown] = useState(false);
  const key = useRef(newAttemptKey("replenishment-clear"));

  const confirm = useMutation({
    mutationFn: () =>
      setReplenishment(
        {
          item_id: item.item_id,
          warehouse_id: rule.warehouse_id,
          expected_version: rule.rule_version,
          clear: true,
        },
        key.current,
      ),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: turnaroundKeys.root() });
      onOpenChange(false);
    },
    onError: (reason) => {
      if (isOutcomeUnknown(reason)) setUnknown(true);
      else key.current = newAttemptKey("replenishment-clear");
      setError(refusalSentence(reason, "The rule could not be removed. Try again."));
    },
  });

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (confirm.isPending) return;
        if (!next && unknown) void client.invalidateQueries({ queryKey: turnaroundKeys.root() });
        onOpenChange(next);
      }}
    >
      {open ? (
        <DialogContent
          size="sm"
          title={`Remove the reorder rule for ${item.name} at ${rule.warehouse_name}?`}
          description="It will stop appearing in reorder suggestions for this warehouse."
          footer={
            <>
              <DialogClose asChild>
                <Button variant="secondary" disabled={confirm.isPending}>
                  Keep rule
                </Button>
              </DialogClose>
              <Button
                variant="destructive-confirm"
                disabled={confirm.isPending}
                onClick={() => {
                  setError(null);
                  confirm.mutate();
                }}
              >
                {confirm.isPending ? "Removing…" : unknown ? "Try again" : "Remove rule"}
              </Button>
            </>
          }
        >
          <p className="m-0 text-sm text-text-2">
            Your reorder point and quantity are forgotten. You can add the rule again at any time.
          </p>
          {error ? <InlineError message={error} /> : null}
        </DialogContent>
      ) : null}
    </Dialog>
  );
}
