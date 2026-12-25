//! What only a person can say about a period: that everything is in the books,
//! why a sale carries no tax, whether credit is taken, and that the rounding to
//! two decimals is accepted. Only what changed is sent.

import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import {
  GST_ITC_CONDITIONS,
  gstReturnsApi,
  scaledMoney,
  type GstException,
  type GstHeads,
  type GstItcConditions,
  type GstReturnDetail,
  type GstReturnRef,
  type GstReviewChanges,
  type GstReviewDecisions,
  type GstZeroRateNature,
} from "@finops/api-client";
import {
  Button,
  Checkbox,
  Dialog,
  DialogClose,
  DialogContent,
  Disclosure,
  Field,
  InlineError,
  Input,
  Label,
  RadioGroup,
  RadioOption,
  Select,
} from "@finops/ui/primitives";

import { useAttempt } from "../../lib/attempt";
import { useActiveTenant } from "../../lib/ui-hooks";
import { counted } from "../setup/parts";
import { gstKeys, gstMessage, HEADS, periodWords } from "./api";
import { LIST, money } from "./Panels";

const NATURES: Array<{ value: GstZeroRateNature; label: string }> = [
  { value: "NIL_RATED", label: "Nil-rated" },
  { value: "EXEMPT", label: "Exempt" },
  { value: "NON_GST", label: "Outside GST" },
];
const NATURE_CODES = new Set(["no_gst_code", "zero_rate_nature_unknown"]);
const VOID_CODE = "voided_after_filing";
const REVERSE_CODE = "reverse_charge_credit_not_claimed";
const CONDITIONS = Object.keys(GST_ITC_CONDITIONS) as Array<keyof GstItcConditions>;

type CreditChoice = "CLAIM" | "NONE" | "LATER";

interface Form {
  sales: boolean;
  purchases: boolean;
  natures: Record<string, GstZeroRateNature>;
  voids: Record<string, boolean>;
  reverse: Record<string, boolean>;
  credit: CreditChoice;
  conditions: GstItcConditions;
  opening: GstHeads;
  rounding: boolean;
}

/** One line for each document an exception names. */
function documentsWith(
  exceptions: readonly GstException[],
  codes: (code: string) => boolean,
  decided: Record<string, unknown>,
): Array<{ id: string; name: string }> {
  const found = new Map<string, string>();
  for (const entry of exceptions)
    if (entry.header_id && (codes(entry.code) || entry.header_id in decided))
      found.set(entry.header_id, entry.reference ?? "Document");
  // Decided earlier, and no longer among the problems.
  for (const id of Object.keys(decided)) if (!found.has(id)) found.set(id, "Document");
  return [...found].map(([id, name]) => ({ id, name }));
}

const amountOk = (text: string) => /^\d*(\.\d{0,4})?$/.test(text.trim());
const plain = (text: string) => text.trim() || "0";
const sameAmount = (a: string, b: string) => scaledMoney(plain(a)) === scaledMoney(plain(b));

const formOf = (decisions: Partial<GstReviewDecisions>, rounding: boolean): Form => {
  const held = decisions.itc_attestation?.conditions;
  const conditions = Object.fromEntries(
    CONDITIONS.map((key) => [key, held?.[key] ?? false]),
  ) as GstItcConditions;
  return {
    sales: decisions.sales_complete ?? false,
    purchases: decisions.purchases_complete ?? false,
    natures: { ...decisions.outward_treatments },
    voids: { ...decisions.voids_acknowledged },
    reverse: { ...decisions.reverse_charge_credit },
    credit: decisions.claim_no_credit
      ? "NONE"
      : CONDITIONS.every((key) => conditions[key])
        ? "CLAIM"
        : "LATER",
    conditions,
    opening: decisions.opening_credit ?? { igst: "", cgst: "", sgst: "" },
    rounding,
  };
};

const changedKeys = <T,>(before: Record<string, T>, after: Record<string, T>) =>
  Object.fromEntries(Object.entries(after).filter(([key, value]) => before[key] !== value));

