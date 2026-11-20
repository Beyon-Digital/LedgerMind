//! `screen.bill-new` — enter a vendor bill by hand.
//!
//! Save is two commands: `commercial.document.draft` (kind BILL), then
//! `payables.bill.register` over that draft. The bill then goes to the usual
//! review, submit, approve and post lifecycle on `BillReviewPage`. If the draft
//! saves but registering fails, the draft is kept and "Try again" re-runs only
//! the register step. Totals are never worked out here; the server does that.

import { useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Plus, X } from "lucide-react";

import { PageHeader } from "@finops/ui";
import {
  Button,
  EntityPicker,
  Field,
  InlineError,
  Input,
  Select,
  Skeleton,
  type PickerItem,
} from "@finops/ui/primitives";

import { usePrimaryBook } from "../../lib/finance";
import { getPreferences } from "../../lib/preferences";
import { invalidateMoneyInWrites, stale, workspaceKeys } from "../../lib/query";
import { navigate, useSearch } from "../../lib/router";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { getDocumentHeader, listDocumentLines } from "../money-in/api";
import { useTotalsPreview } from "../money-in/InvoiceTotalsPreview";
import { PayeePicker, type PayeeOption } from "../suite/PayeePicker";
import { failureMessage, succeeded } from "../suite/api";
import { priceFor, trimPrice } from "../items/itemModel";
import { ItemPicker } from "../suite/ItemPicker";
import { LineTaxSection } from "../suite/LineTaxSection";
import { describeTaxRefusal } from "../suite/lineTax";
import { BillFromOrderDialog } from "../purchases/BillFromOrderDialog";
import { loadOrderForBill, type OrderForBill } from "../purchases/billFromOrder";
import { matchKeys } from "../purchases/matchApi";
import { AddVendorDialog } from "./AddVendorDialog";
import {
  draftHeaderId,
  draftManualBill,
  hasErrors,
  readRegisterOutcome,
  registerManualBill,
  searchExpenseAccounts,
  searchVendors,
  validateBill,
  type BillFormValues,
  type BillLineValues,
} from "./billEntry";

