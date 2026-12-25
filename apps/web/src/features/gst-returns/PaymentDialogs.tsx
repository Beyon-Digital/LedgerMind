//! Records the tax the person paid on the GST portal for a filed GSTR-3B, or
//! undoes such a record. Nothing is paid from here: the entry it posts says what
//! left the bank and which credit was used.

import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import {
  gstReturnsApi,
  scaledMoney,
  type GstHeads,
  type GstLiability,
  type GstReturnRef,
  type GstSettlement,
} from "@finops/api-client";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  Disclosure,
  EntityPicker,
  Field,
  InlineError,
  Input,
  Textarea,
  type PickerItem,
} from "@finops/ui/primitives";

import { useAttempt } from "../../lib/attempt";
import { usePrimaryBook } from "../../lib/finance";
import { invalidateLedgerWrites, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { isCalendarDate } from "../money-out/billEntry";
import { searchAccounts } from "../suite/api";
import { gstKeys, gstMessage, HEADS, noTax, periodWords } from "./api";
import { EvidenceField, type KeptDocument } from "./EvidenceField";
import { HeadsTable } from "./Panels";

const NONE: GstHeads = { igst: "", cgst: "", sgst: "" };
const RUPEE = 10_000n;
const WHOLE_RUPEES = "The portal takes whole rupees.";

const amountOk = (text: string) => /^\d*(\.\d{0,4})?$/.test(text.trim());
const plain = (text: string) => text.trim() || "0";
/** `1250.5000` as a person would type it. */
const typed = (amount: string) =>
  amount.includes(".") ? amount.replace(/0+$/, "").replace(/\.$/, "") : amount;
const headsOf = (value: GstHeads): GstHeads => ({
  igst: plain(value.igst),
  cgst: plain(value.cgst),
  sgst: plain(value.sgst),
});

/** How the cash paid compares with the cash worked out. */
export function comparePaid(paid: GstHeads, computed: GstHeads): "SAME" | "ROUNDED" | "DIFFERENT" {
  const gaps = HEADS.map(({ key }) => scaledMoney(plain(paid[key])) - scaledMoney(computed[key]));
  if (gaps.every((gap) => gap === 0n)) return "SAME";
  return gaps.every((gap) => gap < RUPEE && gap > -RUPEE) ? "ROUNDED" : "DIFFERENT";
}

function useChartAccounts(type: "ASSET" | "EXPENSE") {
  const book = usePrimaryBook();
  return async (query: string, signal: AbortSignal): Promise<PickerItem[]> => {
    const page = await searchAccounts(
      { q: query || undefined, account_type: type, limit: 20 },
      { signal },
      book.data ?? null,
    );
    return page.items
      .filter((account) => account.is_active)
      .map((account) => ({
        id: account.id,
        label: account.account_name,
        detail: account.account_number,
      }));
  };
}

function AccountField({
  label,
  type,
  value,
  onChange,
  error,
  disabled,
}: {
  label: string;
  type: "ASSET" | "EXPENSE";
  value: PickerItem | null;
  onChange: (account: PickerItem | null) => void;
  error: string | null;
  disabled: boolean;
}): React.JSX.Element {
  const search = useChartAccounts(type);
  return (
    <Field label={label} required error={error}>
      {(control) => (
        <EntityPicker
          id={control.id}
          aria-describedby={control["aria-describedby"]}
          value={value}
          onChange={onChange}
          search={search}
          disabled={disabled}
          placeholder="Choose an account"
          searchPlaceholder="Search accounts"
          emptyText="No accounts found"
        />
      )}
    </Field>
  );
}

function HeadInputs({
  legend,
  value,
  onChange,
  touched,
  disabled,
}: {
  legend: string;
  value: GstHeads;
  onChange: (value: GstHeads) => void;
  touched: boolean;
  disabled: boolean;
}): React.JSX.Element {
  return (
    <fieldset className="m-0 flex min-w-0 flex-col gap-2 border-0 p-0">
      <legend className="mb-2 p-0 text-sm font-medium text-text">{legend}</legend>
      <div className="grid gap-2 sm:grid-cols-3">
        {HEADS.map(({ key, label }) => (
          <Field
            key={key}
            label={label}
            error={touched && !amountOk(value[key]) ? "Not an amount" : null}
          >
            {(control) => (
              <Input
                {...control}
                aria-label={`${legend}, ${label}`}
                inputMode="decimal"
                autoComplete="off"
                className="text-right tabular-nums"
                value={value[key]}
                disabled={disabled}
                onChange={(event) => onChange({ ...value, [key]: event.target.value })}
              />
            )}
          </Field>
        ))}
      </div>
    </fieldset>
  );
}

export function PaymentDialog({
  returnRef,
  liability,
  onClose,
  onCloseFocus,
}: {
  returnRef: GstReturnRef;
  liability: GstLiability;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const attempt = useAttempt("tax.return.settle");
  const nothingDue = noTax(liability.cash);
  const [paidOn, setPaidOn] = useState("");
  const [paid, setPaid] = useState<GstHeads>(() => ({
    igst: typed(liability.cash.igst),
    cgst: typed(liability.cash.cgst),
    sgst: typed(liability.cash.sgst),
  }));
  const [reason, setReason] = useState<string | null>(null);
  const [account, setAccount] = useState<PickerItem | null>(null);
  const [cpin, setCpin] = useState("");
  const [cin, setCin] = useState("");
  const [interest, setInterest] = useState(NONE);
  const [interestAccount, setInterestAccount] = useState<PickerItem | null>(null);
  const [lateFee, setLateFee] = useState(NONE);
  const [lateFeeAccount, setLateFeeAccount] = useState<PickerItem | null>(null);
  const [documents, setDocuments] = useState<KeptDocument[]>([]);
  const [touched, setTouched] = useState(false);

  const amountsOk = [paid, interest, lateFee].every((heads) =>
    HEADS.every(({ key }) => amountOk(heads[key])),
  );
  const compared = amountsOk ? comparePaid(paid, liability.cash) : "SAME";
  // Paise lost to the portal's whole rupees explain themselves.
  const why = reason ?? (compared === "ROUNDED" ? WHOLE_RUPEES : "");
  const hasInterest = amountsOk && !noTax(headsOf(interest));
  const hasLateFee = amountsOk && !noTax(headsOf(lateFee));
  const moneyLeft = amountsOk && (!noTax(headsOf(paid)) || hasInterest || hasLateFee);
  const errors = {
    paidOn: isCalendarDate(paidOn) ? null : "Enter the date you paid.",
    account: moneyLeft && !account ? "Choose the account it was paid from." : null,
    reason: compared !== "SAME" && !why.trim() ? "Say why the amounts differ." : null,
    interest: hasInterest && !interestAccount ? "Choose an expense account." : null,
    lateFee: hasLateFee && !lateFeeAccount ? "Choose an expense account." : null,
    documents: documents.length > 0 ? null : "Attach the challan or its receipt.",
  };

  const record = useMutation({
    mutationFn: () => {
      const challan = {
        ...(cpin.trim() ? { cpin: cpin.trim() } : {}),
        ...(cin.trim() ? { cin: cin.trim() } : {}),
      };
      const input = {
        registration_id: returnRef.registration_id,
        period_start: returnRef.period_start,
        period_months: returnRef.period_months,
        payment_date: paidOn,
        ...(moneyLeft ? { cash_account_id: account!.id } : {}),
        ...(Object.keys(challan).length > 0 ? { challans: [challan] } : {}),
        evidence_ids: documents.map((entry) => entry.evidence_id),
        cash_paid: headsOf(paid),
        ...(hasInterest
          ? { interest: headsOf(interest), interest_account_id: interestAccount!.id }
          : {}),
        ...(hasLateFee
          ? { late_fee: headsOf(lateFee), late_fee_account_id: lateFeeAccount!.id }
          : {}),
        ...(compared !== "SAME" ? { difference_reason: why.trim() } : {}),
      };
      return attempt.hold(input, (key) => gstReturnsApi.settle(input, key));
    },
    meta: { success: "Payment recorded" },
    onSuccess: async () => {
      void client.invalidateQueries({ queryKey: workspaceKeys.banking(tenant) });
      void invalidateLedgerWrites(client, tenant);
      await client.invalidateQueries({ queryKey: gstKeys.all(tenant) });
      onClose();
    },
  });
  const submit = () => {
    setTouched(true);
    if (amountsOk && !Object.values(errors).some(Boolean)) record.mutate();
  };
  const busy = record.isPending;
  return (
    <Dialog open onOpenChange={(open) => !open && !busy && onClose()}>
      <DialogContent
        title={`Record payment for ${periodWords(returnRef)}`}
        description="LedgerMind pays nothing. This posts the payment you made on the portal, and the credit it used."
        size="lg"
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={busy}>Cancel</Button>
            </DialogClose>
            <Button variant="primary" pending={busy} onClick={submit}>
              Record payment
            </Button>
          </>
        }
      >
        <HeadsTable
          label="What was worked out"
          rows={[
            { label: "Tax on sales", heads: liability.output_tax },
            ...(noTax(liability.reverse_charge)
              ? []
              : [{ label: "Reverse charge", heads: liability.reverse_charge }]),
            { label: "To pay in cash", heads: liability.cash, strong: true },
          ]}
        />
        <Field label="Paid on" required error={touched ? errors.paidOn : null}>
          {(control) => (
            <Input
              {...control}
              type="date"
              value={paidOn}
              disabled={busy}
              onChange={(event) => setPaidOn(event.target.value)}
            />
          )}
        </Field>
        {nothingDue ? null : (
          <HeadInputs
            legend="Cash paid"
            value={paid}
            onChange={setPaid}
            touched={touched}
            disabled={busy}
          />
        )}
        {compared !== "SAME" ? (
          <Field
            label="Why it is not the amount worked out"
            required
            error={touched ? errors.reason : null}
          >
            {(control) => (
              <Textarea
                {...control}
                value={why}
                maxLength={500}
                disabled={busy}
                onChange={(event) => setReason(event.target.value)}
              />
            )}
          </Field>
        ) : null}
        {moneyLeft ? (
          <AccountField
            label="Paid from"
            type="ASSET"
            value={account}
            onChange={setAccount}
            error={touched ? errors.account : null}
            disabled={busy}
          />
        ) : null}
        <EvidenceField
          label="Challan or receipt"
          add="Attach the challan"
          documents={documents}
          onChange={setDocuments}
          disabled={busy}
          error={touched ? errors.documents : null}
        />
        <Disclosure summary="Interest, late fee and challan numbers">
          <HeadInputs
            legend="Interest"
            value={interest}
            onChange={setInterest}
            touched={touched}
            disabled={busy}
          />
          {hasInterest ? (
            <AccountField
              label="Interest goes to"
              type="EXPENSE"
              value={interestAccount}
              onChange={setInterestAccount}
              error={touched ? errors.interest : null}
              disabled={busy}
            />
          ) : null}
          <HeadInputs
            legend="Late fee"
            value={lateFee}
            onChange={setLateFee}
            touched={touched}
            disabled={busy}
          />
          {hasLateFee ? (
            <AccountField
              label="Late fee goes to"
              type="EXPENSE"
              value={lateFeeAccount}
              onChange={setLateFeeAccount}
              error={touched ? errors.lateFee : null}
              disabled={busy}
            />
          ) : null}
          <div className="grid gap-3 sm:grid-cols-2">
            <Field label="CPIN">
              {(control) => (
                <Input
                  {...control}
                  value={cpin}
                  maxLength={50}
                  autoComplete="off"
                  disabled={busy}
                  onChange={(event) => setCpin(event.target.value)}
                />
              )}
            </Field>
            <Field label="CIN">
              {(control) => (
                <Input
                  {...control}
                  value={cin}
                  maxLength={50}
                  autoComplete="off"
                  disabled={busy}
                  onChange={(event) => setCin(event.target.value)}
                />
              )}
            </Field>
          </div>
        </Disclosure>
        {touched && (errors.interest || errors.lateFee || !amountsOk) ? (
          <InlineError message="Check the amounts and accounts above." />
        ) : null}
        {record.isError ? <InlineError message={gstMessage(record.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}

export function UndoPaymentDialog({
  returnRef,
  settlement,
  onClose,
  onCloseFocus,
}: {
  returnRef: GstReturnRef;
  settlement: GstSettlement;
  onClose: () => void;
  onCloseFocus: (event: Event) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const attempt = useAttempt("tax.return.settlement.reverse");
  const [date, setDate] = useState(settlement.payment_date);
  const [reason, setReason] = useState("");
  const [touched, setTouched] = useState(false);
  const undo = useMutation({
    mutationFn: () => {
      const input = {
        registration_id: returnRef.registration_id,
        period_start: returnRef.period_start,
        period_months: returnRef.period_months,
        settlement_id: settlement.settlement_id,
        reversal_date: date,
        reason: reason.trim(),
      };
      return attempt.hold(input, (key) => gstReturnsApi.reverseSettlement(input, key));
    },
    meta: { success: "Payment record undone" },
    onSuccess: async () => {
      void client.invalidateQueries({ queryKey: workspaceKeys.banking(tenant) });
      void invalidateLedgerWrites(client, tenant);
      await client.invalidateQueries({ queryKey: gstKeys.all(tenant) });
      onClose();
    },
  });
  const errors = {
    date: isCalendarDate(date) ? null : "Enter a date.",
    reason: reason.trim() ? null : "Say why.",
  };
  const submit = () => {
    setTouched(true);
    if (!errors.date && !errors.reason) undo.mutate();
  };
  return (
    <Dialog open onOpenChange={(open) => !open && !undo.isPending && onClose()}>
      <DialogContent
        title="Undo this payment record?"
        description="The opposite entry is posted. The payment itself is not touched, and you can record it again."
        size="sm"
        onCloseAutoFocus={onCloseFocus}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={undo.isPending}>Cancel</Button>
            </DialogClose>
            <Button variant="destructive-confirm" pending={undo.isPending} onClick={submit}>
              Undo record
            </Button>
          </>
        }
      >
        <Field label="Date of the opposite entry" required error={touched ? errors.date : null}>
          {(control) => (
            <Input
              {...control}
              type="date"
              value={date}
              disabled={undo.isPending}
              onChange={(event) => setDate(event.target.value)}
            />
          )}
        </Field>
        <Field label="Reason" required error={touched ? errors.reason : null}>
          {(control) => (
            <Textarea
              {...control}
              value={reason}
              maxLength={500}
              disabled={undo.isPending}
              onChange={(event) => setReason(event.target.value)}
            />
          )}
        </Field>
        {undo.isError ? <InlineError message={gstMessage(undo.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}