/** What the form changes, in the server's shape. */
export function reviewChanges(
  before: Form,
  after: Form,
  form: GstReturnRef["form"],
  roundingDigest: string | null,
): GstReviewChanges {
  const changes: GstReviewChanges = {};
  if (before.sales !== after.sales) changes.sales_complete = after.sales;
  if (before.purchases !== after.purchases) changes.purchases_complete = after.purchases;
  const maps = [
    ["outward_treatments", changedKeys(before.natures, after.natures)],
    ["voids_acknowledged", changedKeys(before.voids, after.voids)],
    ["reverse_charge_credit", changedKeys(before.reverse, after.reverse)],
  ] as const;
  for (const [key, changed] of maps) if (Object.keys(changed).length > 0) changes[key] = changed;
  if ((before.credit === "NONE") !== (after.credit === "NONE"))
    changes.claim_no_credit = after.credit === "NONE";
  // Not claiming now takes an earlier statement back.
  const stated =
    after.credit === "CLAIM"
      ? after.conditions
      : (Object.fromEntries(CONDITIONS.map((key) => [key, false])) as GstItcConditions);
  if (CONDITIONS.some((key) => before.conditions[key] !== stated[key]))
    changes.itc_attestation = { conditions: { ...stated } };
  if (HEADS.some(({ key }) => !sameAmount(before.opening[key], after.opening[key])))
    changes.opening_credit = Object.fromEntries(
      HEADS.map(({ key }) => [key, plain(after.opening[key])]),
    );
  if (before.rounding !== after.rounding && roundingDigest)
    changes.rounding_accepted = { [form]: after.rounding ? roundingDigest : null };
  return changes;
}

function Tick({
  id,
  label,
  checked,
  disabled,
  onChange,
}: {
  id: string;
  label: string;
  checked: boolean;
  disabled: boolean;
  onChange: (checked: boolean) => void;
}): React.JSX.Element {
  return (
    <div className="flex items-start gap-1">
      <Checkbox
        id={id}
        checked={checked}
        disabled={disabled}
        onCheckedChange={(next) => onChange(next === true)}
      />
      <Label htmlFor={id} className="min-w-0 flex-1 py-2 font-normal">
        {label}
      </Label>
    </div>
  );
}

function Group({
  title,
  children,
}: {
  title: string;
  children: React.ReactNode;
}): React.JSX.Element {
  return (
    <fieldset className="m-0 flex min-w-0 flex-col gap-1 border-0 border-t border-border p-0 pt-4">
      <legend className="float-left mb-1 p-0 text-sm font-semibold text-text">{title}</legend>
      <div className="clear-both flex flex-col gap-1">{children}</div>
    </fieldset>
  );
}

