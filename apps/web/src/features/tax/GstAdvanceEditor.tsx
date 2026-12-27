import { useEffect, useRef, useState } from "react";
import {
  blankGstAdvance,
  type GstAdvance,
  type GstDraft,
  type GstRecord,
  formatMoney,
} from "@finops/api-client";
import { Plus } from "@finops/ui/icons";
import { Button, FilePicker, IconChip, SectionTitle } from "@finops/ui/primitives";
import { accountingApi } from "../../lib/accounting-api";
import { queryError } from "../../lib/ui-hooks";
import { SourceReview } from "./SourceReview";

const REGISTRATION = {
  UNKNOWN: "Not checked yet",
  PENDING: "GST registration pending",
  UNREGISTERED: "Not GST registered",
  REGISTERED: "GST registered",
} as const;
const SUPPLY = {
  UNKNOWN: "Choose goods or services",
  GOODS: "Goods",
  SERVICES: "Services",
} as const;
const DISPOSITION = {
  UNREVIEWED: "Needs review",
  OUTSTANDING: "Not invoiced this month",
  SAME_PERIOD_INVOICE: "Invoiced this month",
} as const;

export function GstAdvanceAdd({
  advances,
  onChange,
  recordCount = 0,
  disabled = false,
}: {
  advances: GstAdvance[];
  recordCount?: number;
  onChange: (rows: GstAdvance[]) => void;
  disabled?: boolean;
}): React.JSX.Element {
  const full = advances.length + recordCount >= 100;
  return (
    <>
      <Button
        variant="ghost"
        disabled={disabled || full}
        onClick={() => onChange([...advances, blankGstAdvance()])}
      >
        <Plus aria-hidden="true" />
        Add an advance
      </Button>
      {full && <p className="lm-tax-muted">Draft limit of 100 entries reached</p>}
    </>
  );
}

