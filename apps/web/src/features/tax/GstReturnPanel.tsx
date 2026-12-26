import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Download, Plus, Upload } from "@finops/ui/icons";
import type { IconName } from "@finops/icons";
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
  type CallOptions,
  type TaxRegistration,
  formatMoney,
} from "@finops/api-client";
import {
  Button,
  ChoiceTiles,
  Disclosure,
  EmptyState,
  Field,
  FilePicker,
  IconChip,
  SectionTitle,
  Select,
  Skeleton,
} from "@finops/ui/primitives";
import { queryError } from "../../lib/ui-hooks";
import {
  GstTreatmentFields,
  GstOfflineExport,
  Gstr2bImport,
  GstEvidenceSummary,
  downloadGstSchedules,
} from "./GstEvidence";
import { useIndia } from "../india/useIndia";
import { StatementReview } from "./StatementReview";
import { GstAdvanceAdd, GstAdvanceEditor, GstAdvanceSummary } from "./GstAdvanceEditor";
import { SourceReview } from "./SourceReview";
import { useCopilotRecord } from "../../app/copilot-context";
import { accountingApi } from "../../lib/accounting-api";
import { GmailImport } from "./GmailImport";

const STEPS = ["Add records", "Check questions", "Review totals", "Export"];
const STEP_ICONS: readonly IconName[] = ["upload", "tasks", "chart", "documents"];
const RECORD_KINDS = [
  { value: "PURCHASE", label: "Purchase bill", icon: "money-out" },
  { value: "SALE", label: "Sales invoice", icon: "money-in" },
  { value: "PURCHASE_CREDIT", label: "Purchase credit note", icon: "receipt" },
  { value: "SALE_CREDIT", label: "Sales credit note", icon: "refresh" },
] as const satisfies ReadonlyArray<{ value: GstRecord["kind"]; label: string; icon: IconName }>;
const recordIcon = (kind: GstRecord["kind"]): IconName =>
  RECORD_KINDS.find((entry) => entry.value === kind)?.icon ?? "document";
const DOCUMENT_TYPES =
  ".pdf,.png,.jpg,.jpeg,.csv,.ofx,.qfx,.xlsx,.docx,.txt,.json,application/json";
const isRegister = (file: File) => /\.json$/i.test(file.name) || file.type === "application/json";
const amountLabel = (
  field: "taxable_amount" | "cgst" | "sgst" | "igst" | "cess",
  currency: string,
) =>
  field === "taxable_amount"
    ? `Taxable value (${currency})`
    : `${field.toUpperCase()} (${currency})`;
/** Papers of the month that name no GSTIN: those made before there were several. */
const SHARED = "shared";
function currentMonth(): string {
  return new Date()
    .toLocaleDateString("en-CA", { year: "numeric", month: "2-digit", timeZone: "Asia/Kolkata" })
    .replace(/^(\d{2})\/(\d{4})$/, "$2-$1");
}
/** Where this month's return stands. The heading names the step for screen
 * readers; the row of steps shows the same thing, with a tick on those passed. */