const COMMON_CURRENCIES = [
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

const BILLS_PATH = "/app/money/bills";

/** The saved draft's tax by line, editable until the bill is registered: the
 * way out when the tax rules refused to register it. */
function DraftTaxPanel({
  tenant,
  headerId,
  onChanged,
}: {
  tenant: string;
  headerId: string;
  onChanged: () => void;
}): React.JSX.Element {
  const queryClient = useQueryClient();
  const documentKey = workspaceKeys.moneyDocument(headerId, tenant);
  const header = useQuery({
    queryKey: [...documentKey, "header"],
    staleTime: stale.feed,
    queryFn: ({ signal }) => getDocumentHeader(headerId, { signal }),
  });
  const lines = useQuery({
    queryKey: [...documentKey, "lines"],
    staleTime: stale.feed,
    queryFn: ({ signal }) => listDocumentLines(headerId, { signal }),
  });
  const preview = useTotalsPreview(
    tenant,
    headerId,
    header.data?.row_version ?? 0,
    header.data != null,
  );
  if (header.isError || lines.isError) {
    return (
      <InlineError
        message={`Couldn’t load the tax for this draft. ${queryError(header.error ?? lines.error)}`}
        action={
          <Button
            size="compact"
            onClick={() => {
              void header.refetch();
              void lines.refetch();
            }}
          >
            Try again
          </Button>
        }
      />
    );
  }
  if (!header.data || !lines.data) {
    return (
      <div role="status" aria-label="Loading tax" className="flex flex-col gap-3">
        <Skeleton className="h-6 w-full" />
        <Skeleton className="h-10 w-full" />
      </div>
    );
  }
  return (
    <LineTaxSection
      target={{
        headerId,
        version: header.data.row_version,
        bookId: header.data.book_id,
      }}
      currency={header.data.currency}
      lines={lines.data}
      query={preview}
      action="register"
      onChanged={async () => {
        await invalidateMoneyInWrites(queryClient, tenant);
        onChanged();
      }}
    />
  );
}

/** What the last save attempt left the screen saying. */
type Notice =
  | { kind: "invalid"; message: string }
  | { kind: "draft-failed"; message: string }
  | { kind: "register-failed"; message: string }
  | { kind: "conflict"; message: string; billId: string | null }
  | { kind: "already"; message: string; billId: string };

export function BillNewPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const queryClient = useQueryClient();
  const book = usePrimaryBook();
  const prefs = useQuery({
    queryKey: workspaceKeys.preferences(tenant),
    queryFn: ({ signal }) => getPreferences({ signal }),
    staleTime: stale.accounts,
  });

  const rowIds = useRef(0);
  const newLine = (): BillLineValues => ({
    rowId: rowIds.current++,
    description: "",
    quantity: "1",
    unitPrice: "",
    account: null,
    catalogItem: null,
  });

  const [vendor, setVendor] = useState<PickerItem | null>(null);
  const [payee, setPayee] = useState<PayeeOption | null>(null);
  const [vendorReference, setVendorReference] = useState("");
  const [invoiceDate, setInvoiceDate] = useState("");
  const [dueDate, setDueDate] = useState("");
  const [currency, setCurrency] = useState<string | null>(null);
  const [memo, setMemo] = useState("");
  const [lines, setLines] = useState<BillLineValues[]>(() => [newLine()]);
  const [addingVendor, setAddingVendor] = useState(false);
  const [pickingOrder, setPickingOrder] = useState(false);
  const [chosenOrder, setChosenOrder] = useState<string | null>(null);
  /** The order whose lines are in the form, once they have been filled in. */
  const [filledFrom, setFilledFrom] = useState<OrderForBill | null>(null);

  const [submitted, setSubmitted] = useState(false);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<Notice | null>(null);
  /** The saved draft, once `commercial.document.draft` has succeeded. */
  const [draftId, setDraftId] = useState<string | null>(null);
  /** The saved draft's tax is shown for choosing after the tax rules refused to register it. */
  const [taxPanel, setTaxPanel] = useState(false);
  const draftEpoch = useRef(0);
  const registerEpoch = useRef(0);
  const referenceInput = useRef<HTMLInputElement>(null);

  const effectiveCurrency = currency ?? prefs.data?.base_currency ?? null;
  const currencyCodes: string[] = [...COMMON_CURRENCIES];
  if (effectiveCurrency && !currencyCodes.includes(effectiveCurrency)) {
    currencyCodes.push(effectiveCurrency);
  }
  const currencyOptions = currencyCodes.map((code) => ({ value: code, label: code }));

  const values: BillFormValues = {
    vendor,
    vendorReference,
    invoiceDate,
    dueDate,
    currency: effectiveCurrency,
    memo,
    lines,
  };
  const errors = validateBill(values);
  const show = submitted;
  /** The draft's own fields freeze once it is saved; the register details stay editable. */
  const locked = draftId != null;
  const bookId = book.data ?? null;
  const noBook = !book.isLoading && !book.isError && bookId == null;

  const orderParam = new URLSearchParams(useSearch()).get("po");
  const orderId = chosenOrder ?? orderParam;
  const fromOrder = useQuery({
    queryKey: [...matchKeys.root(), "bill-from-order", orderId, bookId],
    staleTime: stale.accounts,
    enabled: orderId != null && !book.isLoading,
    queryFn: ({ signal }) => loadOrderForBill(orderId as string, bookId, { signal }),
  });
  // Fill the form once for each order that is chosen: the first time its data is
  // here, never again while the person edits.
  if (fromOrder.data && filledFrom?.order.po_id !== fromOrder.data.order.po_id) {
    const data = fromOrder.data;
    setFilledFrom(data);
    setVendor({ id: data.order.party_id, label: data.order.vendor_name ?? "Vendor" });
    setPayee(null);
    setCurrency(data.order.currency);
    if (data.lines.length > 0) {
      setLines(
        data.lines.map((line) => ({
          rowId: rowIds.current++,
          description: line.description,
          quantity: line.quantity,
          unitPrice: line.unitPrice,
          account: line.toGrni ? data.grni : null,
          catalogItem: null,
          catalogItemId: line.catalogItemId,
          uomCode: line.uomCode,
          sourceLineRef: line.sourceLineRef,
        })),
      );
    }
  }

  const updateLine = (rowId: number, patch: Partial<BillLineValues>) =>
    setLines((prev) => prev.map((l) => (l.rowId === rowId ? { ...l, ...patch } : l)));

  const finishWith = async (path: string) => {
    await queryClient.invalidateQueries({
      queryKey: [...workspaceKeys.tenant(tenant), "money-out"],
    });
    navigate(path);
  };

  const register = async (headerId: string): Promise<void> => {
    let result;
    try {
      result = await registerManualBill(
        {
          headerId,
          vendorReference,
          invoiceDate,
          beneficiaryId: payee?.id ?? null,
        },
        registerEpoch.current,
      );
    } catch (reason) {
      // Unknown outcome: keep the key so a retry replays it.
      setNotice({
        kind: "register-failed",
        message: `Your draft is saved, but the bill isn't registered yet. ${queryError(reason)}`,
      });
      return;
    }
    if (!succeeded(result)) {
      registerEpoch.current += 1;
      // A refusal of the tax rules says which line needs what, and the draft's
      // tax can be chosen right here before trying again.
      const refusal = describeTaxRefusal(failureMessage(result), { action: "register" });
      if (refusal) setTaxPanel(true);
      setNotice({
        kind: "register-failed",
        message: `Your draft is saved, but the bill isn't registered yet. ${
          refusal ? refusal.sentence : failureMessage(result)
        }`,
      });
      return;
    }
    const outcome = readRegisterOutcome(result);
    switch (outcome.kind) {
      case "registered":
        await finishWith(`${BILLS_PATH}/${outcome.billId}`);
        return;
      case "suspect":
        // The existing duplicate page explains the match and offers the decision.
        await finishWith(`${BILLS_PATH}/${outcome.billId}/duplicate`);
        return;
      case "already":
        setNotice({
          kind: "already",
          billId: outcome.billId,
          message: `You already entered a bill from ${vendor?.label ?? "this vendor"} with the reference "${vendorReference.trim()}" and the same amount, so no second bill was created.`,
        });
        return;
      case "conflict":
        setNotice({
          kind: "conflict",
          billId: outcome.existingBillId,
          message: `You already have a bill from ${vendor?.label ?? "this vendor"} with the reference "${vendorReference.trim()}", but with a different amount or date. This one wasn't registered. Change the reference if it is a different invoice.`,
        });
        return;
      case "unknown":
        setNotice({
          kind: "register-failed",
          message:
            "Your draft is saved, but the server didn't say which bill it became. Check the bills list before trying again.",
        });
    }
  };

  const save = async () => {
    setSubmitted(true);
    setNotice(null);
    if (hasErrors(errors)) {
      setNotice({ kind: "invalid", message: "Fix the fields marked below, then save again." });
      return;
    }
    if (!bookId) return;
    setBusy(true);
    try {
      let headerId = draftId;
      if (!headerId) {
        let drafted;
        try {
          drafted = await draftManualBill(values, bookId, draftEpoch.current);
        } catch (reason) {
          setNotice({
            kind: "draft-failed",
            message: `Nothing was saved. ${queryError(reason)}`,
          });
          return;
        }
        if (!succeeded(drafted)) {
          draftEpoch.current += 1;
          setNotice({
            kind: "draft-failed",
            message: `Nothing was saved. ${failureMessage(drafted)}`,
          });
          return;
        }
        headerId = draftHeaderId(drafted);
        if (!headerId) {
          setNotice({
            kind: "draft-failed",
            message: "The draft was saved, but its reference didn't come back. Save again.",
          });
          return;
        }
        setDraftId(headerId);
      }
      await register(headerId);
    } finally {
      setBusy(false);
    }
  };

  const editDetails = () => {
    setDraftId(null);
    setNotice(null);
    setTaxPanel(false);
  };

  const disabled = busy;
  const saveLabel = !draftId ? "Save bill" : notice ? "Try again" : "Register bill";

  return (
    <div className="lm-page">
      <PageHeader
        title="Enter a bill"
        subtitle="Record a vendor invoice by hand. You review it before it goes for approval."
      />

      <form
        noValidate
        className="flex max-w-reading flex-col gap-8"
        onSubmit={(event) => {
          event.preventDefault();
          // Dialogs inside the form's React tree (add payee) bubble their own submits here.
          if (event.target !== event.currentTarget) return;
          void save();
        }}
      >
        <section aria-label="Bill from purchase order" className="flex flex-col gap-3">
          <div>
            <Button
              variant="secondary"
              disabled={disabled || locked}
              onClick={() => setPickingOrder(true)}
            >
              Bill from purchase order
            </Button>
          </div>
          {orderId != null && fromOrder.isPending ? (
            <p role="status" className="m-0 text-sm text-text-2">
              Loading the order…
            </p>
          ) : null}
          {orderId != null && fromOrder.error ? (
            <InlineError
              message={`Couldn't fill in the bill from the order. ${queryError(fromOrder.error)}`}
              action={
                <Button size="compact" onClick={() => void fromOrder.refetch()}>
                  Try again
                </Button>
              }
            />
          ) : null}
          {filledFrom ? (
            <p role="status" className="m-0 max-w-prose-spec text-sm text-text-2">
              {filledFrom.lines.length === 0
                ? `Everything received on ${filledFrom.order.po_ref ? `order ${filledFrom.order.po_ref}` : "this order"} has already been billed.`
                : `Filled in from ${filledFrom.order.po_ref ? `order ${filledFrom.order.po_ref}` : "the order"}: what was received and not yet billed, at the order's price. Change anything that differs from the vendor's invoice.`}
              {filledFrom.lines.some((line) => line.toGrni) && !filledFrom.grni
                ? " No goods received not invoiced account is set, so choose an account on each line."
                : ""}
              {filledFrom.lines.some((line) => !line.toGrni)
                ? " Lines for goods that were not booked to goods received not invoiced have no account; choose one."
                : ""}
            </p>
          ) : null}
        </section>

        <section aria-labelledby="bill-new-invoice" className="flex flex-col gap-4">
          <h2 id="bill-new-invoice" className="text-xl font-semibold text-text">
            Invoice
          </h2>
          <Field label="Vendor" required error={show ? errors.vendor : null}>
            {(control) => (
              <EntityPicker<PickerItem>
                {...control}
                value={vendor}
                onChange={(next) => {
                  setVendor(next);
                  setPayee(null);
                }}
                search={(query, signal) => searchVendors(query, { signal })}
                placeholder="Choose a vendor"
                searchPlaceholder="Search vendors"
                emptyText="No vendors found"
                disabled={disabled || locked}
                footer={
                  <Button
                    variant="ghost"
                    size="compact"
                    className="w-full justify-start"
                    onClick={() => setAddingVendor(true)}
                  >
                    <Plus aria-hidden="true" />
                    Add vendor
                  </Button>
                }
              />
            )}
          </Field>
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <Field
              label="Vendor invoice number"
              required
              error={show ? errors.vendorReference : null}
            >
              {(control) => (
                <Input
                  {...control}
                  ref={referenceInput}
                  value={vendorReference}
                  autoComplete="off"
                  disabled={disabled}
                  onChange={(event) => setVendorReference(event.target.value)}
                />
              )}
            </Field>
            <Field label="Invoice date" required error={show ? errors.invoiceDate : null}>
              {(control) => (
                <Input
                  {...control}
                  type="date"
                  value={invoiceDate}
                  disabled={disabled}
                  onChange={(event) => setInvoiceDate(event.target.value)}
                />
              )}
            </Field>
            <Field label="Due date" help="Optional." error={show ? errors.dueDate : null}>
              {(control) => (
                <Input
                  {...control}
                  type="date"
                  value={dueDate}
                  disabled={disabled || locked}
                  onChange={(event) => setDueDate(event.target.value)}
                />
              )}
            </Field>
            <Field label="Currency" required error={show ? errors.currency : null}>
              {(control) => (
                <Select
                  {...control}
                  value={effectiveCurrency}
                  onValueChange={setCurrency}
                  options={currencyOptions}
                  placeholder={prefs.isLoading ? "Loading" : "Choose a currency"}
                  disabled={disabled || locked}
                />
              )}
            </Field>
          </div>
          <PayeePicker
            partyId={vendor?.id ?? null}
            currency={effectiveCurrency ?? undefined}
            value={payee}
            onChange={setPayee}
            disabled={disabled}
            help="Optional. Needed before this bill can be paid."
          />
          <Field label="Memo" help="Optional.">
            {(control) => (
              <Input
                {...control}
                value={memo}
                autoComplete="off"
                disabled={disabled || locked}
                onChange={(event) => setMemo(event.target.value)}
              />
            )}
          </Field>
        </section>

        <section aria-labelledby="bill-new-lines" className="flex flex-col gap-4">
          <h2 id="bill-new-lines" className="text-xl font-semibold text-text">
            Lines
          </h2>
          <ul className="m-0 flex list-none flex-col p-0">
            {lines.map((line, index) => {
              const lineErrors = show ? errors.lines[index] : undefined;
              return (
                <li
                  key={line.rowId}
                  role="group"
                  aria-label={`Line ${index + 1}`}
                  className="flex flex-col gap-3 border-b border-border py-4 first:pt-0"
                >
                  <ItemPicker
                    value={line.catalogItem ?? null}
                    disabled={disabled || locked}
                    onChange={(choice) => {
                      const price = choice && currency ? priceFor(choice.item, currency) : null;
                      updateLine(line.rowId, {
                        catalogItem: choice,
                        ...(choice && !line.description.trim()
                          ? { description: choice.item.label }
                          : {}),
                        ...(price && !line.unitPrice.trim() ? { unitPrice: trimPrice(price) } : {}),
                      });
                    }}
                  />
                  <div className="flex items-end gap-2">
                    <Field
                      label="Description"
                      required
                      className="min-w-0 flex-1"
                      error={lineErrors?.description}
                    >
                      {(control) => (
                        <Input
                          {...control}
                          value={line.description}
                          autoComplete="off"
                          disabled={disabled || locked}
                          onChange={(event) =>
                            updateLine(line.rowId, { description: event.target.value })
                          }
                        />
                      )}
                    </Field>
                    <Button
                      variant="ghost"
                      size="icon"
                      aria-label={`Remove line ${index + 1}`}
                      disabled={disabled || locked || lines.length <= 1}
                      onClick={() => setLines((prev) => prev.filter((l) => l.rowId !== line.rowId))}
                    >
                      <X />
                    </Button>
                  </div>
                  <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                    <Field label="Quantity" required error={lineErrors?.quantity}>
                      {(control) => (
                        <Input
                          {...control}
                          inputMode="decimal"
                          value={line.quantity}
                          autoComplete="off"
                          disabled={disabled || locked}
                          className="tabular-nums"
                          onChange={(event) =>
                            updateLine(line.rowId, { quantity: event.target.value })
                          }
                        />
                      )}
                    </Field>
                    <Field
                      label={`Unit price${effectiveCurrency ? ` (${effectiveCurrency})` : ""}`}
                      required
                      error={lineErrors?.unitPrice}
                    >
                      {(control) => (
                        <Input
                          {...control}
                          inputMode="decimal"
                          value={line.unitPrice}
                          autoComplete="off"
                          disabled={disabled || locked}
                          className="tabular-nums"
                          onChange={(event) =>
                            updateLine(line.rowId, { unitPrice: event.target.value })
                          }
                        />
                      )}
                    </Field>
                    <Field label="Expense account" help="Optional.">
                      {(control) => (
                        <EntityPicker<PickerItem>
                          {...control}
                          value={line.account}
                          onChange={(account) => updateLine(line.rowId, { account })}
                          search={(query, signal) =>
                            searchExpenseAccounts(query, bookId, { signal })
                          }
                          placeholder="Choose an account"
                          searchPlaceholder="Search accounts"
                          emptyText="No expense accounts found"
                          disabled={disabled || locked || !bookId}
                          clearable
                        />
                      )}
                    </Field>
                  </div>
                </li>
              );
            })}
          </ul>
          {show && errors.noLines ? <InlineError message={errors.noLines} /> : null}
          <div>
            <Button
              variant="secondary"
              disabled={disabled || locked}
              onClick={() => setLines((prev) => [...prev, newLine()])}
            >
              <Plus aria-hidden="true" />
              Add line
            </Button>
          </div>
        </section>

        {taxPanel && draftId ? (
          <DraftTaxPanel tenant={tenant} headerId={draftId} onChanged={() => setNotice(null)} />
        ) : null}

        {book.isError ? (
          <InlineError
            message={`Couldn't check this workspace's books. ${queryError(book.error)}`}
            action={
              <Button size="compact" onClick={() => void book.refetch()}>
                Try again
              </Button>
            }
          />
        ) : null}
        {noBook ? (
          <InlineError message="This workspace has no accounting book yet, so bills can't be saved." />
        ) : null}
        {notice ? (
          <InlineError
            message={notice.message}
            action={
              notice.kind === "conflict" || notice.kind === "already" ? (
                <>
                  {notice.billId ? (
                    <Button
                      size="compact"
                      onClick={() => navigate(`${BILLS_PATH}/${notice.billId}`)}
                    >
                      {notice.kind === "already" ? "Open the bill" : "Open the existing bill"}
                    </Button>
                  ) : null}
                  {notice.kind === "conflict" ? (
                    <Button size="compact" onClick={() => referenceInput.current?.focus()}>
                      Change the reference
                    </Button>
                  ) : null}
                </>
              ) : undefined
            }
          />
        ) : null}

        <div className="flex flex-wrap items-center gap-2">
          <Button
            type="submit"
            variant="primary"
            disabled={disabled || book.isLoading || bookId == null}
          >
            {busy ? "Saving" : saveLabel}
          </Button>
          <Button variant="secondary" disabled={disabled} onClick={() => navigate(BILLS_PATH)}>
            Cancel
          </Button>
          {locked ? (
            <Button variant="ghost" disabled={disabled} onClick={editDetails}>
              Edit details
            </Button>
          ) : null}
        </div>
      </form>

      {pickingOrder ? (
        <BillFromOrderDialog
          hasLines={lines.some((l) => l.description.trim() !== "" || l.unitPrice.trim() !== "")}
          onChoose={(poId) => {
            setFilledFrom(null);
            setChosenOrder(poId);
          }}
          onOpenChange={setPickingOrder}
        />
      ) : null}
      <AddVendorDialog
        open={addingVendor}
        onOpenChange={setAddingVendor}
        onCreated={(created) => {
          setVendor(created);
          setPayee(null);
        }}
      />
    </div>
  );
}
