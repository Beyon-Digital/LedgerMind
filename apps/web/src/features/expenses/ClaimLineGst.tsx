//! The GST on one line of an expense claim. Nothing here is needed to claim the
//! money back: a tax code, and then the supplier's own invoice, are only what
//! claiming the GST takes. The amounts and the reason are the server's.

import {
  purchaseCredit,
  type JsonRecord,
  type PurchasePreview,
  type SupplierInvoice,
} from "@finops/api-client";
import { Field, Input, Select } from "@finops/ui/primitives";

import {
  NOTHING_SAID,
  overrideError,
  PurchaseCredit,
  purchaseFacts,
  type PurchaseChoice,
} from "../india/PurchaseCredit";

const NO_TAX = "none";
const GSTIN = /^\d{2}[A-Z]{5}\d{4}[A-Z][A-Z0-9]Z[A-Z0-9]$/;

export interface LineGst {
  taxCode: string | null;
  bought: PurchaseChoice;
  invoice: SupplierInvoice;
}

export const NO_GST: LineGst = {
  taxCode: null,
  bought: NOTHING_SAID,
  invoice: { gstin: "", number: "", date: "" },
};

/** What is wrong with the invoice as typed. All of it or none: `null` when it
 * can be sent, or when nothing was entered. */
export function invoiceErrors(
  { gstin, number, date }: SupplierInvoice,
  reportDate: string,
): { gstin: string | null; number: string | null; date: string | null } | null {
  if (!gstin && !number.trim() && !date) return null;
  const errors = {
    gstin: !gstin
      ? "Enter the supplier’s GSTIN."
      : GSTIN.test(gstin)
        ? null
        : "Enter the 15 characters of the GSTIN.",
    number: number.trim() ? null : "Enter the invoice number.",
    date: !date
      ? "Enter the invoice date."
      : date > reportDate
        ? "This is after the claim’s report date."
        : null,
  };
  return errors.gstin || errors.number || errors.date ? errors : null;
}

const stated = (invoice: SupplierInvoice, reportDate: string): SupplierInvoice | null =>
  invoice.gstin && !invoiceErrors(invoice, reportDate)
    ? { ...invoice, number: invoice.number.trim() }
    : null;

/** Why the line's GST cannot be sent yet. */
export const gstMissing = (gst: LineGst, reportDate: string): string | null => {
  if (!gst.taxCode) return null;
  if (invoiceErrors(gst.invoice, reportDate)) return "the rest of the supplier’s invoice";
  return overrideError(gst.bought, true) ? "a reason for its GST" : null;
};

/** The fields the claim's line and its preview both take. */
export function gstFacts(gst: LineGst, reportDate: string): JsonRecord {
  if (!gst.taxCode) return {};
  const supplier = stated(gst.invoice, reportDate);
  return {
    tax_code: gst.taxCode,
    ...(purchaseFacts(gst.bought, true) as JsonRecord),
    ...(supplier ? { supplier_invoice: { ...supplier } } : {}),
  };
}

export function ClaimLineGst({
  value,
  onChange,
  codes,
  partyId,
  reportDate,
  currency,
  amount,
  disabled,
}: {
  value: LineGst;
  onChange: (value: LineGst) => void;
  codes: Array<{ value: string; label: string }>;
  /** Who is claiming; the preview needs them. */
  partyId: string | null;
  reportDate: string;
  currency: string;
  /** As a decimal, or null while it is not one. */
  amount: string | null;
  disabled: boolean;
}): React.JSX.Element {
  const { invoice } = value;
  // Nothing is said of a field still empty: the form lists what it still needs.
  const errors = invoiceErrors(invoice, reportDate);
  const setInvoice = (patch: Partial<SupplierInvoice>) =>
    onChange({ ...value, invoice: { ...invoice, ...patch } });
  return (
    <div className="flex min-w-0 flex-col gap-4">
      <Field label="GST to claim">
        {(control) => (
          <Select
            {...control}
            value={value.taxCode ?? NO_TAX}
            disabled={disabled}
            onValueChange={(next) =>
              onChange(next === NO_TAX ? NO_GST : { ...value, taxCode: next })
            }
            options={[{ value: NO_TAX, label: "None" }, ...codes]}
          />
        )}
      </Field>
      {value.taxCode ? (
        <>
          <fieldset className="m-0 flex min-w-0 flex-col gap-4 border-0 p-0">
            <legend className="mb-3 p-0 text-sm font-medium text-text">
              Supplier’s invoice, to claim the GST
            </legend>
            <Field
              label="Supplier’s GSTIN"
              error={invoice.gstin && (invoice.number || invoice.date) ? errors?.gstin : null}
            >
              {(control) => (
                <Input
                  {...control}
                  value={invoice.gstin}
                  maxLength={15}
                  autoComplete="off"
                  spellCheck={false}
                  disabled={disabled}
                  onChange={(event) =>
                    setInvoice({ gstin: event.target.value.replace(/\s/g, "").toUpperCase() })
                  }
                />
              )}
            </Field>
            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
              <Field label="Invoice number">
                {(control) => (
                  <Input
                    {...control}
                    value={invoice.number}
                    maxLength={100}
                    autoComplete="off"
                    disabled={disabled}
                    onChange={(event) => setInvoice({ number: event.target.value })}
                  />
                )}
              </Field>
              <Field label="Invoice date" error={invoice.date ? errors?.date : null}>
                {(control) => (
                  <Input
                    {...control}
                    type="date"
                    value={invoice.date}
                    max={reportDate}
                    disabled={disabled}
                    onChange={(event) => setInvoice({ date: event.target.value })}
                  />
                )}
              </Field>
            </div>
          </fieldset>
          <PurchaseCredit
            choice={value.bought}
            onChange={(bought) => onChange({ ...value, bought })}
            taxed
            request={
              partyId && amount && reportDate
                ? {
                    party_id: partyId,
                    report_date: reportDate,
                    currency,
                    amount,
                    ...gstFacts(value, reportDate),
                  }
                : null
            }
            needs="Fill in the claimant and the amount to see what is claimed."
            ask={(request, signal): Promise<PurchasePreview> =>
              purchaseCredit.previewClaimLine(
                request as unknown as Parameters<typeof purchaseCredit.previewClaimLine>[0],
                { signal },
              )
            }
            touched={Boolean(value.bought.override?.reason)}
            disabled={disabled}
          />
        </>
      ) : null}
    </div>
  );
}
