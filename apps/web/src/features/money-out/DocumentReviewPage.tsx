import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";

import {
  Badge,
  Button,
  EmptyState,
  ErrorState,
  FormField,
  PageHeader,
  Select,
  Surface,
  Text,
  TextField,
} from "@finops/ui";
import { Disclosure, Skeleton } from "@finops/ui/primitives";
import {
  billLinesMatchTotal,
  commandIdempotencyKey,
  documentSuggestions,
  reviewedDocumentFields,
  type DocumentLine,
} from "@finops/api-client";
import { PayeePicker } from "../suite/PayeePicker";
import { DraftTaxPanel, draftNeedsTaxReview } from "../suite/DraftTaxPanel";
import { describeTaxRefusal } from "../suite/lineTax";
import { useDocumentExtraction } from "./useDocumentExtraction";
import { DocumentSource } from "./DocumentSource";
import { StatementReview } from "./StatementReview";
import { SectionCard } from "../money-in/shared";
import { documentTypeIcon } from "./rowIcons";
import { useViewport } from "../../app/viewport";
import { accountingApi } from "../../lib/accounting-api";
import { usePrimaryBook } from "../../lib/finance";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  draftBillDocument,
  moneyOutReads,
  registerBill,
  reviewExtraction,
  type ExtractionRun,
} from "./api";

/** flow.offline — the document-review draft persists on this device only.
 * A draft is never a posting; the copy says exactly that. */
interface ReviewDraft {
  vendor_party_id: string;
  /** The payee bank record the bill is pinned to (optional). Only the masked label is kept. */
  beneficiary_id?: string;
  beneficiary_label?: string;
  vendor_reference: string;
  vendor_invoice_date: string;
  declared_total: string;
  due_date: string;
  memo: string;
  currency: string;
  line_items: DocumentLine[];
  bill_id?: string;
  header_id?: string;
  reviewed_run_id?: string;
  touched_fields?: string[];
}

const draftKey = (evidenceId: string, tenant: string) =>
  `lm.money-out.doc-review.${tenant}.${evidenceId}`;

function loadDraft(evidenceId: string, tenant: string): ReviewDraft | null {
  try {
    const raw = window.localStorage.getItem(draftKey(evidenceId, tenant));
    return raw ? (JSON.parse(raw) as ReviewDraft) : null;
  } catch {
    return null;
  }
}

/** Scalar extracted fields render as labelled rows; everything else
 * (the OCR text blob) renders as a readable excerpt. */
function ExtractedFields({ run }: { run: ExtractionRun }): React.JSX.Element {
  const fields = (run.corrected_fields ?? run.extracted_fields) as Record<string, unknown> | null;
  const scalars = Object.entries(fields ?? {}).filter(
    ([, v]) => typeof v === "string" || typeof v === "number",
  );
  const text =
    typeof fields?.text === "string"
      ? fields.text
      : typeof fields?.raw_text === "string"
        ? fields.raw_text
        : null;
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
      {scalars
        .filter(([k]) => k !== "text" && k !== "raw_text")
        .map(([key, value]) => (
          <div key={key} style={{ display: "flex", justifyContent: "space-between", gap: 12 }}>
            <Text variant="small" color="tertiary">
              {key.replace(/_/g, " ")}
            </Text>
            <Text variant="smallMedium" color="primary" style={{ textAlign: "right" }}>
              {String(value)}
            </Text>
          </div>
        ))}
      {text ? (
        <Surface
          tone="secondary"
          radius="md"
          style={{ padding: 10, maxHeight: 220, overflow: "auto" }}
        >
          <Text variant="caption" color="secondary" style={{ whiteSpace: "pre-wrap" }}>
            {text.length > 4000 ? `${text.slice(0, 4000)}…` : text}
          </Text>
        </Surface>
      ) : null}
      {scalars.length === 0 && !text ? (
        <Text variant="small" color="tertiary">
          No readable fields found
        </Text>
      ) : null}
      {Array.isArray(run.source_refs)
        ? run.source_refs
            .filter((source) => source && typeof source === "object" && "field" in source)
            .map((source, index) => {
              const ref = source as { field?: string; page?: number; quote?: string };
              return (
                <Text key={index} variant="caption" color="secondary">
                  {ref.field?.replace(/_/g, " ")} · page {ref.page}: {ref.quote}
                </Text>
              );
            })
        : null}
    </div>
  );
}

