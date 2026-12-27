import React, { useEffect, useRef, useState } from "react";
import { View } from "react-native";
import * as FileSystem from "expo-file-system/legacy";
import * as Sharing from "expo-sharing";
import { useQuery } from "@tanstack/react-query";
import {
  blankGstDraft,
  blankGstRecord,
  gstApi,
  gstReviewPackage,
  parseGstRecords,
  parseGstr2b,
  gstr2bExpectedDate,
  gstSectionsCsv,
  requestJson,
  suggestGstFields,
  type GstDraft,
  type GstDraftInput,
  type GstRecord,
  formatMoney,
  indiaToday,
} from "@finops/api-client";
import {
  Button,
  CardShell,
  FormField,
  NText,
  TextField,
  Checkbox,
} from "@finops/ui-native";
import { DateField } from "../../components/date-field";
import { pickDocument, uploadDocument } from "../../lib/documents";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { StatementReviewNative } from "./StatementReviewNative";
import { GstTreatmentNative, GstSectionsNative } from "./GstEvidenceNative";
import {
  GstAdvanceAddNative,
  GstAdvanceNative,
  GstAdvanceSummaryNative,
} from "./GstAdvanceNative";
import { answered, attemptKey } from "../../lib/attempt-key";
const STEPS = ["Add records", "Check questions", "Review totals", "Export"];
const STEP_ICONS = ["plus", "search", "accounting", "send"] as const;
const KIND_ICONS = {
  PURCHASE: "money-out",
  SALE: "money-in",
  PURCHASE_CREDIT: "refresh",
  SALE_CREDIT: "refresh",
} as const;
export function GstReturnScreen(): React.JSX.Element {
  const tenant = useActiveTenant();
  const [period, setPeriod] = useState(() => indiaToday().slice(0, 7));
  const [monthLocked, setMonthLocked] = useState(false);
  return (
    <>
      <FormField label="Return month (YYYY-MM)">
        <TextField
          editable={!monthLocked}
          accessibilityLabel="Return month"
          value={period}
          onChangeText={setPeriod}
        />
      </FormField>
      {/^\d{4}-\d{2}$/.test(period) && (
        <Editor
          key={`${tenant}:${period}`}
          tenant={tenant}
          period={period}
          onDirtyChange={setMonthLocked}
        />
      )}
    </>
  );
}
function Editor({
  tenant,
  period,
  onDirtyChange,
}: {
  tenant: string;
  period: string;
  onDirtyChange: (dirty: boolean) => void;
}): React.JSX.Element {
  const query = useQuery({
    queryKey: ["lm", tenant, "gst-draft", period],
    queryFn: ({ signal }) => gstApi.draft(period, { signal }),
  });
  const [input, setInput] = useState<GstDraftInput>(() =>
    blankGstDraft(period),
  );
  const entryCount = input.records.length + (input.advances?.length ?? 0);
  const [saved, setSaved] = useState<GstDraft | null>(null);
  const [dirty, setDirty] = useState(false);
  const [step, setStep] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const pending = useRef<{ input: GstDraftInput; key: string } | null>(null);
  const live = useRef(true);
  useEffect(() => onDirtyChange(dirty || busy), [dirty, busy, onDirtyChange]);
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);
  useEffect(() => {
    if (query.data && !dirty) {
      setInput({ ...query.data.input, expected_version: query.data.version });
      setSaved(query.data);
    }
  }, [query.data, dirty]);
  function edit(patch: Partial<GstDraftInput>) {
    setInput((v) => ({ ...v, ...patch }));
    setDirty(true);
    pending.current = null;
  }
  function row(index: number, patch: Partial<GstRecord>) {
    edit({
      records: input.records.map((r, i) =>
        i === index ? { ...r, ...patch, reviewed: patch.reviewed ?? false } : r,
      ),
    });
  }
  async function run(fn: () => Promise<void>) {
    setBusy(true);
    setError("");
    try {
      await fn();
    } catch (e) {
      if (live.current) setError(queryError(e));
    } finally {
      if (live.current) setBusy(false);
    }
  }
  async function save() {
    pending.current ??= {
      input: JSON.parse(JSON.stringify(input)) as GstDraftInput,
      key: attemptKey("gst-draft"),
    };
    const result = await gstApi
      .save(pending.current.input, pending.current.key)
      .catch((error: unknown) => {
        // A refusal is final for its key; a lost answer goes again with it.
        if (answered(error)) pending.current = null;
        throw error;
      });
    if (result.receipt.state !== "SUCCEEDED") {
      pending.current = null;
      throw new Error(
        "Draft was not saved. Check access and reload the latest revision.",
      );
    }
    const draft = await gstApi.draft(period);
    if (!draft)
      throw new Error(
        "Saved revision could not be loaded. Retry to recover it.",
      );
    if (live.current) {
      setInput({ ...draft.input, expected_version: draft.version });
      setSaved(draft);
      setDirty(false);
      pending.current = null;
    }
  }
  async function import2b() {
    const file = await pickDocument();
    if (!file || !live.current) return;
    const info = await FileSystem.getInfoAsync(file.uri);
    if (!info.exists || (info.size ?? 0) > 1_000_000)
      throw new Error("Choose GSTR-2B JSON under 1 MB.");
    const parsed = parseGstr2b(
      await FileSystem.readAsStringAsync(file.uri),
      `file:${file.name}`,
    );
    if (!live.current) return;
    if (
      parsed.statement.period !== period ||
      parsed.statement.gstin !== input.gstin
    )
      throw new Error("GSTR-2B must match this month and GSTIN.");
    const media = await uploadDocument(file);
    if (live.current) {
      edit({
        gstr2b: {
          ...parsed.statement,
          source_ref: `media:${media.id}`,
          records: parsed.statement.records.map((record) => ({
            ...record,
            source_ref: `media:${media.id}`,
          })),
        },
      });
      setError(parsed.warnings.join(" "));
    }
  }
  async function shareOffline(file: { filename: string; csv: string }) {
    const name = file.filename
      .replace(/[^a-z0-9_.-]/gi, "_")
      .replaceAll("..", "_");
    const path = FileSystem.cacheDirectory + `GST-${period}-${name}`;
    await FileSystem.writeAsStringAsync(path, file.csv);
    await Sharing.shareAsync(path, {
      mimeType: "text/csv",
      UTI: "public.comma-separated-values-text",
    });
  }
  async function shareSections() {
    if (!saved || dirty) return;
    const path =
      FileSystem.cacheDirectory +
      `GST-${period}-sections-r${saved.version}.csv`;
    await FileSystem.writeAsStringAsync(path, gstSectionsCsv(saved));
    await Sharing.shareAsync(path, {
      mimeType: "text/csv",
      UTI: "public.comma-separated-values-text",
    });
  }
  async function importFile() {
    const file = await pickDocument();
    if (!file || !live.current) return;
    if (entryCount >= 100)
      throw new Error(
        "This draft supports 100 invoice and advance entries in total.",
      );
    if (file.name.toLowerCase().endsWith(".json")) {
      const info = await FileSystem.getInfoAsync(file.uri);
      if (!info.exists || (info.size ?? 0) > 65536)
        throw new Error("Choose a JSON register under 64 KB.");
      const records = parseGstRecords(
        await FileSystem.readAsStringAsync(file.uri),
      );
      if (records.length + entryCount > 100)
        throw new Error(
          "This draft supports 100 invoice and advance entries in total.",
        );
      if (live.current) edit({ records: [...input.records, ...records] });
    } else {
      const object = await uploadDocument(file);
      if (live.current)
        edit({
          records: [
            ...input.records,
            {
              ...blankGstRecord(),
              source_ref: `media:${object.id}`,
              invoice_number: "",
              notes:
                "Check invoice number, date and amounts against the original document.",
            },
          ],
        });
    }
  }
  async function share() {
    if (!saved || dirty) return;
    if (!(await Sharing.isAvailableAsync()))
      throw new Error("Sharing is unavailable on this device.");
    const path = `${FileSystem.cacheDirectory}GST-${period}-draft-r${saved.version}.json`;
    await FileSystem.writeAsStringAsync(path, gstReviewPackage(saved));
    await Sharing.shareAsync(path, { mimeType: "application/json" });
  }
  if (query.isPending)
    return <NText accessibilityRole="text">Loading your GST draft…</NText>;
  if (query.error)
    return (
      <CardShell icon="warning" title="We couldn’t load this month">
        <NText>{queryError(query.error)}</NText>
        <Button onPress={() => void query.refetch()}>Try again</Button>
      </CardShell>
    );
  return (
    <View style={{ gap: 16 }}>
      <CardShell
        icon="tax"
        title="Let’s prepare your GST"
        subtitle="Monthly draft · GSTR-1 and GSTR-3B working papers"
      >
        <NText>
          Add records, check the details, and review your totals. Open months
          need the remaining records after month end.
        </NText>
      </CardShell>
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 8 }}>
        {STEPS.map((label, i) => (
          <Button
            key={label}
            icon={STEP_ICONS[i]}
            disabled={busy}
            variant={i === step ? "primary" : "secondary"}
            onPress={() => setStep(i)}
          >
            {i + 1}. {label}
          </Button>
        ))}
      </View>
      {step === 0 && (
        <CardShell icon="workspace" title="Your business and records">
          <FormField label="Business name">
            <TextField
              accessibilityLabel="Business name"
              editable={!busy}
              value={input.business_name}
              onChangeText={(business_name) => edit({ business_name })}
            />
          </FormField>
          <FormField label="GSTIN">
            <TextField
              accessibilityLabel="GSTIN"
              editable={!busy}
              value={input.gstin}
              autoCapitalize="characters"
              maxLength={15}
              onChangeText={(gstin) =>
                edit({
                  gstin: gstin.toUpperCase(),
                  registration_confirmed: false,
                })
              }
            />
          </FormField>
          <NText>
            Upload a bill, statement or prepared JSON register. Bank payments do
            not establish GST credit. Use the desktop app to connect Gmail.
          </NText>
          <Button
            disabled={busy || entryCount >= 100}
            onPress={() => void run(importFile)}
          >
            Choose a document
          </Button>
          <Button
            disabled={busy || entryCount >= 100}
            variant="secondary"
            onPress={() =>
              edit({ records: [...input.records, blankGstRecord()] })
            }
          >
            Add manually
          </Button>
          <NText>{input.records.length} documents added</NText>
          <GstAdvanceAddNative
            advances={input.advances ?? []}
            recordCount={input.records.length}
            disabled={busy}
            onChange={(advances) => edit({ advances, sales_complete: false })}
          />
        </CardShell>
      )}
      {step === 1 && (
        <>
          <NText>
            Check every field against the original. Changing a field clears its
            reviewed status.
          </NText>
          <GstAdvanceNative
            advances={input.advances ?? []}
            invoices={input.records}
            period={period}
            disabled={busy}
            onChange={(advances) => edit({ advances, sales_complete: false })}
            onBusyChange={setBusy}
          />
          {input.records.map((r, i) => (
            <CardShell
              icon="document"
              key={i}
              title={`Document ${i + 1} · ${r.reviewed ? "Reviewed" : "Needs review"}`}
            >
              {(
                ["PURCHASE", "SALE", "PURCHASE_CREDIT", "SALE_CREDIT"] as const
              ).map((kind) => (
                <Button
                  key={kind}
                  icon={KIND_ICONS[kind]}
                  disabled={busy}
                  variant={r.kind === kind ? "primary" : "secondary"}
                  onPress={() => row(i, { kind })}
                >
                  {kind.replaceAll("_", " ")}
                </Button>
              ))}
              {(
                [
                  ["currency", "Currency code (INR, USD, …)"],
                  ["invoice_number", "Invoice number"],
                  ["document_date", "Invoice date"],
                  ["counterparty", "Supplier or customer"],
                  ["taxable_amount", "Taxable value (₹)"],
                  ["cgst", "CGST (₹)"],
                  ["sgst", "SGST (₹)"],
                  ["igst", "IGST (₹)"],
                  ["cess", "Cess (₹)"],
                  ["source_ref", "Source reference"],
                  ["notes", "Review notes"],
                ] as const
              ).map(([field, label]) => (
                <FormField key={field} label={label}>
                  {field === "document_date" ? (
                    <DateField
                      label={`${label} document ${i + 1}`}
                      disabled={busy}
                      required={false}
                      value={r.document_date}
                      onChange={(document_date) => row(i, { document_date })}
                    />
                  ) : (
                    <TextField
                      accessibilityLabel={`${label} document ${i + 1}`}
                      editable={!busy}
                      value={r[field]}
                      onChangeText={(value) => row(i, { [field]: value })}
                    />
                  )}
                </FormField>
              ))}
              <Checkbox
                disabled={busy}
                checked={r.reverse_charge}
                onCheckedChange={(reverse_charge) => row(i, { reverse_charge })}
                label="Reverse charge applies"
              />
              {r.source_ref.startsWith("media:") && (
                <Button
                  variant="secondary"
                  disabled={busy}
                  onPress={() =>
                    void run(async () => {
                      const id = r.source_ref.slice(6);
                      const result = await requestJson<{
                        extraction: { text: string };
                      }>(`/api/v1/media/${encodeURIComponent(id)}/extract`, {
                        method: "POST",
                      });
                      if (live.current)
                        row(i, suggestGstFields(result.extraction.text));
                    })
                  }
                >
                  Suggest fields from document text · review required
                </Button>
              )}
              <GstTreatmentNative
                disabled={busy}
                record={r}
                onChange={(patch) => row(i, patch)}
              />
              {r.document_date && !r.document_date.startsWith(period) && (
                <NText>
                  This document is outside the selected month and will not count
                  in its totals.
                </NText>
              )}
              <Button
                disabled={busy}
                variant="secondary"
                onPress={() => row(i, { excluded: !r.excluded })}
              >
                {r.excluded ? "Include document" : "Exclude document"}
              </Button>
              <Button
                disabled={busy}
                variant="secondary"
                onPress={() => row(i, { reviewed: !r.reviewed })}
              >
                {r.reviewed
                  ? "Mark for review"
                  : "I checked against the source"}
              </Button>
            </CardShell>
          ))}
          <CardShell icon="link" title="Match purchase bills with GSTR-2B">
            <NText>
              Draft GSTR-2B is normally generated on{" "}
              {gstr2bExpectedDate(period)}. Recompute it after changing IMS
              actions.
            </NText>
            <Button disabled={busy} onPress={() => void run(import2b)}>
              Import GSTR-2B JSON
            </Button>
            {input.gstr2b && (
              <>
                <NText>
                  {input.gstr2b.records.length} records imported. Compare every
                  relevant table against the original.
                </NText>
                <Checkbox
                  disabled={
                    busy || (input.gstr2b.unsupported_tables?.length ?? 0) > 0
                  }
                  checked={Boolean(input.gstr2b.complete)}
                  onCheckedChange={(complete) =>
                    edit({ gstr2b: { ...input.gstr2b!, complete } })
                  }
                  label="All relevant statement records included"
                />
              </>
            )}
          </CardShell>
          <StatementReviewNative
            records={input.records}
            onBusyChange={setBusy}
          />
          <CardShell icon="search" title="Anything missing?">
            {(
              [
                ["registration_confirmed", "Registration and GSTIN checked"],
                ["sales_complete", "All sales and advances included"],
                ["purchases_complete", "All purchases included"],
              ] as const
            ).map(([field, label]) => (
              <Checkbox
                key={field}
                disabled={busy}
                checked={Boolean(input[field])}
                onCheckedChange={(checked) => edit({ [field]: checked })}
                label={label}
              />
            ))}
          </CardShell>
        </>
      )}
      {step === 2 && (
        <CardShell icon="accounting" title="Saved totals">
          {dirty && <NText>Save changes to refresh these totals.</NText>}
          {saved ? (
            <>
              <NText>
                Revision {saved.version} · As of {saved.summary.as_of}
              </NText>
              <NText>
                {saved.summary.needs_review} documents need review or separate
                tax treatment.
              </NText>
              {saved.summary.included > 0 ? (
                (["sales", "purchases"] as const).map((kind) => (
                  <View key={kind}>
                    <NText>{kind.toUpperCase()} AFTER CREDIT NOTES</NText>
                    {Object.entries(saved.summary[kind]).map(
                      ([field, amount]) => (
                        <NText
                          key={field}
                          style={{ fontVariant: ["tabular-nums"] }}
                        >
                          {field.replaceAll("_", " ")}:{" "}
                          {formatMoney(amount, "INR")}
                        </NText>
                      ),
                    )}
                  </View>
                ))
              ) : (
                <NText>
                  {(saved.summary.advance_review?.included ?? 0) > 0
                    ? "No reviewed invoice amounts yet. Advance schedules are shown separately below."
                    : "No reviewed amounts yet. Check your documents to see totals. This does not establish a nil return."}
                </NText>
              )}
              <NText>
                Purchase tax is recorded tax. Eligible credit and net tax
                payable need review.
              </NText>
              <GstAdvanceSummaryNative draft={saved} />
              <GstSectionsNative draft={saved} />
              {saved.summary.issues.map((issue) => (
                <NText key={issue}>• {issue}</NText>
              ))}
            </>
          ) : (
            <NText>
              Save a draft to calculate your reviewed documents. No documents
              does not mean a nil return.
            </NText>
          )}
        </CardShell>
      )}
      {step === 3 && (
        <CardShell icon="documents" title="Your review package">
          <NText>
            Share draft records, totals, sources and open questions with your
            accountant. Supported sales also have CSV files for the official GST
            Returns Offline Tool; validate the complete return there before
            submission.
          </NText>
          <Button
            disabled={busy || dirty || !saved}
            onPress={() => void run(share)}
          >
            Share draft working papers
          </Button>
          <Button
            variant="secondary"
            disabled={busy || dirty || !saved}
            onPress={() => void run(shareSections)}
          >
            Share section schedules (CSV)
          </Button>
          {!dirty && saved?.summary.offline_export && (
            <>
              <NText>{saved.summary.offline_export.instructions}</NText>
              {saved.summary.offline_export.blocked.map((r, i) => (
                <NText key={i}>
                  • {r.invoice_number ?? r.source_ref}: {r.reason}
                </NText>
              ))}
              {saved.summary.offline_export.files.map((file) => (
                <Button
                  key={file.filename}
                  disabled={busy}
                  variant="secondary"
                  onPress={() => void run(() => shareOffline(file))}
                >
                  Share {file.section.toUpperCase()} offline CSV
                </Button>
              ))}
            </>
          )}
        </CardShell>
      )}
      {error ? <NText accessibilityRole="alert">{error}</NText> : null}
      <NText>
        {busy
          ? "Working…"
          : dirty
            ? "Unsaved changes"
            : saved
              ? `Saved · revision ${saved.version}`
              : "No saved draft yet"}
      </NText>
      <Button
        disabled={busy || !input.business_name.trim()}
        onPress={() => void run(save)}
      >
        Save draft
      </Button>
      {dirty && (
        <Button
          variant="secondary"
          disabled={busy}
          onPress={() => {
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
        <Button
          disabled={busy}
          variant="secondary"
          onPress={() => setStep(step + 1)}
        >
          Continue to {STEPS[step + 1]?.toLowerCase()}
        </Button>
      )}
    </View>
  );
}
