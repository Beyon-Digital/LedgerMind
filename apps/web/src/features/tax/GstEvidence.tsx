import {
  GST_ITC_CONDITIONS,
  gstr2bExpectedDate,
  gstSectionsCsv,
  parseGstr2b,
  type GstDraft,
  type GstDraftInput,
  type GstRecord,
} from "@finops/api-client";
import { Button } from "@finops/ui";
import { accountingApi } from "../../lib/accounting-api";
import { useEffect, useRef, useState } from "react";
import { queryError } from "../../lib/ui-hooks";
export const OUTWARD_LABELS = {
  UNCLASSIFIED: "Choose the sales treatment",
  DOMESTIC_TAXABLE: "Taxable sale in India",
  EXPORT_WITH_TAX: "Export with tax",
  EXPORT_WITHOUT_TAX: "Export without tax",
  SEZ_WITH_TAX: "SEZ supply with tax",
  SEZ_WITHOUT_TAX: "SEZ supply without tax",
  DEEMED_EXPORT: "Deemed export",
  NIL_RATED: "Nil-rated supply",
  EXEMPT: "Exempt supply",
  NON_GST: "Outside GST",
} as const;
export function GstTreatmentFields({
  record: r,
  onChange,
}: {
  record: GstRecord;
  onChange: (patch: Partial<GstRecord>) => void;
}): React.JSX.Element {
  const purchase = r.kind.startsWith("PURCHASE");
  return (
    <details className="lm-tax-card">
      <summary>
        {purchase ? "Check credit eligibility" : "Choose the return section"} · additional questions
      </summary>
      <p>
        These answers affect the return schedules. Leave an answer unconfirmed when the evidence is
        missing.
      </p>
      <div className="lm-gst-fields">
        <label>
          {purchase ? "Supplier" : "Customer"} GSTIN
          <input
            value={r.counterparty_gstin ?? ""}
            maxLength={15}
            onChange={(e) => onChange({ counterparty_gstin: e.target.value.toUpperCase() })}
          />
        </label>
        <label>
          Place of supply (2-digit state code)
          <input
            value={r.place_of_supply ?? ""}
            maxLength={2}
            onChange={(e) => onChange({ place_of_supply: e.target.value })}
          />
        </label>
        <label>
          Full invoice value ({r.currency})
          <input
            inputMode="decimal"
            value={r.invoice_value ?? ""}
            onChange={(e) => onChange({ invoice_value: e.target.value })}
          />
        </label>
        <label>
          GST rate (%)
          <input
            inputMode="decimal"
            value={r.tax_rate ?? ""}
            onChange={(e) => onChange({ tax_rate: e.target.value })}
          />
        </label>
        {purchase ? (
          <>
            <label>
              Purchase category
              <select
                value={r.purchase_category ?? "REGULAR"}
                onChange={(e) =>
                  onChange({ purchase_category: e.target.value as GstRecord["purchase_category"] })
                }
              >
                <option value="REGULAR">Regular purchase</option>
                <option value="IMPORT_SERVICES">Imported services</option>
                <option value="IMPORT_GOODS">Imported goods</option>
                <option value="ISD">Input service distributor</option>
              </select>
            </label>
            <label>
              Credit treatment
              <select
                value={r.itc_eligibility ?? "UNREVIEWED"}
                onChange={(e) =>
                  onChange({ itc_eligibility: e.target.value as GstRecord["itc_eligibility"] })
                }
              >
                <option value="UNREVIEWED">Needs review</option>
                <option value="ELIGIBLE">Eligible, subject to evidence checks</option>
                <option value="INELIGIBLE">Not eligible</option>
              </select>
            </label>
          </>
        ) : (
          <label>
            Sales treatment
            <select
              value={r.outward_treatment ?? "UNCLASSIFIED"}
              onChange={(e) =>
                onChange({ outward_treatment: e.target.value as GstRecord["outward_treatment"] })
              }
            >
              {Object.entries(OUTWARD_LABELS).map(([v, label]) => (
                <option value={v} key={v}>
                  {label}
                </option>
              ))}
            </select>
          </label>
        )}
      </div>
      {purchase &&
        Object.entries(GST_ITC_CONDITIONS).map(([field, label]) => (
          <label key={field} className="lm-gst-check">
            <input
              type="checkbox"
              checked={r.itc_conditions?.[field as keyof typeof GST_ITC_CONDITIONS] ?? false}
              onChange={(e) =>
                onChange({ itc_conditions: { ...r.itc_conditions, [field]: e.target.checked } })
              }
            />
            {label}
          </label>
        ))}
      {r.currency !== "INR" && (
        <details>
          <summary>Record an evidenced INR valuation</summary>
          <p>
            Use the applicable valuation and tax basis. Keep the exchange-rate source with the
            original.
          </p>
          <div className="lm-gst-fields">
            {(
              [
                "taxable_amount",
                "cgst",
                "sgst",
                "igst",
                "cess",
                "exchange_rate",
                "valuation_date",
                "source_ref",
              ] as const
            ).map((field) => (
              <label key={field}>
                {field.replaceAll("_", " ")}
                <input
                  value={r.inr_valuation?.[field] ?? ""}
                  onChange={(e) =>
                    onChange({
                      inr_valuation: {
                        taxable_amount: "",
                        cgst: "",
                        sgst: "",
                        igst: "",
                        cess: "",
                        exchange_rate: "",
                        valuation_date: "",
                        source_ref: "",
                        ...r.inr_valuation,
                        confirmed: false,
                        [field]: e.target.value,
                      },
                    })
                  }
                />
              </label>
            ))}
          </div>
          <label className="lm-gst-check">
            <input
              type="checkbox"
              checked={r.inr_valuation?.confirmed ?? false}
              onChange={(e) =>
                onChange({
                  inr_valuation: {
                    taxable_amount: "",
                    cgst: "",
                    sgst: "",
                    igst: "",
                    cess: "",
                    exchange_rate: "",
                    valuation_date: "",
                    source_ref: "",
                    ...r.inr_valuation,
                    confirmed: e.target.checked,
                  },
                })
              }
            />
            I checked this INR valuation and its source
          </label>
        </details>
      )}
      {r.reverse_charge && (
        <>
          <label className="lm-gst-check">
            <input
              type="checkbox"
              checked={r.rcm_tax_paid ?? false}
              onChange={(e) => onChange({ rcm_tax_paid: e.target.checked })}
            />
            Reverse-charge tax payment confirmed
          </label>
          <label>
            Tax payment evidence
            <input
              value={r.rcm_payment_ref ?? ""}
              onChange={(e) => onChange({ rcm_payment_ref: e.target.value })}
            />
          </label>
        </>
      )}
    </details>
  );
}
export function Gstr2bImport({
  input,
  onChange,
  onBusy,
}: {
  input: GstDraftInput;
  onChange: (patch: Partial<GstDraftInput>) => void;
  onBusy: (busy: boolean) => void;
}): React.JSX.Element {
  const [messages, setMessages] = useState<string[]>([]);
  const live = useRef(true);
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);
  return (
    <section className="lm-tax-card" aria-label="GSTR-2B matching">
      <h4>Match your purchase bills</h4>
      <p>
        Add the GSTR-2B JSON downloaded from GST, or a normalized invoice register. Your GSTIN and
        month must match.
      </p>
      <p>
        For this month, draft GSTR-2B is normally generated on {gstr2bExpectedDate(input.period)}.
        If you change IMS actions afterwards, recompute and download the updated statement.
      </p>
      <label>
        Import GSTR-2B JSON
        <input
          type="file"
          accept=".json,application/json"
          onChange={async (e) => {
            const file = e.target.files?.[0];
            e.target.value = "";
            if (!file) return;
            onBusy(true);
            try {
              if (file.size > 1_000_000) throw new Error("Choose a GSTR-2B file under 1 MB.");
              const parsed = parseGstr2b(await file.text(), `file:${file.name}`);
              if (!live.current) return;
              if (
                parsed.statement.period !== input.period ||
                parsed.statement.gstin !== input.gstin
              )
                throw new Error("This GSTR-2B belongs to another month or GSTIN.");
              const media = await accountingApi.uploadMedia(file);
              if (!live.current) return;
              const source_ref = `media:${media.id}`;
              onChange({
                gstr2b: {
                  ...parsed.statement,
                  source_ref,
                  records: parsed.statement.records.map((record) => ({ ...record, source_ref })),
                },
              });
              setMessages(parsed.warnings);
            } catch (error) {
              if (live.current) setMessages([queryError(error)]);
            } finally {
              if (live.current) onBusy(false);
            }
          }}
        />
      </label>
      {input.gstr2b && (
        <>
          <p role="status">
            {input.gstr2b.records.length} statement records · {input.gstr2b.period}
          </p>
          <label className="lm-gst-check">
            <input
              type="checkbox"
              disabled={(input.gstr2b.unsupported_tables?.length ?? 0) > 0}
              checked={input.gstr2b.complete}
              onChange={(e) =>
                onChange({ gstr2b: { ...input.gstr2b!, complete: e.target.checked } })
              }
            />
            I compared every relevant GSTR-2B table with the original and included all records
          </label>
          <Button variant="secondary" onClick={() => onChange({ gstr2b: null })}>
            Remove statement from draft
          </Button>
        </>
      )}
      {messages.map((m) => (
        <p role="status" key={m}>
          {m}
        </p>
      ))}
    </section>
  );
}
export function GstEvidenceSummary({ draft }: { draft: GstDraft }): React.JSX.Element | null {
  const { sections, reconciliation, credit_candidate, credit_eligible } = draft.summary;
  if (!sections) return null;
  return (
    <>
      <h4>Purchase matches</h4>
      {reconciliation && (
        <>
          <p>
            {reconciliation.matched} matched · {reconciliation.missing} missing ·{" "}
            {reconciliation.mismatched} different · {reconciliation.unreviewed} need review
          </p>
          <ul>
            {reconciliation.rows
              .filter((r) => r.status !== "MATCHED")
              .map((r, i) => (
                <li key={i}>
                  {r.invoice_number || "Unnumbered document"}: {r.reason}
                </li>
              ))}
          </ul>
        </>
      )}
      <h4>{credit_eligible ? "Credit after confirmed checks" : "Provisional credit candidates"}</h4>
      <p>
        Review these amounts and the unresolved items before submitting a return. Tax offsets are
        not allocated here.
      </p>
      {credit_candidate &&
        draft.input.records.some((record) => record.reviewed && !record.excluded) && (
          <dl>
            {Object.entries(credit_eligible ?? credit_candidate).map(([k, v]) => (
              <div key={k}>
                <dt>{k.replaceAll("_", " ").toUpperCase()}</dt>
                <dd>₹{v}</dd>
              </div>
            ))}
          </dl>
        )}
      {(["gstr1", "gstr3b"] as const).map((kind) => (
        <details key={kind}>
          <summary>
            {kind === "gstr1" ? "GSTR-1 sales schedules" : "GSTR-3B summary schedules"}
          </summary>
          {sections[kind].map((s) => (
            <section key={s.code}>
              <h5>
                {s.code} · {s.label} ({s.count})
              </h5>
              <dl>
                {Object.entries(s.totals).map(([k, v]) => (
                  <div key={k}>
                    <dt>{k.replaceAll("_", " ").toUpperCase()}</dt>
                    <dd>₹{v}</dd>
                  </div>
                ))}
              </dl>
            </section>
          ))}
        </details>
      ))}
      {sections.unresolved.length > 0 && (
        <details open>
          <summary>{sections.unresolved.length} section questions need review</summary>
          <ul>
            {sections.unresolved.map((r, i) => (
              <li key={i}>
                {r.invoice_number || "Unnumbered document"}: {r.reason}
              </li>
            ))}
          </ul>
        </details>
      )}
    </>
  );
}
export function downloadGstSchedules(draft: GstDraft): void {
  const url = URL.createObjectURL(
    new Blob([gstSectionsCsv(draft)], { type: "text/csv;charset=utf-8" }),
  );
  const a = document.createElement("a");
  a.href = url;
  a.download = `GST-${draft.input.period}-section-review-r${draft.version}.csv`;
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

export function GstOfflineExport({ draft }: { draft: GstDraft }): React.JSX.Element | null {
  const pack = draft.summary.offline_export;
  if (!pack) return null;
  return (
    <section>
      <h4>GST Returns Offline Tool files</h4>
      <p>{pack.instructions}</p>
      <p>
        Template version {pack.tool_version}. <a href={pack.source_url}>Official tool download</a>
      </p>
      {pack.blocked.length > 0 && (
        <ul>
          {pack.blocked.map((r, i) => (
            <li key={i}>
              {r.invoice_number ?? r.source_ref}: {r.reason}
            </li>
          ))}
        </ul>
      )}
      {pack.files.map((file) => (
        <Button
          key={file.filename}
          variant="secondary"
          onClick={() => {
            const url = URL.createObjectURL(
              new Blob([file.csv], { type: "text/csv;charset=utf-8" }),
            );
            const a = document.createElement("a");
            a.href = url;
            a.download = file.filename;
            a.click();
            setTimeout(() => URL.revokeObjectURL(url), 1000);
          }}
        >
          Download {file.section.toUpperCase()} CSV · {file.records} records
        </Button>
      ))}
    </section>
  );
}