export function ReviewDialog({
  returnRef,
  detail,
  onReload,
  onClose,
  onCloseFocus,
}: {
  returnRef: GstReturnRef;
  detail: GstReturnDetail;
  onReload: () => Promise<unknown>;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const attempt = useAttempt("tax.return.review");
  const prepared = detail.version ? detail : null;
  const rounding = prepared && prepared.rounding.count > 0 ? prepared.rounding : null;
  const { version, decisions } = detail.review;
  const [before] = useState(() => formOf(decisions, rounding?.accepted ?? false));
  const [form, setForm] = useState(before);
  const [touched, setTouched] = useState(false);
  const set = (patch: Partial<Form>) => setForm((held) => ({ ...held, ...patch }));
  const exceptions = prepared?.exceptions ?? [];
  const natured = documentsWith(exceptions, (code) => NATURE_CODES.has(code), before.natures);
  const voided = documentsWith(exceptions, (code) => code === VOID_CODE, before.voids);
  const purchases = returnRef.form === "GSTR3B";
  const reversed = purchases
    ? documentsWith(exceptions, (code) => code === REVERSE_CODE, before.reverse)
    : [];

  const allMet = CONDITIONS.every((key) => form.conditions[key]);
  const conditionsError = form.credit === "CLAIM" && !allMet;
  const openingError = HEADS.some(({ key }) => !amountOk(form.opening[key]));
  const changes = reviewChanges(before, form, returnRef.form, rounding?.digest ?? null);
  const unchanged = Object.keys(changes).length === 0;

  const save = useMutation({
    mutationFn: () => {
      const input = {
        registration_id: returnRef.registration_id,
        period_start: returnRef.period_start,
        period_months: returnRef.period_months,
        expected_version: version,
        changes,
      };
      return attempt.hold(input, (key) => gstReturnsApi.review(input, key));
    },
    meta: { success: "Review saved" },
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: gstKeys.all(tenant) });
      onClose();
    },
  });
  const submit = () => {
    setTouched(true);
    if (!conditionsError && !openingError) save.mutate();
  };
  const busy = save.isPending;

  return (
    <Dialog open onOpenChange={(open) => !open && !busy && onClose()}>
      <DialogContent
        title={`Review ${periodWords(returnRef)}`}
        size="lg"
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={busy}>Cancel</Button>
            </DialogClose>
            <Button variant="primary" pending={busy} disabled={unchanged} onClick={submit}>
              Save review
            </Button>
          </>
        }
      >
        <div className="flex flex-col gap-1">
          <Tick
            id="gst-sales"
            label="Every sale and credit note of this period is in the books"
            checked={form.sales}
            disabled={busy}
            onChange={(sales) => set({ sales })}
          />
          <Tick
            id="gst-purchases"
            label="Every purchase and vendor credit of this period is in the books"
            checked={form.purchases}
            disabled={busy}
            onChange={(next) => set({ purchases: next })}
          />
        </div>

        {natured.length > 0 ? (
          <Group title="Why these carry no tax">
            {natured.map(({ id, name }) => (
              <Field key={id} label={name}>
                {(control) => (
                  <Select
                    id={control.id}
                    value={form.natures[id] ?? null}
                    onValueChange={(value) =>
                      set({ natures: { ...form.natures, [id]: value as GstZeroRateNature } })
                    }
                    placeholder="Choose"
                    options={NATURES}
                    disabled={busy}
                  />
                )}
              </Field>
            ))}
          </Group>
        ) : null}

        {voided.length > 0 ? (
          <Group title="Cancelled after an earlier return was filed">
            {voided.map(({ id, name }) => (
              <Tick
                key={id}
                id={`gst-void-${id}`}
                label={`I have seen that ${name} was cancelled`}
                checked={form.voids[id] ?? false}
                disabled={busy}
                onChange={(seen) => set({ voids: { ...form.voids, [id]: seen } })}
              />
            ))}
          </Group>
        ) : null}

        {purchases ? (
          <Group title="Input credit">
            <RadioGroup
              aria-label="Input credit"
              value={form.credit}
              onValueChange={(value) => set({ credit: value as CreditChoice })}
              disabled={busy}
            >
              <RadioOption
                value="CLAIM"
                title="Claim it on matched purchases"
                description="Only bills that agree with GSTR-2B and that you have not left out."
              />
              <RadioOption value="NONE" title="Claim none this period" />
              <RadioOption value="LATER" title="Not decided yet" />
            </RadioGroup>
            {form.credit === "CLAIM" ? (
              <fieldset className="m-0 mt-2 flex min-w-0 flex-col border-0 p-0">
                <legend className="p-0 text-sm font-medium text-text">
                  You confirm, for every bill claimed
                </legend>
                {CONDITIONS.map((key) => (
                  <Tick
                    key={key}
                    id={`gst-itc-${key}`}
                    label={GST_ITC_CONDITIONS[key]}
                    checked={form.conditions[key]}
                    disabled={busy}
                    onChange={(met) => set({ conditions: { ...form.conditions, [key]: met } })}
                  />
                ))}
                {touched && conditionsError ? (
                  <p role="alert" className="text-sm text-danger">
                    Confirm each one, or claim none.
                  </p>
                ) : null}
              </fieldset>
            ) : null}
            {reversed.map(({ id, name }) => (
              <Tick
                key={id}
                id={`gst-rcm-${id}`}
                label={`Claim the reverse charge paid on ${name}`}
                checked={form.reverse[id] ?? false}
                disabled={busy}
                onChange={(claimed) => set({ reverse: { ...form.reverse, [id]: claimed } })}
              />
            ))}
            <Disclosure
              summary="Balance of the credit ledger"
              defaultOpen={exceptions.some((entry) => /^opening_credit/.test(entry.code))}
            >
              <div className="grid gap-3 sm:grid-cols-3">
                {HEADS.map(({ key, label }) => (
                  <Field
                    key={key}
                    label={label}
                    error={
                      touched && !amountOk(form.opening[key])
                        ? "Enter an amount such as 1000.00."
                        : null
                    }
                  >
                    {(control) => (
                      <Input
                        {...control}
                        inputMode="decimal"
                        autoComplete="off"
                        className="text-right tabular-nums"
                        value={form.opening[key]}
                        disabled={busy}
                        onChange={(event) =>
                          set({ opening: { ...form.opening, [key]: event.target.value } })
                        }
                      />
                    )}
                  </Field>
                ))}
              </div>
            </Disclosure>
          </Group>
        ) : null}

        {rounding ? (
          <Group title="Rounding">
            <Tick
              id="gst-rounding"
              label={`Accept rounding ${counted(rounding.count, "amount")} to two decimals. It changes the total by ${money(rounding.difference)}.`}
              checked={form.rounding}
              disabled={busy}
              onChange={(accepted) => set({ rounding: accepted })}
            />
            <Disclosure summary="Which amounts">
              <ul aria-label="Rounded amounts" className={LIST}>
                {rounding.rows.map((row, index) => (
                  <li
                    key={index}
                    className="flex items-center justify-between gap-3 border-b border-border py-2 text-sm"
                  >
                    <span className="min-w-0 break-words text-text">
                      {[row.table, row.row, row.field].filter(Boolean).join(" · ")}
                    </span>
                    <span className="shrink-0 tabular-nums text-text-2">
                      {row.exact} to {row.rounded}
                    </span>
                  </li>
                ))}
              </ul>
            </Disclosure>
          </Group>
        ) : null}
        {save.isError ? (
          <InlineError
            message={gstMessage(save.error)}
            action={
              <Button size="compact" onClick={() => void onReload().then(onClose)}>
                Reload
              </Button>
            }
          />
        ) : null}
      </DialogContent>
    </Dialog>
  );
}
