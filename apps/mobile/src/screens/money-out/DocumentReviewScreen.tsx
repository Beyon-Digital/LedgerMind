import React, {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { View } from "react-native";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useLocalSearchParams, useRouter } from "expo-router";

import {
  Badge,
  Button,
  CardShell,
  EmptyState,
  ErrorState,
  FormField,
  Kv,
  NText,
  Illustration,
  Notice,
  Surface,
  TextField,
  useTheme,
  Switch,
} from "@finops/ui-native";

import {
  billLinesMatchTotal,
  commandIdempotencyKey,
  documentSuggestions,
  documentApi,
  readStatementText,
  reviewedDocumentFields,
  type DocumentLine,
} from "@finops/api-client";
import { shareStoredDocument } from "../../lib/documents";
import {
  readDocumentDraft,
  writeDocumentDraft,
} from "../../lib/document-drafts";
import { useDocumentExtraction } from "./useDocumentExtraction";
import { StatementReview } from "./StatementReview";
import { accountingApi } from "../../lib/api";
import { usePrimaryBook } from "../../lib/finance";
import {
  draftBillDocument,
  getErrorDetail,
  moneyOutReads,
  registerBill,
  reviewExtraction,
} from "../../lib/money-out";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { DateField } from "../../components/date-field";
import { ScreenShell } from "../../components/shell";
import { RowsSkeleton } from "../../components/skeletons";
import { billRefusalNotice } from "../money/lineTaxView";
import { FieldPicker } from "../money/shared";
import { useIndia } from "../../lib/india-tax";
import { BillTax, hasUnclaimedGst } from "./BillTax";

interface ReviewDraft {
  vendor_party_id: string;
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

const EMPTY_DRAFT: ReviewDraft = {
  vendor_party_id: "",
  vendor_reference: "",
  vendor_invoice_date: "",
  declared_total: "",
  due_date: "",
  memo: "",
  currency: "",
  line_items: [],
};

const draftKey = (evidenceId: string, tenant: string) =>
  `lm.money-out.doc-review.${tenant}.${evidenceId}`;

/** screen.document-review — "Check extracted details" + flow.offline's
 * local-draft leg. The draft persists to AsyncStorage on every keystroke —
 * "saved on this device" stays honest because nothing reaches the ledger
 * until Confirm runs the command chain. */
export function DocumentReviewScreen(): React.JSX.Element {
  const { id: raw } = useLocalSearchParams<{ id: string }>();
  const evidenceId = decodeURIComponent(raw ?? "");
  const tenant = useActiveTenant();
  return (
    <DocumentReviewBody
      key={`${tenant}:${evidenceId}`}
      evidenceId={evidenceId}
      tenant={tenant}
    />
  );
}

function DocumentReviewBody({
  evidenceId,
  tenant,
}: {
  evidenceId: string;
  tenant: string;
}): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const client = useQueryClient();
  const book = usePrimaryBook();
  const india = useIndia();
  const seenTaxOf = useRef<string | null>(null);
  /** The draft whose GST will not all be claimed, once the person was told. */
  const [taxOf, setTaxOf] = useState<string | null>(null);