function DocumentFacts({ facts }: { facts: Array<[string, string]> }): React.JSX.Element {
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
      {facts.map(([label, value]) => (
        <div key={label} style={{ display: "flex", justifyContent: "space-between", gap: 12 }}>
          <Text variant="small" color="tertiary">
            {label}
          </Text>
          <Text variant="smallMedium" color="primary">
            {value}
          </Text>
        </div>
      ))}
    </div>
  );
}

/** What the reader flagged. Always visible, never folded away. */
function ExtractionWarnings({ run }: { run: ExtractionRun }): React.JSX.Element {
  return (
    <>
      {Array.isArray(run.warnings)
        ? run.warnings
            .filter((warning): warning is string => typeof warning === "string")
            .map((warning, index) => (
              <Text key={index} variant="small" role="status">
                {warning}
              </Text>
            ))
        : null}
    </>
  );
}

/** screen.document-review — "Check extracted details" (decision layout).
 * Three areas: the document, the extracted fields, and what happens next.
 * Desktop: document beside review. Phone: single column, sticky primary.
 * Confirmed details land as a commercial bill DRAFT + a payables bill
 * registration — never a posting. */
export function DocumentReviewPage({ evidenceId }: { evidenceId: string }): React.JSX.Element {
  const tenant = useActiveTenant();
  return (
    <DocumentReviewBody key={`${tenant}:${evidenceId}`} evidenceId={evidenceId} tenant={tenant} />
  );
}

