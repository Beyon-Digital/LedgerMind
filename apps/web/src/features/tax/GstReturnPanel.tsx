import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  blankGstDraft,
  blankGstRecord,
  commandIdempotencyKey,
  gstApi,
  gstReviewPackage,
  parseGstRecords,
  type GstDraft,
  type GstDraftInput,
  type GstRecord,
} from "@finops/api-client";
import { Button } from "@finops/ui";
import { queryError } from "../../lib/ui-hooks";
import {
  GstTreatmentFields,
  GstOfflineExport,
  Gstr2bImport,
  GstEvidenceSummary,
  downloadGstSchedules,
} from "./GstEvidence";
import { StatementReview } from "./StatementReview";
import { GstAdvanceAdd, GstAdvanceEditor, GstAdvanceSummary } from "./GstAdvanceEditor";
import { SourceReview } from "./SourceReview";
import { useCopilotRecord } from "../../app/copilot-context";
import { accountingApi } from "../../lib/accounting-api";
import { GmailImport } from "./GmailImport";

const STEPS = ["Add records", "Check questions", "Review totals", "Export"];
function currentMonth(): string {
  return new Date()
    .toLocaleDateString("en-CA", { year: "numeric", month: "2-digit", timeZone: "Asia/Kolkata" })
    .replace(/^(\d{2})\/(\d{4})$/, "$2-$1");
}
export function GstReturnPanel({ tenant }: { tenant: string }): React.JSX.Element {
  const [period, setPeriod] = useState(currentMonth);
  const [monthLocked, setMonthLocked] = useState(false);
  return (
    <section>
      <label className="lm-tax-field">
        Return month
        <input
          aria-label="Return month"
          disabled={monthLocked}
          type="month"
          value={period}
          onChange={(e) => setPeriod(e.target.value)}
        />
      </label>
      {monthLocked && <p>Save or discard changes before changing the month.</p>}
      {/^\d{4}-\d{2}$/.test(period) && (
        <GstEditor
          key={`${tenant}:${period}`}
          tenant={tenant}
          period={period}
          onDirtyChange={setMonthLocked}
        />
      )}
    </section>
  );
}
function GstEditor({
  tenant,
  period,
  onDirtyChange,
}: {
  tenant: string;
  period: string;
  onDirtyChange: (dirty: boolean) => void;
}): React.JSX.Element {
  const client = useQueryClient();
  const query = useQuery({
    queryKey: ["lm", tenant, "gst-draft", period],
    queryFn: ({ signal }) => gstApi.draft(period, { signal }),
    staleTime: 0,
  });
  const [input, setInput] = useState<GstDraftInput>(() => blankGstDraft(period));
  const entryCount = input.records.length + (input.advances?.length ?? 0);
  const [saved, setSaved] = useState<GstDraft | null>(null);
  // Copilot can be asked about this return once a revision is saved: the server
  // reads the saved draft, under the registration it was saved with (requirement 7.3).
  useCopilotRecord(
    saved
      ? {
          kind: "gst_return",
          id: saved.input.gstin ? `${period}:${saved.input.gstin}` : period,
          label: `GST return for ${period}`,
        }
      : null,
  );
  const [step, setStep] = useState(0);
  const [dirty, setDirty] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const pending = useRef<{ body: GstDraftInput; key: string } | null>(null);
  const mounted = useRef(true);
  useEffect(() => onDirtyChange(dirty || busy), [dirty, busy, onDirtyChange]);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  useEffect(() => {
    if (query.data && !dirty) {
      setInput({ ...query.data.input, expected_version: query.data.version });
      setSaved(query.data);
    }
  }, [query.data, dirty]);
  const edit = (patch: Partial<GstDraftInput>) => {
    setInput((value) => ({ ...value, ...patch }));
    setDirty(true);
    setError("");
    pending.current = null;
  };
  const appendRecords = (rows: GstRecord[]) => {
    if (entryCount + rows.length > 100) {
      setError(
        "This draft supports 100 invoice and advance entries in total. The original is retained in Documents.",
      );
      return;
    }
    setInput((value) => ({ ...value, records: [...value.records, ...rows] }));
    setDirty(true);
    pending.current = null;
    void client.invalidateQueries({ queryKey: ["lm", tenant, "media"] });
  };
  const rowEdit = (index: number, patch: Partial<GstRecord>) =>
    edit({
      records: input.records.map((r, i) =>
        i === index ? { ...r, ...patch, reviewed: patch.reviewed ?? false } : r,
      ),
    });
  async function save() {
    pending.current ??= {
      body: structuredClone(input),
      key: commandIdempotencyKey(`gst-draft:${tenant}`, input),
    };
    const attempt = pending.current;
    setBusy(true);
    setError("");
    try {
      const result = await gstApi.save(attempt.body, attempt.key);
      if (result.receipt.state !== "SUCCEEDED")
        throw new Error(
          "The draft was not saved. Check your access and reload the latest revision.",
        );
      const latest = await gstApi.draft(period);
      if (!latest) throw new Error("The saved revision could not be read. Retry to recover it.");
      if (mounted.current) {
        setSaved(latest);
        setInput({ ...latest.input, expected_version: latest.version });
        setDirty(false);
        pending.current = null;
      }
    } catch (e) {
      if (mounted.current) setError(queryError(e));
    } finally {
      if (mounted.current) setBusy(false);
    }
  }
  function exportDraft() {
    if (!saved || dirty) return;
    const url = URL.createObjectURL(
      new Blob([gstReviewPackage(saved)], { type: "application/json" }),
    );
    const a = document.createElement("a");
    a.href = url;
    a.download = `GST-${period}-draft-r${saved.version}.json`;
    a.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  }
  if (query.isPending) return <p role="status">Loading your GST draft…</p>;
  if (query.error)
    return (
      <div className="lm-tax-card" role="alert">
        <h2>We couldn’t load this month</h2>
        <p>{queryError(query.error)}</p>
        <Button onClick={() => void query.refetch()}>Try again</Button>
      </div>
    );
  return (
    <div className="lm-gst-workspace">
      <div className="lm-tax-card lm-gst-intro">
        <span className="lm-gst-label">GST · Monthly · Draft</span>
        <h2>Let’s prepare your GST</h2>
        <p>
          Add your documents, answer a few questions, and review the working papers for GSTR-1 and
          GSTR-3B.
        </p>
        <p className="lm-tax-muted">
          {period >= new Date().toISOString().slice(0, 7)
            ? "This month is still open. Your draft will need the remaining records after month end."
            : "Check that you have every record for this month."}
        </p>
      </div>
      <nav aria-label="GST preparation steps" className="lm-gst-steps">
        {STEPS.map((label, i) => (
          <button
            key={label}
            type="button"
            disabled={busy}
            aria-current={step === i ? "step" : undefined}
            onClick={() => setStep(i)}
          >
            <span aria-hidden="true">{i + 1}</span>
            {label}
          </button>
        ))}
      </nav>
      <fieldset disabled={busy} className="lm-gst-body">
        {step === 0 && (
          <div className="lm-tax-card">
            <h3>Start with your business and records</h3>
            <div className="lm-gst-fields">
              <label>
                Business name
                <input
                  value={input.business_name}
                  onChange={(e) => edit({ business_name: e.target.value })}
                  autoComplete="organization"
                />
              </label>
              <label>
                GSTIN
                <input
                  value={input.gstin}
                  maxLength={15}
                  onChange={(e) =>
                    edit({ gstin: e.target.value.toUpperCase(), registration_confirmed: false })
                  }
                  placeholder="Your 15-character GSTIN"
                />
              </label>
            </div>
            <GmailImport period={period} onRecords={appendRecords} onBusyChange={setBusy} />
            <div className="lm-gst-imports">
              <label className="lm-gst-file">
                Upload bills or statements
                <input
                  type="file"
                  accept=".pdf,.png,.jpg,.jpeg,.csv,.ofx,.qfx,.xlsx,.docx,.txt"
                  disabled={busy}
                  onChange={async (e) => {
                    const file = e.target.files?.[0];
                    e.target.value = "";
                    if (!file) return;
                    setBusy(true);
                    setError("");
                    try {
                      if (entryCount >= 100)
                        throw new Error(
                          "This draft supports 100 invoice and advance entries in total.",
                        );
                      const object = await accountingApi.uploadMedia(file);
                      if (mounted.current)
                        edit({
                          records: [
                            ...input.records,
                            {
                              ...blankGstRecord(),
                              source_ref: `media:${object.id}`,
                              notes: `Original: ${file.name}. Check invoice number, date and amounts.`,
                            },
                          ],
                        });
                    } catch (e) {
                      if (mounted.current) setError(queryError(e));
                    } finally {
                      if (mounted.current) setBusy(false);
                    }
                  }}
                />
              </label>
              <label className="lm-gst-file">
                Import prepared JSON register
                <input
                  type="file"
                  accept=".json,application/json"
                  onChange={async (e) => {
                    const file = e.target.files?.[0];
                    e.target.value = "";
                    if (!file) return;
                    try {
                      if (file.size > 65536)
                        throw new Error("Choose a register smaller than 64 KB.");
                      const rows = parseGstRecords(await file.text());
                      if (rows.length + entryCount > 100)
                        throw new Error(
                          "This draft supports 100 invoice and advance entries in total. Split larger registers for review.",
                        );
                      edit({ records: [...input.records, ...rows] });
                    } catch (e) {
                      setError(queryError(e));
                    }
                  }}
                />
              </label>
            </div>
            <p>
              Keep bank statements for reconciliation. Payments alone do not establish GST credit.
              Imported documents need your review before their amounts count.
            </p>
            <Button
              variant="secondary"
              disabled={entryCount >= 100}
              onClick={() => edit({ records: [...input.records, blankGstRecord()] })}
            >
              Add a document manually
            </Button>
            <p role="status">
              {input.records.length} document{input.records.length === 1 ? "" : "s"} added
            </p>
            <GstAdvanceAdd
              advances={input.advances ?? []}
              recordCount={input.records.length}
              disabled={busy}
              onChange={(advances) => edit({ advances, sales_complete: false })}
            />
          </div>
        )}
        {step === 1 && (
          <div className="lm-tax-card">
            <h3>Check your documents</h3>
            <p>
              Compare every amount with the original. Invoice date and service period can differ.
              Add a note when the return treatment needs advice.
            </p>
            {input.records.length === 0 && (input.advances?.length ?? 0) === 0 && (
              <p>No documents yet. Go back to Add records to get started.</p>
            )}
            <GstAdvanceEditor
              advances={input.advances ?? []}
              invoices={input.records}
              period={period}
              disabled={busy}
              onChange={(advances) => edit({ advances, sales_complete: false })}
              onBusyChange={setBusy}
            />
            {input.records.map((r, i) => (
              <details className="lm-gst-record" key={i}>
                <summary>
                  Document {i + 1} · {r.reviewed ? "Reviewed" : "Needs review"}
                  {r.excluded ? " · Excluded" : ""}
                </summary>
                <div
                  className={r.source_ref.startsWith("media:") ? "lm-gst-review-layout" : undefined}
                >
                  <SourceReview
                    key={r.source_ref}
                    source={r.source_ref}
                    onFields={(patch) => rowEdit(i, patch)}
                  />
                  <div className="lm-gst-fields">
                    <label>
                      Document type
                      <select
                        value={r.kind}
                        onChange={(e) => rowEdit(i, { kind: e.target.value as GstRecord["kind"] })}
                      >
                        <option value="PURCHASE">Purchase bill</option>
                        <option value="SALE">Sales invoice</option>
                        <option value="PURCHASE_CREDIT">Purchase credit note</option>
                        <option value="SALE_CREDIT">Sales credit note</option>
                      </select>
                    </label>
                    <label>
                      Currency
                      <input
                        value={r.currency}
                        maxLength={3}
                        onChange={(e) => rowEdit(i, { currency: e.target.value.toUpperCase() })}
                      />
                    </label>
                    <label className="lm-gst-check">
                      <input
                        type="checkbox"
                        checked={r.reverse_charge}
                        onChange={(e) => rowEdit(i, { reverse_charge: e.target.checked })}
                      />
                      Reverse charge applies
                    </label>
                    <label>
                      Invoice number
                      <input
                        value={r.invoice_number}
                        onChange={(e) => rowEdit(i, { invoice_number: e.target.value })}
                      />
                    </label>
                    <label>
                      Invoice date
                      <input
                        type="date"
                        value={r.document_date}
                        onChange={(e) => rowEdit(i, { document_date: e.target.value })}
                      />
                    </label>
                    <label>
                      Supplier or customer
                      <input
                        value={r.counterparty}
                        onChange={(e) => rowEdit(i, { counterparty: e.target.value })}
                      />
                    </label>
                    {(["taxable_amount", "cgst", "sgst", "igst", "cess"] as const).map((field) => (
                      <label key={field}>
                        {field === "taxable_amount"
                          ? `Taxable value (${r.currency})`
                          : `${field.toUpperCase()} (${r.currency})`}
                        <input
                          inputMode="decimal"
                          value={r[field]}
                          onChange={(e) => rowEdit(i, { [field]: e.target.value })}
                        />
                      </label>
                    ))}
                    <label>
                      Source reference
                      <input
                        value={r.source_ref}
                        placeholder="Document ID, email link, or file reference"
                        onChange={(e) => rowEdit(i, { source_ref: e.target.value })}
                      />
                    </label>
                    <label>
                      Review notes
                      <textarea
                        value={r.notes}
                        onChange={(e) => rowEdit(i, { notes: e.target.value })}
                      />
                    </label>
                  </div>
                </div>
                <GstTreatmentFields record={r} onChange={(patch) => rowEdit(i, patch)} />
                {r.document_date && !r.document_date.startsWith(period) && (
                  <p role="status">
                    This invoice is dated outside {period}. It will not count in this month’s
                    totals.
                  </p>
                )}
                <label className="lm-gst-check">
                  <input
                    type="checkbox"
                    checked={r.excluded}
                    onChange={(e) => rowEdit(i, { excluded: e.target.checked })}
                  />
                  Exclude from this working paper
                </label>
                <label className="lm-gst-check">
                  <input
                    type="checkbox"
                    checked={r.reviewed}
                    onChange={(e) => rowEdit(i, { reviewed: e.target.checked })}
                  />
                  I checked these fields against the source
                </label>
              </details>
            ))}
            <Gstr2bImport input={input} onChange={edit} onBusy={setBusy} />
            <StatementReview records={input.records} onBusyChange={setBusy} />
            <h3>Anything missing?</h3>
            {(
              [
                ["registration_confirmed", "I checked the business registration and GSTIN"],
                ["sales_complete", "I included all sales, credit notes and advances"],
                ["purchases_complete", "I included all purchases and purchase credit notes"],
              ] as const
            ).map(([field, label]) => (
              <label className="lm-gst-check" key={field}>
                <input
                  type="checkbox"
                  checked={input[field]}
                  onChange={(e) => edit({ [field]: e.target.checked })}
                />
                {label}
              </label>
            ))}
          </div>
        )}
        {step === 2 && (
          <div className="lm-tax-card">
            <h3>Review the saved totals</h3>
            {dirty && <p role="status">Save your changes to refresh the totals below.</p>}
            {saved ? (
              <>
                <p>
                  Revision {saved.version} · As of {saved.summary.as_of} · {saved.summary.included}{" "}
                  reviewed documents included
                </p>
                <p role="status">
                  {saved.summary.needs_review} documents need review or separate tax treatment.
                </p>
                {saved.summary.included > 0 ? (
                  <div className="lm-gst-fields">
                    {(
                      [
                        ["sales", "Sales after credit notes"],
                        ["purchases", "Purchases after credit notes"],
                      ] as const
                    ).map(([kind, label]) => (
                      <section key={kind}>
                        <h4>{label}</h4>
                        <dl>
                          {Object.entries(saved.summary[kind]).map(([field, amount]) => (
                            <div key={field}>
                              <dt>{field.replaceAll("_", " ").toUpperCase()}</dt>
                              <dd>₹{amount}</dd>
                            </div>
                          ))}
                        </dl>
                      </section>
                    ))}
                  </div>
                ) : (
                  <p>
                    {(saved.summary.advance_review?.included ?? 0) > 0
                      ? "No reviewed invoice amounts yet. Advance schedules are shown separately below."
                      : "No reviewed amounts yet. Check your documents to see totals. This does not establish a nil return."}
                  </p>
                )}
                <p>
                  Recorded purchase tax needs an eligibility check. Input tax credit and net tax
                  payable still need review.
                </p>
                <GstAdvanceSummary draft={saved} />
                <GstEvidenceSummary draft={saved} />
                <ul>
                  {saved.summary.issues.map((issue) => (
                    <li key={issue}>{issue}</li>
                  ))}
                </ul>
              </>
            ) : (
              <p>
                Save a draft to calculate totals from your reviewed documents. An empty register
                does not mean a nil return.
              </p>
            )}
          </div>
        )}
        {step === 3 && (
          <div className="lm-tax-card">
            <h3>Your review package</h3>
            <p>
              Download the saved records, provisional totals, source references and unresolved
              questions to review with your accountant.
            </p>
            <p>
              This is a draft. Supported sales can be exported to the official GST Returns Offline
              Tool below. Validate the complete return there before any portal submission.
            </p>
            <Button disabled={!saved || dirty} onClick={exportDraft}>
              Download draft working papers
            </Button>
            <Button
              variant="secondary"
              disabled={!saved || dirty}
              onClick={() => saved && downloadGstSchedules(saved)}
            >
              Download section schedules (CSV)
            </Button>
            {!dirty && saved && <GstOfflineExport draft={saved} />}
            {dirty && <p>Save changes before exporting.</p>}
          </div>
        )}
      </fieldset>
      {error && (
        <p role="alert" className="lm-tax-card">
          {error}
        </p>
      )}
      <div className="lm-gst-footer">
        <span role="status">
          {busy
            ? "Saving…"
            : dirty
              ? "Unsaved changes"
              : saved
                ? `Saved · revision ${saved.version}`
                : "No saved draft yet"}
        </span>
        <Button
          variant="secondary"
          disabled={busy || !input.business_name.trim()}
          onClick={() => void save()}
        >
          {busy ? "Saving…" : "Save draft"}
        </Button>
        {dirty && (
          <Button
            variant="secondary"
            disabled={busy}
            onClick={() => {
              setInput(
                query.data
                  ? { ...query.data.input, expected_version: query.data.version }
                  : blankGstDraft(period),
              );
              setDirty(false);
              pending.current = null;
              setError("");
            }}
          >
            Discard unsaved changes
          </Button>
        )}
        {step < 3 && (
          <Button disabled={busy} onClick={() => setStep(step + 1)}>
            Continue to {STEPS[step + 1]?.toLowerCase()}
          </Button>
        )}
      </div>
    </div>
  );
}