  const object = useQuery({
    queryKey: [
      ...workspaceKeys.tenant(tenant),
      "money-out",
      "evidence",
      evidenceId,
    ],
    queryFn: () => moneyOutReads.getEvidenceObject(evidenceId),
    staleTime: stale.feed,
  });
  const runs = useQuery({
    queryKey: [
      ...workspaceKeys.tenant(tenant),
      "money-out",
      "evidence-runs",
      evidenceId,
    ],
    queryFn: () => moneyOutReads.listExtractionRuns(evidenceId),
    staleTime: stale.feed,
    enabled: !!object.data,
  });
  const entity = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "entity"],
    queryFn: () => moneyOutReads.entityProfile(),
    staleTime: stale.accounts,
  });
  const vendors = useQuery({
    queryKey: [...workspaceKeys.contacts(tenant), "VENDOR"],
    queryFn: ({ signal }) => accountingApi.contacts({ kind: "VENDOR", signal }),
    staleTime: stale.accounts,
  });

  const [draft, setDraft] = useState<ReviewDraft>(EMPTY_DRAFT);
  const [savedAt, setSavedAt] = useState<string>("");
  const [hydrated, setHydrated] = useState(false);
  const [busy, setBusy] = useState<"" | "extract" | "confirm">("");
  const [notice, setNotice] = useState("");
  const [assistWithAi, setAssistWithAi] = useState(false);
  const touched = useRef(new Set<string>());
  const saveTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const saveDraft = useCallback(
    (next: ReviewDraft, stamp = new Date().toISOString()) => {
      return writeDocumentDraft(
        draftKey(evidenceId, tenant),
        JSON.stringify({ draft: next, savedAt: stamp }),
      );
    },
    [evidenceId, tenant],
  );

  // flow.offline — hydrate the on-device draft once.
  useEffect(() => {
    let cancelled = false;
    setHydrated(false);
    setDraft(EMPTY_DRAFT);
    touched.current.clear();
    void readDocumentDraft(draftKey(evidenceId, tenant))
      .then((stored) => {
        if (cancelled) return;
        if (stored) {
          try {
            const parsed = JSON.parse(stored) as {
              draft?: ReviewDraft;
              savedAt?: string;
            };
            if (parsed.draft) {
              setDraft({ ...EMPTY_DRAFT, ...parsed.draft });
              touched.current = new Set(parsed.draft.touched_fields ?? []);
            }
            if (parsed.savedAt) setSavedAt(parsed.savedAt);
          } catch {
            /* corrupt draft — start clean */
          }
        }
        setHydrated(true);
      })
      .catch(() => {
        if (!cancelled) {
          setNotice(
            "Saved draft could not load. Check the original before entering details.",
          );
          setHydrated(true);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [evidenceId, tenant]);

  // flow.offline — debounce-persist every edit; "saved on this device" is the
  // designed copy for the offline draft leg.
  useEffect(() => {
    if (!hydrated || busy === "confirm") return;
    if (saveTimer.current) clearTimeout(saveTimer.current);
    saveTimer.current = setTimeout(() => {
      const stamp = new Date().toISOString();
      void saveDraft(
        { ...draft, touched_fields: Array.from(touched.current) },
        stamp,
      )
        .then(() => setSavedAt(stamp))
        .catch(() =>
          setNotice(
            "This device could not save your draft. Keep this screen open until you finish.",
          ),
        );
    }, 400);
    return () => {
      if (saveTimer.current) clearTimeout(saveTimer.current);
    };
  }, [draft, hydrated, saveDraft, busy]);

  const vendorOptions = useMemo(
    () =>
      (vendors.data?.contacts ?? [])
        .filter((c) => c.party_id)
        .map((c) => ({ partyId: c.party_id!, name: c.name })),
    [vendors.data],
  );
  const latestRun = runs.data?.runs?.[0] ?? null;
  const alreadyRegistered = draft.bill_id ?? "";
  const currency = draft.currency || entity.data?.functional_currency || "";

  const missingRequired = useMemo(() => {
    const missing: string[] = [];
    if (!draft.vendor_party_id) missing.push("vendor");
    if (!draft.vendor_reference.trim()) missing.push("vendor reference");
    if (!draft.vendor_invoice_date.trim()) missing.push("invoice date");
    if (!draft.declared_total.trim()) missing.push("declared total");
    if (!currency) missing.push("currency");
    return missing;
  }, [draft, currency]);

  const extraction = useDocumentExtraction(
    evidenceId,
    tenant,
    !!object.data && runs.isSuccess && hydrated,
    !!latestRun,
  );
  const fields = latestRun?.corrected_fields ?? latestRun?.extracted_fields;

  const set = (patch: Partial<ReviewDraft>) => {
    if (!hydrated || draft.header_id) return;
    Object.keys(patch).forEach((key) => touched.current.add(key));
    setDraft((prev) => ({ ...prev, ...patch }));
  };
  const isStatement = object.data?.document_type === "BANK_STATEMENT";
  const isBill =
    object.data?.document_type === "SUPPLIER_BILL" ||
    object.data?.document_type === "RECEIPT";
  const sourceIdentity = `${tenant}:${evidenceId}`;
  const [statementSource, setStatementSource] = useState<{
    identity: string;
    runId?: string;
  }>();
  const statementRunId =
    statementSource?.identity === sourceIdentity
      ? statementSource.runId
      : undefined;
  const setStatementRunId = useCallback(
    (runId: string | undefined) => {
      setStatementSource({ identity: `${tenant}:${evidenceId}`, runId });
    },
    [tenant, evidenceId],
  );
  const sourceRunId = isStatement ? statementRunId : draft.reviewed_run_id;
  const pinnedRun = useQuery({
    queryKey: [
      ...workspaceKeys.tenant(tenant),
      "money-out",
      "source-run",
      sourceRunId,
    ],
    queryFn: ({ signal }) =>
      moneyOutReads.getExtractionRun(sourceRunId!, { signal }),
    enabled: !!sourceRunId && sourceRunId !== latestRun?.run_id,
    staleTime: Infinity,
  });
  const sourceRun =
    !hydrated || (isStatement && latestRun && !statementRunId)
      ? undefined
      : sourceRunId && sourceRunId !== latestRun?.run_id
        ? pinnedRun.data
        : latestRun;
  const sourceSuggestions = useMemo(
    () =>
      documentSuggestions(
        sourceRun?.corrected_fields ?? sourceRun?.extracted_fields,
      ),
    [sourceRun],
  );
  useEffect(() => {
    if (!hydrated || !sourceRun) return;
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
  }, [hydrated, sourceRun, sourceSuggestions]);
  /** Its own text, read as a bank statement. A bill never adds up as one. */
  const statement = useMemo(() => {
    const text = (sourceRun ?? latestRun)?.extracted_fields as
      | { text?: string }
      | undefined;
    const reading = text?.text ? readStatementText(text.text) : null;
    if (!reading || !object.data?.source_media_object_id) return null;
    return isStatement
      ? reading.payments.length > 0
        ? reading
        : null
      : reading.addsUp && reading.payments.length >= 3
        ? reading
        : null;
  }, [sourceRun, latestRun, isStatement, object.data]);
  const openOriginal = async () => {
    try {
      if (
        !object.data ||
        (isStatement && !!latestRun && !statementRunId) ||
        (sourceRunId && !sourceRun)
      )
        return;
      await shareStoredDocument(
        await documentApi.sourceMedia({
          evidenceId,
          evidenceVersionId:
            sourceRun?.evidence_version_id ??
            (!latestRun ? extraction.job?.evidence_version_id : undefined),
          sourceRefs: sourceRun?.source_refs,
          originalMediaId: object.data.source_media_object_id,
          originalChecksum: object.data.checksum_sha256,
        }),
      );
    } catch (reason) {
      setNotice(getErrorDetail(reason));
    }
  };
  const confirm = async () => {
    if (!hydrated || !book.data || !draft.vendor_party_id || !currency) return;
    if (saveTimer.current) clearTimeout(saveTimer.current);
    setBusy("confirm");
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
    const confirmed = {
      ...draft,
      currency,
      touched_fields: Array.from(touched.current),
    };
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
      await saveDraft(confirmed);
      setDraft(confirmed);
      if (
        !draft.header_id &&
        sourceRun &&
        !sourceRun.review_decision &&
        draft.reviewed_run_id !== sourceRun.run_id
      ) {
        await reviewExtraction(
          sourceRun.run_id,
          "CORRECTED",
          reviewedDocumentFields(
            sourceRun.corrected_fields ?? sourceRun.extracted_fields,
            {
              vendor_party_id: draft.vendor_party_id,
              vendor_reference: draft.vendor_reference,
              vendor_invoice_date: draft.vendor_invoice_date,
              declared_total: draft.declared_total,
              currency: confirmed.currency,
              due_date: draft.due_date,
              memo: draft.memo,
              line_items: (draft.line_items ?? []).map((line) => ({ ...line })),
            },
          ),
          commandIdempotencyKey("document.extraction.review", {
            run: sourceRun.run_id,
            identity,
          }),
        );
        setDraft((prev) => ({ ...prev, reviewed_run_id: sourceRun.run_id }));
      }
      const drafted = draft.header_id
        ? null
        : await draftBillDocument(
            {
              party_id: draft.vendor_party_id,
              book_id: book.data,
              currency: confirmed.currency,
              due_date: draft.due_date || null,
              memo: draft.memo || draft.vendor_reference,
              lines: draft.line_items?.length
                ? draft.line_items
                : [
                    {
                      description:
                        draft.memo || draft.vendor_reference || "Supplier bill",
                      quantity: "1.0000",
                      unit_price: draft.declared_total,
                    },
                  ],
            },
            commandIdempotencyKey("document.bill.draft", identity),
          );
      const headerId =
        draft.header_id ??
        (drafted?.receipt.result as { header_id?: string } | null)?.header_id;
      if (!headerId) throw new Error("Draft returned no header id.");
      const prepared = {
        ...confirmed,
        header_id: headerId,
        reviewed_run_id: draft.reviewed_run_id ?? sourceRun?.run_id,
      };
      setDraft(prepared);
      await saveDraft(prepared);
      // GST that would become cost is shown once before the bill is saved.
      if (india !== false && seenTaxOf.current !== headerId) {
        const look = await hasUnclaimedGst(client, tenant, headerId);
        seenTaxOf.current = headerId;
        if (look) {
          setTaxOf(headerId);
          return;
        }
      }
      const registered = await registerBill(
        {
          header_id: headerId,
          vendor_reference: draft.vendor_reference,
          vendor_invoice_date: draft.vendor_invoice_date,
          evidence_id: evidenceId,
        },
        commandIdempotencyKey("document.bill.register", {
          headerId,
          vendor_reference: draft.vendor_reference,
          vendor_invoice_date: draft.vendor_invoice_date,
          evidenceId,
        }),
      );
      const bill = registered.receipt.result as {
        bill?: { bill_id?: string; duplicate_state?: string };
        duplicate_of_bill_id?: string | null;
        duplicate_conflict?: boolean;
        suspect_of_bill_id?: string | null;
      };
      const billId = bill.bill?.bill_id ?? "";
      if (!billId) {
        setNotice(
          "The bill was registered against an existing record. Check the bills list.",
        );
        router.push("/money/bills" as never);
        return;
      }
      const completed = { ...prepared, bill_id: billId };
      setDraft(completed);
      await saveDraft(completed);
      const flagged =
        bill.duplicate_conflict ||
        bill.suspect_of_bill_id ||
        bill.duplicate_of_bill_id ||
        bill.bill?.duplicate_state === "SUSPECT";
      router.push(
        (flagged
          ? `/money/bills/${billId}/duplicate`
          : `/money/bills/${billId}`) as never,
      );
    } catch (reason) {
      const detail = getErrorDetail(reason);
      setNotice(billRefusalNotice(detail) ?? detail);
    } finally {
      setBusy("");
    }
  };

  if (object.error) {
    return (
      <ScreenShell route="/money/evidence" title="Check extracted details">
        <ErrorState
          title="Couldn't load the document"
          body={queryError(object.error)}
          onRetry={() => void object.refetch()}
        />
      </ScreenShell>
    );
  }

  if (statement && object.data) {
    const media = object.data.source_media_object_id!;
    const name = (object.data as { detail?: { original_filename?: string } })
      .detail?.original_filename;
    return (
      <ScreenShell route="/money/evidence" title="Bank statement">
        {notice ? <Notice tone="danger">{notice}</Notice> : null}
        <EmptyState
          illustration="banking"
          title={`${statement.payments.length} payments found`}
          action={
            <Button
              size="lg"
              onPress={() =>
                router.push(
                  `/banking/import?media=${encodeURIComponent(media)}&name=${encodeURIComponent(name ?? "Statement")}` as never,
                )
              }
            >
              Add them to Banking
            </Button>
          }
        />
        <Button
          variant="secondary"
          icon="document"
          onPress={() => void openOriginal()}
        >
          Open the statement
        </Button>
      </ScreenShell>
    );
  }

  return (
    <ScreenShell route="/money/evidence" title="Check extracted details">
      <NText variant="body" color={colors.textSecondary}>
        {isStatement
          ? "Check statement transactions against the original before importing into Banking."
          : "Check the suggested details against the original. Nothing posts automatically."}
      </NText>
      {savedAt ? (
        <Badge tone="neutral">
          Saved on this device · {shortDate(savedAt)}
        </Badge>
      ) : null}
      {notice || extraction.error ? (
        <Surface tone="secondary" bordered={false} style={{ padding: 12 }}>
          <NText variant="small" color={colors.textPrimary}>
            {notice || extraction.error}
          </NText>
        </Surface>
      ) : null}
      <CardShell
        icon="document"
        title="Document"
        subtitle={object.data?.document_type.replace(/_/g, " ")}
      >
        {object.isLoading ? (
          <RowsSkeleton label="Loading the document" rows={2} />
        ) : null}
        {object.data ? (
          <>
            {[
              ["Received", object.data.received_at?.slice(0, 10) ?? "—"],
              ["Channel", object.data.origin_channel],
              ["Checksum", `${object.data.checksum_sha256.slice(0, 12)}…`],
            ].map(([label, value]) => (
              <Kv key={label} label={label!} value={value} />
            ))}
          </>
        ) : null}
        {object.data?.source_media_object_id ||
        Array.isArray(sourceRun?.source_refs) ||
        (!latestRun && extraction.job?.evidence_version_id) ? (
          <Button
            variant="secondary"
            icon="document"
            onPress={() => void openOriginal()}
            disabled={
              (isStatement && !!latestRun && !statementRunId) ||
              (!!sourceRunId && !sourceRun)
            }
          >
            Open original document
          </Button>
        ) : null}
        {pinnedRun.error ? (
          <Button variant="secondary" onPress={() => void pinnedRun.refetch()}>
            Retry reviewed source
          </Button>
        ) : null}
        <Illustration
          name={isStatement ? "banking" : "documents"}
          width={150}
        />
        {extraction.working ? (
          <NText accessibilityLiveRegion="polite">
            {extraction.job?.state === "LEASED"
              ? "Extracting text and suggestions…"
              : "Waiting for the extraction worker…"}{" "}
            You can return later.
          </NText>
        ) : null}
        <View>
          <Switch
            label="Use configured AI for suggestions"
            checked={assistWithAi}
            disabled={extraction.working}
            onCheckedChange={setAssistWithAi}
          />
          <NText variant="small" color={colors.textSecondary}>
            Extracted document text is sent to your configured AI provider when
            enabled.
          </NText>
        </View>
        <NText variant="caption" color={colors.textSecondary}>
          If your workspace has turned on document automation, a supplier bill
          or receipt is also read by the AI assistant to prepare a draft bill,
          whether or not this is enabled. The draft waits for a person to
          approve it.
        </NText>
        <Button
          variant="secondary"
          icon="ask"
          onPress={() => void extraction.start(assistWithAi, true)}
          loading={extraction.working}
          disabled={extraction.working || !object.data?.source_media_object_id}
          block
        >
          {latestRun ? "Extract again" : "Extract details"}
        </Button>
      </CardShell>
      {sourceRun ? (
        <CardShell
          icon="sparkles"
          title="Extraction"
          subtitle={`${sourceRun.parser_name} ${sourceRun.parser_version} · ${sourceRun.status}`}
        >
          <NText variant="small" color={colors.textSecondary} numberOfLines={6}>
            {(sourceRun.extracted_fields as { text?: string })?.text?.slice(
              0,
              4000,
            ) || "No text extracted."}
          </NText>
          {Array.isArray(sourceRun.warnings)
            ? sourceRun.warnings
                .filter(
                  (warning): warning is string => typeof warning === "string",
                )
                .map((warning, index) => (
                  <NText
                    key={index}
                    variant="small"
                    accessibilityLiveRegion="polite"
                  >
                    {warning}
                  </NText>
                ))
            : null}
          {Array.isArray(sourceRun.source_refs)
            ? sourceRun.source_refs
                .filter(
                  (source) =>
                    source && typeof source === "object" && "field" in source,
                )
                .map((source, index) => {
                  const ref = source as {
                    field?: string;
                    page?: number;
                    quote?: string;
                  };
                  return (
                    <NText key={index} variant="caption">
                      {ref.field?.replace(/_/g, " ")} · page {ref.page}:{" "}
                      {ref.quote}
                    </NText>
                  );
                })
            : null}
        </CardShell>
      ) : null}
      {isStatement ? (
        <StatementReview
          tenant={tenant}
          key={`${tenant}:${evidenceId}`}
          evidenceId={evidenceId}
          runId={latestRun?.run_id}
          fields={fields}
          bookId={book.data ?? null}
          onSourceRunChange={setStatementRunId}
        />
      ) : !isBill ? (
        <CardShell icon="success" title="Document saved">
          <NText>
            The original and extracted content stay available in Documents. This
            document type does not create a supplier bill.
          </NText>
        </CardShell>
      ) : alreadyRegistered ? (
        <CardShell
          icon="copy"
          title="Already registered"
          subtitle="This document produced a bill"
        >
          <Button
            icon="arrow-up-right"
            onPress={() =>
              router.push(`/money/bills/${alreadyRegistered}` as never)
            }
            block
          >
            Open the bill
          </Button>
        </CardShell>
      ) : (
        <CardShell
          icon="search"
          title="Details to check"
          subtitle="Edited fields go back as your review"
        >
          {sourceSuggestions.vendor_name ? (
            <NText variant="small">
              Vendor on source: {sourceSuggestions.vendor_name}. Choose the
              matching contact.
            </NText>
          ) : null}
          <FormField
            label="Vendor"
            hint="Required — vendors from your contacts"
          >
            <FieldPicker
              disabled={!hydrated || !!busy || !!draft.header_id}
              value={draft.vendor_party_id}
              placeholder="Choose a vendor"
              options={vendorOptions.map((v) => ({
                value: v.partyId,
                label: v.name,
              }))}
              onChange={(partyId) => set({ vendor_party_id: partyId })}
            />
            {vendorOptions.length === 0 ? (
              <NText variant="caption" color={colors.textTertiary}>
                No vendors with canonical party ids yet.
              </NText>
            ) : null}
          </FormField>
          <FormField label="Vendor reference" hint="Invoice number as printed">
            <TextField
              editable={hydrated && !busy && !draft.header_id}
              accessibilityLabel="Vendor reference"
              value={draft.vendor_reference}
              placeholder="INV-0001"
              onChangeText={(text) => set({ vendor_reference: text })}
            />
          </FormField>
          <FormField label="Invoice date" hint="Required">
            <DateField
              disabled={!hydrated || !!busy || !!draft.header_id}
              value={draft.vendor_invoice_date}
              placeholder="Pick the invoice date"
              onChange={(iso) => set({ vendor_invoice_date: iso })}
            />
          </FormField>
          <FormField
            label="Currency"
            hint={
              !currency
                ? "Enter the document currency or wait for the workspace currency."
                : undefined
            }
          >
            <TextField
              editable={hydrated && !busy && !draft.header_id}
              value={currency}
              maxLength={3}
              onChangeText={(value) => set({ currency: value.toUpperCase() })}
            />
          </FormField>
          <FormField
            label={`Declared total${currency ? ` (${currency})` : ""}`}
            hint="The total as printed — backend validates the math"
          >
            <TextField
              editable={hydrated && !busy && !draft.header_id}
              accessibilityLabel="Declared total"
              value={draft.declared_total}
              placeholder="0.00"
              keyboardType="decimal-pad"
              onChangeText={(text) => set({ declared_total: text })}
            />
          </FormField>
          <FormField label="Due date" hint="Optional">
            <DateField
              disabled={!hydrated || !!busy || !!draft.header_id}
              value={draft.due_date}
              placeholder="Pick a due date"
              required={false}
              onChange={(iso) => set({ due_date: iso })}
            />
          </FormField>
          <FormField label="Memo">
            <TextField
              editable={hydrated && !busy && !draft.header_id}
              accessibilityLabel="Memo"
              value={draft.memo}
              placeholder="What is this bill for?"
              onChangeText={(text) => set({ memo: text })}
            />
          </FormField>
          {draft.line_items?.length ? (
            <CardShell icon="tasks" title="Suggested line items">
              {draft.line_items.map((line, index) => (
                <CardShell key={index} title={`Line ${index + 1}`}>
                  {(["description", "quantity", "unit_price"] as const).map(
                    (field) => (
                      <FormField key={field} label={field.replace(/_/g, " ")}>
                        <TextField
                          editable={hydrated && !busy && !draft.header_id}
                          accessibilityLabel={`Line ${index + 1} ${field}`}
                          value={line[field]}
                          keyboardType={
                            field === "description" ? "default" : "decimal-pad"
                          }
                          onChangeText={(value) =>
                            set({
                              line_items: draft.line_items.map((item, i) =>
                                i === index
                                  ? { ...item, [field]: value }
                                  : item,
                              ),
                            })
                          }
                        />
                      </FormField>
                    ),
                  )}
                </CardShell>
              ))}
              <Button
                variant="secondary"
                onPress={() => set({ line_items: [] })}
              >
                Use a single line for the total
              </Button>
            </CardShell>
          ) : null}
          {!billLinesMatchTotal(draft.line_items ?? [], draft.declared_total) &&
          draft.declared_total ? (
            <NText accessibilityRole="alert">
              Check the line items: their exact total must equal the declared
              total.
            </NText>
          ) : null}
          {missingRequired.length > 0 ? (
            <NText variant="caption" color={colors.warningDefault}>
              Still needed to register: {missingRequired.join(", ")}.
            </NText>
          ) : null}
          {taxOf ? <BillTax headerId={taxOf} /> : null}
          <Button
            onPress={() => void confirm()}
            loading={busy === "confirm"}
            disabled={
              missingRequired.length > 0 ||
              !book.data ||
              !hydrated ||
              !billLinesMatchTotal(draft.line_items ?? [], draft.declared_total)
            }
            block
          >
            {draft.header_id
              ? "Finish bill registration"
              : "Confirm and register the bill"}
          </Button>
          <NText variant="caption" color={colors.textTertiary}>
            Recording is not sending — the bill registers as a draft you still
            review.
          </NText>
        </CardShell>
      )}
    </ScreenShell>
  );
}