function DocumentReviewBody({
  evidenceId,
  tenant,
}: {
  evidenceId: string;
  tenant: string;
}): React.JSX.Element {
  const { compact } = useViewport();
  const book = usePrimaryBook();
  const object = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "evidence", evidenceId],
    queryFn: () => moneyOutReads.getEvidenceObject(evidenceId),
    staleTime: stale.feed,
  });
  const runs = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "extraction-runs", evidenceId],
    queryFn: () => moneyOutReads.listExtractionRuns(evidenceId),
    staleTime: stale.feed,
  });
  const profile = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "entity-profile"],
    queryFn: () => moneyOutReads.entityProfile(),
    staleTime: stale.accounts,
  });
  const vendors = useQuery({
    queryKey: [...workspaceKeys.contacts(tenant), "VENDOR"],
    queryFn: ({ signal }) => accountingApi.contacts({ kind: "VENDOR", signal }),
    staleTime: stale.accounts,
  });

  const latestRun = runs.data?.runs[0] ?? null;

  const [draft, setDraft] = useState<ReviewDraft>(
    () =>
      loadDraft(evidenceId, tenant) ?? {
        vendor_party_id: "",
        vendor_reference: "",
        vendor_invoice_date: "",
        declared_total: "",
        due_date: "",
        memo: "",
        currency: "",
        line_items: [],
      },
  );
  const [savedAt, setSavedAt] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [assistWithAi, setAssistWithAi] = useState(false);
  const [notice, setNotice] = useState("");
  const queryClient = useQueryClient();
  const taxSeen = useRef<string | null>(null);
  /** The saved draft whose tax is open before it is registered. */
  const [taxOf, setTaxOf] = useState<string | null>(null);
  const dirty = useRef(false);
  const saveTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(() => {
    setDraft(
      loadDraft(evidenceId, tenant) ?? {
        vendor_party_id: "",
        vendor_reference: "",
        vendor_invoice_date: "",
        declared_total: "",
        due_date: "",
        memo: "",
        currency: "",
        line_items: [],
      },
    );
    dirty.current = false;
    touched.current = new Set(loadDraft(evidenceId, tenant)?.touched_fields ?? []);
  }, [evidenceId, tenant]);

  // flow.offline — persist the form on this device; "saved on this device".
  useEffect(() => {
    if (!dirty.current) return;
    const timer = setTimeout(() => {
      if (!dirty.current) return;
      try {
        window.localStorage.setItem(
          draftKey(evidenceId, tenant),
          JSON.stringify({ ...draft, touched_fields: Array.from(touched.current) }),
        );
        setSavedAt(new Date().toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" }));
      } catch {
        /* storage unavailable — the screen still works, the draft doesn't persist */
      }
    }, 400);
    saveTimer.current = timer;
    return () => clearTimeout(timer);
  }, [draft, evidenceId, tenant]);

  const set = (patch: Partial<ReviewDraft>) => {
    if (draft.header_id) return;
    dirty.current = true;
    Object.keys(patch).forEach((key) => touched.current.add(key));
    setDraft((d) => ({ ...d, ...patch }));
  };

  const extraction = useDocumentExtraction(
    evidenceId,
    tenant,
    !!object.data && runs.isSuccess,
    !!latestRun,
  );
  const fields = latestRun?.corrected_fields ?? latestRun?.extracted_fields;
  const touched = useRef(new Set<string>());

  const isStatement = object.data?.document_type === "BANK_STATEMENT";
  const isBill =
    object.data?.document_type === "SUPPLIER_BILL" || object.data?.document_type === "RECEIPT";
  const sourceIdentity = `${tenant}:${evidenceId}`;
  const [statementSource, setStatementSource] = useState<{ identity: string; runId?: string }>();
  const statementRunId =
    statementSource?.identity === sourceIdentity ? statementSource.runId : undefined;
  const setStatementRunId = useCallback(
    (runId: string | undefined) => {
      setStatementSource({ identity: `${tenant}:${evidenceId}`, runId });
    },
    [tenant, evidenceId],
  );
  const sourceRunId = isStatement ? statementRunId : draft.reviewed_run_id;
  const pinnedRun = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "source-run", sourceRunId],
    queryFn: ({ signal }) => moneyOutReads.getExtractionRun(sourceRunId!, { signal }),
    enabled: !!sourceRunId && sourceRunId !== latestRun?.run_id,
    staleTime: Infinity,
  });
  const sourceRun =
    isStatement && latestRun && !statementRunId
      ? undefined
      : sourceRunId && sourceRunId !== latestRun?.run_id
        ? pinnedRun.data
        : latestRun;
  const sourceFields = sourceRun?.corrected_fields ?? sourceRun?.extracted_fields;
  const sourceSuggestions = useMemo(() => documentSuggestions(sourceFields), [sourceFields]);
  useEffect(() => {
    if (!sourceRun) return;
    setDraft((prev) => {
      if (prev.header_id) return prev;
      const patch: Partial<ReviewDraft> = {};
      for (const key of [
        "vendor_reference",
        "vendor_invoice_date",
        "due_date",
        "declared_total",
        "memo",
        "currency",
      ] as const) {
        if (!prev[key] && !touched.current.has(key) && sourceSuggestions[key])
          patch[key] = sourceSuggestions[key];
      }
      if (
        !prev.line_items?.length &&
        !touched.current.has("line_items") &&
        sourceSuggestions.line_items.length
      )
        patch.line_items = sourceSuggestions.line_items;
      return { ...prev, ...patch };
    });
  }, [sourceRun, sourceSuggestions]);

  const currency = draft.currency || profile.data?.functional_currency || "";
  const missingBook = !book.isLoading && !book.data;
  const canSubmit = useMemo(
    () =>
      !!draft.vendor_party_id &&
      !!draft.vendor_reference.trim() &&
      !!draft.vendor_invoice_date &&
      !!draft.declared_total.trim() &&
      !!currency &&
      billLinesMatchTotal(draft.line_items ?? [], draft.declared_total) &&
      !!book.data &&
      !busy,
    [draft, currency, book.data, busy],
  );

  const confirm = async () => {
    if (!book.data || !currency) return;
    if (saveTimer.current) clearTimeout(saveTimer.current);
    dirty.current = false;
    setBusy(true);
    setNotice("");
    // Confirmed empty fields must survive late extraction and receipt retries.
    for (const field of [
      "vendor_party_id",
      "vendor_reference",
      "vendor_invoice_date",
      "declared_total",
      "due_date",
      "memo",
      "currency",
      "line_items",
    ]) {
      touched.current.add(field);
    }
    const confirmed = { ...draft, currency, touched_fields: Array.from(touched.current) };
    const identity = {
      evidenceId,
      book_id: book.data,
      party_id: draft.vendor_party_id,
      vendor_reference: draft.vendor_reference,
      vendor_invoice_date: draft.vendor_invoice_date,
      declared_total: draft.declared_total,
      currency: confirmed.currency,
      due_date: draft.due_date,
      memo: draft.memo,
      line_items: draft.line_items ?? [],
    };
    try {
      window.localStorage.setItem(draftKey(evidenceId, tenant), JSON.stringify(confirmed));
      setDraft(confirmed);
      // The single-shot human review — corrected fields echo what the user
      // confirmed so the extraction stays honest next to its source.
      if (
        !draft.header_id &&
        sourceRun &&
        sourceRun.review_decision == null &&
        draft.reviewed_run_id !== sourceRun.run_id
      ) {
        await reviewExtraction(
          sourceRun.run_id,
          "CORRECTED",
          reviewedDocumentFields(sourceFields, {
            vendor_party_id: draft.vendor_party_id,
            vendor_reference: draft.vendor_reference,
            vendor_invoice_date: draft.vendor_invoice_date,
            declared_total: draft.declared_total,
            currency: confirmed.currency,
            due_date: draft.due_date,
            memo: draft.memo,
            line_items: (draft.line_items ?? []).map((line) => ({ ...line })),
          }),
          commandIdempotencyKey("document.extraction.review", { run: sourceRun.run_id, identity }),
        );
        setDraft((prev) => ({ ...prev, reviewed_run_id: sourceRun.run_id }));
      }
      const doc = draft.header_id
        ? null
        : await draftBillDocument(
            {
              party_id: draft.vendor_party_id,
              book_id: book.data,
              currency: confirmed.currency,
              due_date: draft.due_date || null,
              memo: draft.memo || `Vendor bill ${draft.vendor_reference}`,
              lines: draft.line_items?.length
                ? draft.line_items
                : [
                    {
                      description: draft.memo || `Vendor bill ${draft.vendor_reference}`,
                      quantity: "1.0000",
                      unit_price: draft.declared_total,
                    },
                  ],
            },
            commandIdempotencyKey("document.bill.draft", identity),
          );
      const headerId =
        draft.header_id ?? (doc?.receipt.result as { header_id?: string } | null)?.header_id;
      if (!headerId) throw new Error("Draft returned no header id.");
      const prepared = {
        ...confirmed,
        header_id: headerId,
        reviewed_run_id: draft.reviewed_run_id ?? sourceRun?.run_id,
      };
      setDraft(prepared);
      window.localStorage.setItem(draftKey(evidenceId, tenant), JSON.stringify(prepared));
      // GST that would go to cost is seen before the bill is registered.
      if (taxSeen.current !== headerId) {
        const look = await draftNeedsTaxReview(queryClient, tenant, headerId);
        taxSeen.current = headerId;
        if (look) {
          setTaxOf(headerId);
          return;
        }
      }
      const registration = await registerBill(
        {
          header_id: headerId,
          vendor_reference: draft.vendor_reference,
          vendor_invoice_date: draft.vendor_invoice_date,
          evidence_id: evidenceId,
          beneficiary_id: draft.beneficiary_id ?? null,
        },
        commandIdempotencyKey("document.bill.register", {
          headerId,
          vendor_reference: draft.vendor_reference,
          vendor_invoice_date: draft.vendor_invoice_date,
          evidenceId,
          ...(draft.beneficiary_id ? { beneficiary_id: draft.beneficiary_id } : {}),
        }),
      );
      const payload = registration.receipt.result as {
        bill?: { bill_id?: string; duplicate_state?: string };
        duplicate_conflict?: boolean;
        suspect_of_bill_id?: string | null;
        work_item_id?: string | null;
      } | null;
      const billId = payload?.bill?.bill_id;
      if (!billId) {
        setNotice("The bill registered against an existing record — check the bills list.");
        navigate("/app/money/bills");
        return;
      }
      dirty.current = false;
      window.localStorage.setItem(
        draftKey(evidenceId, tenant),
        JSON.stringify({ ...draft, bill_id: billId }),
      );
      const suspect =
        payload?.duplicate_conflict ||
        payload?.suspect_of_bill_id ||
        payload?.bill?.duplicate_state === "SUSPECT";
      navigate(suspect ? `/app/money/bills/${billId}/duplicate` : `/app/money/bills/${billId}`);
    } catch (reason) {
      const refusal = describeTaxRefusal(reason instanceof Error ? reason.message : null, {
        action: "register",
      });
      setNotice(refusal?.sentence ?? queryError(reason));
    } finally {
      setBusy(false);
    }
  };

  if (object.error) {
    return (
      <div className="lm-page">
        <PageHeader title="Check extracted details" />
        <ErrorState
          title="Couldn't open the document"
          body={queryError(object.error)}
          onRetry={() => void object.refetch()}
        />
      </div>
    );
  }

  const alreadyRegistered = draft.bill_id;

  return (
    <div className="lm-page">
      <PageHeader
        title="Check extracted details"
        actions={
          savedAt && !compact ? (
            <Badge tone="neutral">{`Saved on this device · ${savedAt}`}</Badge>
          ) : undefined
        }
      />
      {savedAt && compact ? (
        <p className="text-sm text-text-2">{`Saved on this device · ${savedAt}`}</p>
      ) : null}
      {notice || extraction.error ? (
        <Surface tone="secondary" radius="md" style={{ padding: 12 }} role="alert">
          <Text variant="small" color="primary">
            {notice || extraction.error}
          </Text>
        </Surface>
      ) : null}
      {alreadyRegistered ? (
        <SectionCard icon="check" title="Already registered">
          <Button
            icon="arrow-up-right"
            onClick={() => navigate(`/app/money/bills/${alreadyRegistered}`)}
          >
            Open the bill
          </Button>
        </SectionCard>
      ) : (
        <div className="lm-grid-2">
          <SectionCard icon={documentTypeIcon(object.data?.document_type ?? "")} title="Document">
            {object.isLoading ? (
              <div role="status" aria-label="Loading the document" className="flex flex-col gap-2">
                <Skeleton className="h-5 w-full" />
                <Skeleton className="h-5 w-full" />
                <Skeleton className="h-5 w-full" />
                <Skeleton className="h-5 w-full" />
              </div>
            ) : null}
            {object.data ? (
              <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
                <DocumentFacts
                  facts={[
                    ["Type", object.data.document_type.replace(/_/g, " ")],
                    ["Received", object.data.received_at?.slice(0, 10) ?? "—"],
                  ]}
                />
                {(object.data.source_media_object_id ||
                  Array.isArray(sourceRun?.source_refs) ||
                  (!latestRun && extraction.job?.evidence_version_id)) &&
                (!isStatement || !latestRun || statementRunId) &&
                (!sourceRunId || sourceRun) ? (
                  <DocumentSource
                    binding={{
                      evidenceId,
                      evidenceVersionId:
                        sourceRun?.evidence_version_id ??
                        (!latestRun ? extraction.job?.evidence_version_id : undefined),
                      sourceRefs: sourceRun?.source_refs,
                      originalMediaId: object.data.source_media_object_id,
                      originalChecksum: object.data.checksum_sha256,
                    }}
                    tenant={tenant}
                  />
                ) : null}
                {pinnedRun.error ? (
                  <Text role="alert">
                    The reviewed extraction source could not load.{" "}
                    <button onClick={() => void pinnedRun.refetch()}>Retry source</button>
                  </Text>
                ) : null}
                <Disclosure summary="File details">
                  <DocumentFacts
                    facts={[
                      ["Channel", object.data.origin_channel],
                      ["Checksum", `${object.data.checksum_sha256.slice(0, 12)}…`],
                    ]}
                  />
                </Disclosure>
              </div>
            ) : null}
          </SectionCard>
          <div style={{ display: "flex", flexDirection: "column", gap: 16, minWidth: 0 }}>
            <SectionCard
              icon="sparkles"
              title="Extracted fields"
              subtitle={
                sourceRun
                  ? `${sourceRun.parser_name} · ${sourceRun.status.toLowerCase()}${sourceRun.review_decision != null ? " · reviewed" : ""}`
                  : undefined
              }
            >
              <div style={{ display: "flex", flexDirection: "column", gap: 12 }}>
                {sourceRun ? (
                  <ExtractionWarnings run={sourceRun} />
                ) : (
                  <EmptyState
                    icon={pinnedRun.error ? "warning" : extraction.working ? "clock" : "sparkles"}
                    title={
                      sourceRunId
                        ? pinnedRun.error
                          ? "Reviewed extraction unavailable"
                          : "Loading reviewed extraction"
                        : extraction.working
                          ? "Reading your document"
                          : "Ready to extract"
                    }
                  />
                )}
                {extraction.working ? (
                  <Text variant="small" role="status">
                    {extraction.job?.state === "LEASED" ? "Extracting…" : "Queued"}
                  </Text>
                ) : null}
                {runs.error ? (
                  <Text variant="small" role="alert">
                    Extraction history could not load.{" "}
                    <button onClick={() => void runs.refetch()}>Retry history</button>
                  </Text>
                ) : null}
                {isBill ? (
                  <div className="lm-form">
                    {sourceSuggestions.vendor_name ? (
                      <Text variant="small" color="secondary">
                        Vendor on source: {sourceSuggestions.vendor_name}
                      </Text>
                    ) : null}
                    <FormField label="Vendor" required>
                      <Select
                        disabled={busy || !!draft.header_id}
                        aria-label="Vendor"
                        value={draft.vendor_party_id}
                        onChange={(event) =>
                          set({
                            vendor_party_id: event.target.value,
                            beneficiary_id: undefined,
                            beneficiary_label: undefined,
                          })
                        }
                      >
                        <option value="">Choose a vendor…</option>
                        {(vendors.data?.contacts ?? [])
                          .filter((contact) => contact.party_id)
                          .map((contact) => (
                            <option key={contact.party_id} value={contact.party_id ?? ""}>
                              {contact.name}
                            </option>
                          ))}
                      </Select>
                    </FormField>
                    <PayeePicker
                      partyId={draft.vendor_party_id || null}
                      currency={currency || undefined}
                      disabled={busy || !!draft.header_id}
                      value={
                        draft.beneficiary_id
                          ? {
                              id: draft.beneficiary_id,
                              label: draft.beneficiary_label ?? "Payee bank account",
                              currency,
                            }
                          : null
                      }
                      onChange={(payee) =>
                        set({ beneficiary_id: payee?.id, beneficiary_label: payee?.label })
                      }
                    />
                    <div className="lm-form-grid">
                      <FormField label="Vendor reference" required>
                        <TextField
                          disabled={busy || !!draft.header_id}
                          aria-label="Vendor reference"
                          value={draft.vendor_reference}
                          placeholder="e.g. PPS-208"
                          onChange={(event) => set({ vendor_reference: event.target.value })}
                        />
                      </FormField>
                      <FormField label="Invoice date" required>
                        <TextField
                          disabled={busy || !!draft.header_id}
                          type="date"
                          aria-label="Invoice date"
                          value={draft.vendor_invoice_date}
                          onChange={(event) => set({ vendor_invoice_date: event.target.value })}
                        />
                      </FormField>
                      <FormField label="Currency">
                        <TextField
                          disabled={busy || !!draft.header_id}
                          aria-label="Currency"
                          placeholder="Document currency"
                          value={currency}
                          maxLength={3}
                          onChange={(event) => set({ currency: event.target.value.toUpperCase() })}
                        />
                      </FormField>
                      <FormField label="Declared total" required>
                        <TextField
                          disabled={busy || !!draft.header_id}
                          aria-label="Declared total"
                          value={draft.declared_total}
                          placeholder="0.0000"
                          inputMode="decimal"
                          onChange={(event) => set({ declared_total: event.target.value })}
                        />
                      </FormField>
                      <FormField label="Due date">
                        <TextField
                          disabled={busy || !!draft.header_id}
                          type="date"
                          aria-label="Due date"
                          value={draft.due_date}
                          onChange={(event) => set({ due_date: event.target.value })}
                        />
                      </FormField>
                    </div>
                    <FormField label="Memo">
                      <TextField
                        disabled={busy || !!draft.header_id}
                        aria-label="Memo"
                        value={draft.memo}
                        onChange={(event) => set({ memo: event.target.value })}
                      />
                    </FormField>
                    {draft.line_items?.length ? (
                      <fieldset
                        style={{
                          border: "1px solid var(--lm-border-default)",
                          borderRadius: "var(--lm-radius-card)",
                          padding: 12,
                        }}
                      >
                        <legend>Suggested line items</legend>
                        {draft.line_items.map((line, index) => (
                          <div className="lm-form" key={index}>
                            <Text variant="caption">Line {index + 1}</Text>
                            {(["description", "quantity", "unit_price"] as const).map((field) => (
                              <FormField key={field} label={field.replace(/_/g, " ")}>
                                <TextField
                                  disabled={busy || !!draft.header_id}
                                  aria-label={`Line ${index + 1} ${field}`}
                                  value={line[field]}
                                  onChange={(event) =>
                                    set({
                                      line_items: draft.line_items.map((item, i) =>
                                        i === index
                                          ? { ...item, [field]: event.target.value }
                                          : item,
                                      ),
                                    })
                                  }
                                />
                              </FormField>
                            ))}
                          </div>
                        ))}
                        <Button variant="ghost" onClick={() => set({ line_items: [] })}>
                          Use a single line for the declared total
                        </Button>
                      </fieldset>
                    ) : null}
                  </div>
                ) : null}
                {sourceRun ? (
                  // A bill's form carries the values; anything else shows what was read.
                  <Disclosure
                    key={isBill ? "bill" : "other"}
                    summary="Text read from the document"
                    defaultOpen={!isBill}
                  >
                    <ExtractedFields run={sourceRun} />
                  </Disclosure>
                ) : null}
                <label style={{ display: "flex", gap: 8 }}>
                  <input
                    type="checkbox"
                    checked={assistWithAi}
                    onChange={(e) => setAssistWithAi(e.target.checked)}
                    disabled={extraction.working}
                  />
                  Send extracted text to your AI provider
                </label>
                <Text variant="caption" color="secondary">
                  If document automation is on, AI reads bills and receipts anyway.
                </Text>
                <div>
                  <Button
                    variant="secondary"
                    icon="ask"
                    onClick={() => void extraction.start(assistWithAi, true)}
                    loading={extraction.working}
                    disabled={!object.data?.source_media_object_id}
                  >
                    {latestRun ? "Extract again" : "Extract details"}
                  </Button>
                </div>
              </div>
            </SectionCard>
            {isStatement ? (
              <StatementReview
                tenant={tenant}
                key={`${tenant}:${evidenceId}`}
                evidenceId={evidenceId}
                runId={latestRun?.run_id}
                fields={fields}
                bookId={book.data ?? null}
                onSourceRunChange={setStatementRunId}
                source={sourceRun ? { runId: sourceRun.run_id, fields: sourceFields } : undefined}
              />
            ) : isBill ? (
              <>
                {taxOf && taxOf === draft.header_id ? (
                  <DraftTaxPanel
                    tenant={tenant}
                    headerId={taxOf}
                    reviewing={!notice && !busy}
                    words="Check the tax, then finish the bill."
                    onChanged={() => setNotice("")}
                  />
                ) : null}
                <section aria-label="Register bill" className="lm-sticky-cta flex flex-col gap-2">
                  {missingBook ? <ErrorState title="No active book" /> : null}
                  {draft.header_id ? (
                    <Text variant="small" role="status">
                      Draft bill saved
                    </Text>
                  ) : null}
                  {draft.line_items?.length &&
                  !billLinesMatchTotal(draft.line_items, draft.declared_total) ? (
                    <Text variant="small" role="alert">
                      Line totals must equal the declared total.
                    </Text>
                  ) : null}
                  <Button onClick={() => void confirm()} loading={busy} disabled={!canSubmit}>
                    {draft.header_id ? "Finish bill registration" : "Confirm details"}
                  </Button>
                </section>
              </>
            ) : (
              <SectionCard icon="success" title="Document saved">
                <Button variant="secondary" onClick={() => navigate("/app/money/evidence")}>
                  Open Documents
                </Button>
              </SectionCard>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