function Stepper({ step }: { step: number }): React.JSX.Element {
  return (
    <>
      <h2 className="sr-only">
        Step {step + 1} of {STEPS.length} · {STEPS[step]}
      </h2>
      <ol aria-label="Return steps" className="m-0 grid list-none grid-cols-4 gap-2 p-0">
        {STEPS.map((name, index) => (
          <li
            key={name}
            aria-current={index === step ? "step" : undefined}
            className={
              index === step
                ? "flex flex-col items-center gap-2 border-b-2 border-accent pb-2 text-center text-sm font-semibold text-text md:flex-row md:text-left"
                : "flex flex-col items-center gap-2 border-b-2 border-border pb-2 text-center text-sm text-text-2 md:flex-row md:text-left"
            }
          >
            <IconChip
              icon={index < step ? "check" : (STEP_ICONS[index] ?? "tasks")}
              size="sm"
              tone={index === step ? "solid" : "muted"}
            />
            {name}
          </li>
        ))}
      </ol>
    </>
  );
}
export function GstReturnPanel({ tenant }: { tenant: string }): React.JSX.Element {
  const [period, setPeriod] = useState(currentMonth);
  const [monthLocked, setMonthLocked] = useState(false);
  // Papers for one of several GSTINs; the rest are the papers of the period.
  const { gstins } = useIndia();
  const [chosen, setChosen] = useState<string | null>(null);
  const registration =
    gstins.length > 1 && chosen !== SHARED
      ? (gstins.find((entry) => entry.id === chosen) ?? gstins[0]!)
      : null;
  return (
    <section className="flex flex-col gap-4">
      <div className="grid grid-cols-1 items-start gap-4 sm:grid-cols-2">
        {gstins.length > 1 ? (
          <Field label="GSTIN">
            {(control) => (
              <Select
                id={control.id}
                value={registration?.id ?? SHARED}
                onValueChange={setChosen}
                disabled={monthLocked}
                options={[
                  ...gstins.map((entry) => ({ value: entry.id, label: entry.registration_number })),
                  { value: SHARED, label: "Papers not kept by GSTIN" },
                ]}
              />
            )}
          </Field>
        ) : null}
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
      </div>
      {monthLocked && <p>Save or discard changes first.</p>}
      {/^\d{4}-\d{2}$/.test(period) && (
        <GstEditor
          key={`${tenant}:${period}:${registration?.id ?? ""}`}
          tenant={tenant}
          period={period}
          registration={registration}
          onDirtyChange={setMonthLocked}
        />
      )}
    </section>
  );
}
function GstEditor({
  tenant,
  period,
  registration,
  onDirtyChange,
}: {
  tenant: string;
  period: string;
  /** The GSTIN these papers are for, when there are several. */
  registration: TaxRegistration | null;
  onDirtyChange: (dirty: boolean) => void;
}): React.JSX.Element {
  const client = useQueryClient();
  const read = (options: CallOptions = {}) =>
    registration ? gstApi.draftOf(registration.id, period, options) : gstApi.draft(period, options);
  const query = useQuery({
    queryKey: ["lm", tenant, "gst-draft", period, ...(registration ? [registration.id] : [])],
    queryFn: ({ signal }) => read({ signal }),
    staleTime: 0,
  });
  const [input, setInput] = useState<GstDraftInput>(() => ({
    ...blankGstDraft(period),
    ...(registration
      ? { registration_id: registration.id, gstin: registration.registration_number }
      : {}),
  }));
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
      const latest = await read();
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
  async function addFiles(files: File[]) {
    setBusy(true);
    setError("");
    const rows: GstRecord[] = [];
    let failure = "";
    try {
      for (const file of files) {
        const used = entryCount + rows.length;
        if (used >= 100)
          throw new Error("This draft supports 100 invoice and advance entries in total.");
        if (isRegister(file)) {
          if (file.size > 65536) throw new Error("Choose a register smaller than 64 KB.");
          const parsed = parseGstRecords(await file.text());
          if (parsed.length + used > 100)
            throw new Error(
              "This draft supports 100 invoice and advance entries in total. Split larger registers for review.",
            );
          rows.push(...parsed);
        } else {
          const object = await accountingApi.uploadMedia(file);
          if (!mounted.current) return;
          rows.push({
            ...blankGstRecord(),
            source_ref: `media:${object.id}`,
            notes: `Original: ${file.name}. Check invoice number, date and amounts.`,
          });
        }
      }
    } catch (e) {
      failure = queryError(e);
    }
    if (!mounted.current) return;
    if (rows.length > 0) edit({ records: [...input.records, ...rows] });
    if (failure) setError(failure);
    setBusy(false);
  }
  if (query.isPending)
    return (
      <div role="status" aria-label="Loading this month" className="flex flex-col gap-4">
        <Skeleton className="h-6 w-48" />
        <div className="flex flex-col gap-3">
          <Skeleton className="h-10 w-full" />
          <Skeleton className="h-10 w-full" />
        </div>
        <Skeleton className="h-11 w-full" />
      </div>
    );
  if (query.error)
    return (
      <div className="lm-tax-card" role="alert">
        <h2>We couldn’t load this month</h2>
        <p>{queryError(query.error)}</p>
        <Button variant="primary" onClick={() => void query.refetch()}>
          Try again
        </Button>
      </div>
    );
  return (
    <div className="lm-gst-workspace">
      <Stepper step={step} />
      <fieldset disabled={busy} className="lm-gst-body">
        {step === 0 && (
          <div className="lm-gst-panel">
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
                  placeholder="15 characters"
                />
              </label>
            </div>
            <GmailImport period={period} onRecords={appendRecords} onBusyChange={setBusy} />
            <div className="lm-gst-actions">
              <FilePicker
                label="Add documents"
                icon={Upload}
                multiple
                accept={DOCUMENT_TYPES}
                disabled={busy}
                onFiles={(files) => void addFiles(files)}
              />
              <Button
                variant="ghost"
                disabled={entryCount >= 100}
                onClick={() => edit({ records: [...input.records, blankGstRecord()] })}
              >
                <Plus aria-hidden="true" />
                Add manually
              </Button>
              <GstAdvanceAdd
                advances={input.advances ?? []}
                recordCount={input.records.length}
                disabled={busy}
                onChange={(advances) => edit({ advances, sales_complete: false })}
              />
            </div>
            {entryCount > 0 && (
              <p role="status" className="lm-tax-muted">
                {[
                  input.records.length > 0 &&
                    `${input.records.length} document${input.records.length === 1 ? "" : "s"}`,
                  (input.advances?.length ?? 0) > 0 &&
                    `${input.advances?.length} advance${input.advances?.length === 1 ? "" : "s"}`,
                ]
                  .filter(Boolean)
                  .join(" · ")}
              </p>
            )}
          </div>
        )}
        {step === 1 && (
          <div className="lm-gst-panel">
            {input.records.length === 0 && (input.advances?.length ?? 0) === 0 && (
              <EmptyState icon="documents" message="No documents yet." />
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
                  <IconChip icon={recordIcon(r.kind)} size="sm" className="mr-2 align-middle" />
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
                  <div className="lm-gst-form">
                    <span className="text-sm">Document type</span>
                    <ChoiceTiles<GstRecord["kind"]>
                      label="Document type"
                      value={r.kind}
                      disabled={busy}
                      options={RECORD_KINDS}
                      onChange={(kind) => rowEdit(i, { kind })}
                      className="grid-cols-2 md:grid-cols-4 lg:grid-cols-4"
                    />
                    <div className="lm-gst-fields">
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
                          data-empty={r.document_date === "" || undefined}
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
                      {(["taxable_amount", "cgst", "sgst", "igst"] as const).map((field) => (
                        <label key={field}>
                          {amountLabel(field, r.currency)}
                          <input
                            inputMode="decimal"
                            value={r[field]}
                            onChange={(e) => rowEdit(i, { [field]: e.target.value })}
                          />
                        </label>
                      ))}
                    </div>
                    <Disclosure summary="More details">
                      <div className="lm-gst-fields">
                        <label>
                          Currency
                          <input
                            value={r.currency}
                            maxLength={3}
                            onChange={(e) => rowEdit(i, { currency: e.target.value.toUpperCase() })}
                          />
                        </label>
                        <label>
                          {amountLabel("cess", r.currency)}
                          <input
                            inputMode="decimal"
                            value={r.cess}
                            onChange={(e) => rowEdit(i, { cess: e.target.value })}
                          />
                        </label>
                        <label>
                          Source reference
                          <input
                            value={r.source_ref}
                            placeholder="ID, link, or reference"
                            onChange={(e) => rowEdit(i, { source_ref: e.target.value })}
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
                          Review notes
                          <textarea
                            value={r.notes}
                            onChange={(e) => rowEdit(i, { notes: e.target.value })}
                          />
                        </label>
                      </div>
                    </Disclosure>
                  </div>
                </div>
                <GstTreatmentFields record={r} onChange={(patch) => rowEdit(i, patch)} />
                {r.document_date && !r.document_date.startsWith(period) && (
                  <p role="status">Outside {period}, not counted</p>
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
            <Disclosure summary="Match purchase bills with GSTR-2B" defaultOpen={!!input.gstr2b}>
              <Gstr2bImport input={input} onChange={edit} onBusy={setBusy} />
            </Disclosure>
            <StatementReview records={input.records} onBusyChange={setBusy} />
            <SectionTitle as="h3" icon="search">
              Anything missing?
            </SectionTitle>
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
          <div className="lm-gst-panel">
            {saved ? (
              <>
                <p>
                  Revision {saved.version} · As of {saved.summary.as_of} · {saved.summary.included}{" "}
                  reviewed documents included
                </p>
                <p role="status">{saved.summary.needs_review} documents need review</p>
                {saved.summary.included > 0 ? (
                  <div className="lm-gst-fields">
                    {(
                      [
                        ["sales", "Sales after credit notes", "money-in"],
                        ["purchases", "Purchases after credit notes", "money-out"],
                      ] as const
                    ).map(([kind, label, icon]) => (
                      <section key={kind}>
                        <h4 className="flex items-center gap-2">
                          <IconChip icon={icon} size="sm" />
                          {label}
                        </h4>
                        <dl>
                          {Object.entries(saved.summary[kind]).map(([field, amount]) => (
                            <div key={field}>
                              <dt>{field.replaceAll("_", " ").toUpperCase()}</dt>
                              <dd className="whitespace-nowrap tabular-nums">
                                {formatMoney(amount, "INR")}
                              </dd>
                            </div>
                          ))}
                        </dl>
                      </section>
                    ))}
                  </div>
                ) : (
                  <p>
                    {(saved.summary.advance_review?.included ?? 0) > 0
                      ? "No reviewed invoice amounts yet"
                      : "Not a nil return"}
                  </p>
                )}
                <p>Tax credit unreviewed</p>
                <GstAdvanceSummary draft={saved} />
                <GstEvidenceSummary draft={saved} />
                <ul>
                  {saved.summary.issues.map((issue) => (
                    <li key={issue}>{issue}</li>
                  ))}
                </ul>
              </>
            ) : (
              <p>Not a nil return</p>
            )}
          </div>
        )}
        {step === 3 && (
          <div className="lm-gst-panel">
            <p>Draft, not filed</p>
            <Button variant="primary" disabled={!saved || dirty} onClick={exportDraft}>
              <Download aria-hidden="true" size={16} strokeWidth={1.5} />
              Download draft working papers
            </Button>
            <Button
              variant="secondary"
              disabled={!saved || dirty}
              onClick={() => saved && downloadGstSchedules(saved)}
            >
              <Download aria-hidden="true" size={16} strokeWidth={1.5} />
              Download section schedules (CSV)
            </Button>
            {!dirty && saved && <GstOfflineExport draft={saved} />}
            {dirty && <p>Save changes before exporting.</p>}
          </div>
        )}
      </fieldset>
      {error && (
        <p role="alert" className="lm-tax-error">
          {error}
        </p>
      )}
      <div className="lm-gst-footer">
        {(dirty || saved) && !busy && (
          <span role="status">
            {dirty ? "Unsaved changes" : `Saved · revision ${saved?.version}`}
          </span>
        )}
        {step > 0 && (
          <Button variant="ghost" disabled={busy} onClick={() => setStep(step - 1)}>
            Back
          </Button>
        )}
        {dirty && (
          <Button
            variant="ghost"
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
        <Button
          variant="secondary"
          pending={busy}
          disabled={!input.business_name.trim()}
          onClick={() => void save()}
        >
          Save draft
        </Button>
        {step < STEPS.length - 1 && (
          <Button variant="primary" disabled={busy} onClick={() => setStep(step + 1)}>
            Continue
          </Button>
        )}
      </div>
    </div>
  );
}