export function GstAdvanceEditor({
  advances,
  invoices,
  period,
  onChange,
  disabled = false,
  onBusyChange,
}: {
  advances: GstAdvance[];
  invoices: GstRecord[];
  period: string;
  onChange: (rows: GstAdvance[]) => void;
  disabled?: boolean;
  onBusyChange?: (busy: boolean) => void;
}): React.JSX.Element | null {
  const [error, setError] = useState("");
  const live = useRef(true);
  const currentAdvances = useRef(advances);
  currentAdvances.current = advances;
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);
  if (advances.length === 0) return null;
  function edit(index: number, patch: Partial<GstAdvance>) {
    if (!disabled)
      onChange(
        advances.map((row, i) =>
          i === index ? { ...row, ...patch, reviewed: patch.reviewed ?? false } : row,
        ),
      );
  }
  async function attach(index: number, file?: File) {
    if (!file || disabled || !live.current) return;
    setError("");
    onBusyChange?.(true);
    try {
      const media = await accountingApi.uploadMedia(file);
      if (live.current && currentAdvances.current !== advances) {
        setError(
          "The draft changed while attaching evidence. The original is retained in Documents; attach it again to the latest draft.",
        );
        return;
      }
      if (live.current)
        onChange(
          advances.map((row, i) =>
            i === index ? { ...row, source_ref: `media:${media.id}`, reviewed: false } : row,
          ),
        );
    } catch (e) {
      if (live.current) setError(queryError(e));
    } finally {
      if (live.current) onBusyChange?.(false);
    }
  }
  return (
    <section aria-label="Check advances">
      <SectionTitle as="h3" icon="money-in">
        Check advances received
      </SectionTitle>
      {advances.map((a, i) => (
        <details className="lm-gst-record" key={i}>
          <summary>
            <IconChip icon="money-in" size="sm" className="mr-2 align-middle" />
            Advance {i + 1} · {a.counterparty || "Client details needed"} ·{" "}
            {a.reviewed ? "Reviewed" : "Needs review"}
            {a.excluded ? " · Excluded" : ""}
          </summary>
          <div className="lm-gst-fields">
            <label>
              Client name
              <input
                disabled={disabled}
                value={a.counterparty}
                onChange={(e) => edit(i, { counterparty: e.target.value })}
              />
            </label>
            <label>
              Payment date
              <input
                disabled={disabled}
                type="date"
                data-empty={a.payment_date === "" || undefined}
                value={a.payment_date}
                onChange={(e) => edit(i, { payment_date: e.target.value })}
              />
            </label>
            <label>
              Amount received
              <input
                disabled={disabled}
                inputMode="decimal"
                value={a.gross_amount}
                onChange={(e) => edit(i, { gross_amount: e.target.value })}
              />
            </label>
            <label>
              Advance currency
              <input
                disabled={disabled}
                maxLength={3}
                value={a.currency}
                onChange={(e) => edit(i, { currency: e.target.value.toUpperCase() })}
              />
            </label>
            <label>
              Payment is for
              <select
                disabled={disabled}
                value={a.supply_kind}
                onChange={(e) =>
                  edit(i, {
                    supply_kind: e.target.value as GstAdvance["supply_kind"],
                    domestic_taxable_confirmed: false,
                  })
                }
              >
                {Object.entries(SUPPLY).map(([value, label]) => (
                  <option value={value} key={value}>
                    {label}
                  </option>
                ))}
              </select>
            </label>
            <label>
              Client GST registration
              <select
                disabled={disabled}
                value={a.registration_status}
                onChange={(e) =>
                  edit(i, {
                    registration_status: e.target.value as GstAdvance["registration_status"],
                  })
                }
              >
                {Object.entries(REGISTRATION).map(([value, label]) => (
                  <option value={value} key={value}>
                    {label}
                  </option>
                ))}
              </select>
            </label>
            <label>
              Client GSTIN, if available
              <input
                disabled={disabled}
                value={a.counterparty_gstin}
                maxLength={15}
                onChange={(e) => edit(i, { counterparty_gstin: e.target.value.toUpperCase() })}
              />
            </label>
            <label>
              Receipt voucher number, if issued
              <input
                disabled={disabled}
                value={a.receipt_voucher_number}
                onChange={(e) => edit(i, { receipt_voucher_number: e.target.value })}
              />
            </label>
            <label>
              Source reference
              <input
                disabled={disabled}
                value={a.source_ref}
                placeholder="Payment or document reference"
                onChange={(e) => edit(i, { source_ref: e.target.value })}
              />
            </label>
          </div>
          <FilePicker
            label="Attach payment evidence"
            accept=".pdf,.png,.jpg,.jpeg,.csv,.ofx,.qfx,.xlsx,.docx,.txt,.json"
            disabled={disabled}
            className="w-fit"
            onFiles={(files) => void attach(i, files[0])}
          />
          {a.source_ref.startsWith("media:") && (
            <SourceReview key={a.source_ref} source={a.source_ref} />
          )}
          <details>
            <summary>Tax and invoice questions</summary>
            <div className="lm-gst-fields">
              <label>
                Invoice status for this advance
                <select
                  disabled={disabled}
                  value={a.disposition}
                  onChange={(e) =>
                    edit(i, {
                      disposition: e.target.value as GstAdvance["disposition"],
                      linked_invoice_source_ref:
                        e.target.value === "SAME_PERIOD_INVOICE" ? a.linked_invoice_source_ref : "",
                    })
                  }
                >
                  {Object.entries(DISPOSITION).map(([value, label]) => (
                    <option value={value} key={value}>
                      {label}
                    </option>
                  ))}
                </select>
              </label>
              {a.disposition === "SAME_PERIOD_INVOICE" && (
                <label>
                  Invoice that includes this advance
                  <select
                    disabled={disabled}
                    value={a.linked_invoice_source_ref}
                    onChange={(e) => edit(i, { linked_invoice_source_ref: e.target.value })}
                  >
                    <option value="">Choose the invoice record</option>
                    {invoices
                      .filter(
                        (r) =>
                          r.kind === "SALE" && !r.excluded && r.document_date.startsWith(period),
                      )
                      .map((r) => (
                        <option key={r.source_ref} value={r.source_ref}>
                          {r.invoice_number || "Invoice number needed"} · {r.counterparty}
                        </option>
                      ))}
                  </select>
                </label>
              )}
              <label>
                Place of supply
                <input
                  disabled={disabled}
                  maxLength={2}
                  placeholder="2-digit state code"
                  value={a.place_of_supply}
                  onChange={(e) => edit(i, { place_of_supply: e.target.value })}
                />
              </label>
              <label>
                GST rate (%)
                <input
                  disabled={disabled}
                  inputMode="decimal"
                  value={a.tax_rate}
                  onChange={(e) => edit(i, { tax_rate: e.target.value })}
                />
              </label>
              {(["taxable_amount", "cgst", "sgst", "igst", "cess"] as const).map((field) => (
                <label key={field}>
                  {field === "taxable_amount"
                    ? `Taxable advance (${a.currency})`
                    : `${field.toUpperCase()} (${a.currency})`}
                  <input
                    disabled={disabled}
                    inputMode="decimal"
                    value={a[field]}
                    onChange={(e) => edit(i, { [field]: e.target.value })}
                  />
                </label>
              ))}
            </div>
            {a.supply_kind === "SERVICES" && (
              <label className="lm-gst-check">
                <input
                  disabled={disabled}
                  type="checkbox"
                  checked={a.domestic_taxable_confirmed}
                  onChange={(e) => edit(i, { domestic_taxable_confirmed: e.target.checked })}
                />
                I checked that this is a taxable domestic service
              </label>
            )}
          </details>
          <label>
            Advance review notes
            <textarea
              className="lm-tax-textarea"
              disabled={disabled}
              value={a.notes}
              onChange={(e) => edit(i, { notes: e.target.value })}
            />
          </label>
          <label className="lm-gst-check">
            <input
              disabled={disabled}
              type="checkbox"
              checked={a.excluded}
              onChange={(e) => edit(i, { excluded: e.target.checked })}
            />
            Exclude this advance from the working paper
          </label>
          <label className="lm-gst-check">
            <input
              disabled={disabled}
              type="checkbox"
              checked={a.reviewed}
              onChange={(e) => edit(i, { reviewed: e.target.checked })}
            />
            I checked this advance against the payment evidence and supply details
          </label>
        </details>
      ))}
      {error && <p role="alert">{error}</p>}
    </section>
  );
}

export function GstAdvanceSummary({ draft }: { draft: GstDraft }): React.JSX.Element | null {
  const review = draft.summary.advance_review;
  if (!review || review.rows.length === 0) return null;
  return (
    <section>
      <h4 className="flex items-center gap-2">
        <IconChip icon="money-in" size="sm" />
        Advances received
      </h4>
      <p>
        {review.included} included in advance schedules · {review.needs_review} need review ·{" "}
        {review.linked_invoices} covered by linked invoices
      </p>
      {review.rows.map((row, i) => (
        <div className="lm-tax-card" key={i}>
          <strong>{row.counterparty || `Advance ${i + 1}`}</strong>
          <p>{row.reason}</p>
          {row.documentation_issues?.map((issue) => <p key={issue}>{issue}</p>)}
          {row.totals && (
            <dl>
              {Object.entries(row.totals).map(([field, amount]) => (
                <div key={field}>
                  <dt>{field.replaceAll("_", " ").toUpperCase()}</dt>
                  <dd className="whitespace-nowrap tabular-nums">{formatMoney(amount, "INR")}</dd>
                </div>
              ))}
            </dl>
          )}
        </div>
      ))}
    </section>
  );
}
