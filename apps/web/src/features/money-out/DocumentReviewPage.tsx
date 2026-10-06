import { useEffect, useMemo, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";

import {
  Badge,
  Button,
  CardShell,
  EmptyState,
  ErrorState,
  FormField,
  PageHeader,
  Select,
  Surface,
  Text,
  TextField,
} from "@finops/ui";
import { accountingApi } from "../../lib/accounting-api";
import { usePrimaryBook } from "../../lib/finance";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  draftBillDocument,
  extractMediaText,
  getErrorDetail,
  moneyOutReads,
  recordExtraction,
  registerBill,
  reviewExtraction,
  submissionKey,
  type ExtractionRun,
} from "./api";

/** flow.offline — the document-review draft persists on this device only.
 * A draft is never a posting; the copy says exactly that. */
interface ReviewDraft {
  vendor_party_id: string;
  vendor_reference: string;
  vendor_invoice_date: string;
  declared_total: string;
  due_date: string;
  memo: string;
  bill_id?: string;
}

const draftKey = (evidenceId: string) => `lm.money-out.doc-review.${evidenceId}`;

function loadDraft(evidenceId: string): ReviewDraft | null {
  try {
    const raw = window.localStorage.getItem(draftKey(evidenceId));
    return raw ? (JSON.parse(raw) as ReviewDraft) : null;
  } catch {
    return null;
  }
}

function today(): string {
  return new Date().toISOString().slice(0, 10);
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
          The run recorded no readable fields — enter the bill details below.
        </Text>
      ) : null}
    </div>
  );
}

/** screen.document-review — "Check extracted details" (decision layout).
 * Desktop: evidence beside review. Phone: single column, sticky primary.
 * Confirmed details land as a commercial bill DRAFT + a payables bill
 * registration — never a posting. */
export function DocumentReviewPage({ evidenceId }: { evidenceId: string }): React.JSX.Element {
  const tenant = useActiveTenant();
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
  const reviewDone = latestRun?.review_decision != null;

  const [draft, setDraft] = useState<ReviewDraft>(
    () =>
      loadDraft(evidenceId) ?? {
        vendor_party_id: "",
        vendor_reference: "",
        vendor_invoice_date: today(),
        declared_total: "",
        due_date: "",
        memo: "",
      },
  );
  const [savedAt, setSavedAt] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [extracting, setExtracting] = useState(false);
  const [notice, setNotice] = useState("");
  const dirty = useRef(false);

  // flow.offline — persist the form on this device; "saved on this device".
  useEffect(() => {
    if (!dirty.current) return;
    const timer = setTimeout(() => {
      try {
        window.localStorage.setItem(draftKey(evidenceId), JSON.stringify(draft));
        setSavedAt(new Date().toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" }));
      } catch {
        /* storage unavailable — the screen still works, the draft doesn't persist */
      }
    }, 400);
    return () => clearTimeout(timer);
  }, [draft, evidenceId]);

  const set = (patch: Partial<ReviewDraft>) => {
    dirty.current = true;
    setDraft((d) => ({ ...d, ...patch }));
  };

  const extractNow = async () => {
    const object_ = object.data;
    if (!object_?.source_media_object_id) return;
    setExtracting(true);
    setNotice("");
    try {
      const media = await extractMediaText(object_.source_media_object_id);
      const versionId = (await moneyOutReads.listEvidenceVersions(evidenceId)).versions[0]
        ?.version_id;
      if (!versionId) {
        setNotice("No evidence version to attach the extraction to.");
        return;
      }
      await recordExtraction(
        {
          evidence_version_id: versionId,
          parser_name: media.engine,
          parser_version: "1",
          status: media.text.trim() ? "COMPLETED" : "PARTIAL",
          extracted_fields: { text: media.text },
          source_refs: { media_object_id: object_.source_media_object_id },
        },
        submissionKey("extraction.record", { evidenceId, text: media.text.slice(0, 64) }),
      );
      await runs.refetch();
    } catch (reason) {
      const detail = getErrorDetail(reason);
      setNotice(
        /OCR_MODELS_UNAVAILABLE|not an image|UNSUPPORTED|Failed to fetch|not_found|NetworkError|Load failed/i.test(
          detail,
        )
          ? "Extraction isn't available for this file — enter the bill details by hand."
          : queryError(reason),
      );
    } finally {
      setExtracting(false);
    }
  };

  const missingBook = !book.isLoading && !book.data;
  const canSubmit = useMemo(
    () =>
      !!draft.vendor_party_id &&
      !!draft.vendor_reference.trim() &&
      !!draft.vendor_invoice_date &&
      !!draft.declared_total.trim() &&
      !!book.data &&
      !busy,
    [draft, book.data, busy],
  );

  const confirm = async () => {
    if (!book.data) return;
    setBusy(true);
    setNotice("");
    try {
      // The single-shot human review — corrected fields echo what the user
      // confirmed so the extraction stays honest next to its source.
      if (latestRun && !reviewDone) {
        await reviewExtraction(
          latestRun.run_id,
          "CORRECTED",
          {
            vendor_reference: draft.vendor_reference,
            vendor_invoice_date: draft.vendor_invoice_date,
            declared_total: draft.declared_total,
            currency: profile.data?.functional_currency ?? "INR",
          },
          submissionKey("extraction.review", { run: latestRun.run_id, draft }),
        );
      }
      const doc = await draftBillDocument(
        {
          party_id: draft.vendor_party_id,
          book_id: book.data,
          currency: profile.data?.functional_currency ?? "INR",
          due_date: draft.due_date || null,
          memo: draft.memo || `Vendor bill ${draft.vendor_reference}`,
          lines: [
            {
              description: draft.memo || `Vendor bill ${draft.vendor_reference}`,
              quantity: "1",
              unit_price: draft.declared_total,
            },
          ],
        },
        submissionKey("commercial.document.draft", { evidenceId, draft }),
      );
      const headerId = (doc.receipt.result as { header_id?: string } | null)?.header_id;
      if (!headerId) throw new Error("Draft returned no header id.");
      const registration = await registerBill(
        {
          header_id: headerId,
          vendor_reference: draft.vendor_reference,
          vendor_invoice_date: draft.vendor_invoice_date,
          evidence_id: evidenceId,
        },
        submissionKey("payables.bill.register", { headerId, draft }),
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
        draftKey(evidenceId),
        JSON.stringify({ ...draft, bill_id: billId }),
      );
      const suspect =
        payload?.duplicate_conflict ||
        payload?.suspect_of_bill_id ||
        payload?.bill?.duplicate_state === "SUSPECT";
      navigate(suspect ? `/app/money/bills/${billId}/duplicate` : `/app/money/bills/${billId}`);
    } catch (reason) {
      setNotice(queryError(reason));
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
        subtitle="Confirm what the vendor actually billed — the bill registers as a draft, never posted."
        actions={
          savedAt ? <Badge tone="neutral">{`Saved on this device · ${savedAt}`}</Badge> : undefined
        }
      />
      {notice ? (
        <Surface tone="secondary" radius="md" style={{ padding: 12 }} role="alert">
          <Text variant="small" color="primary">
            {notice}
          </Text>
        </Surface>
      ) : null}
      {alreadyRegistered ? (
        <CardShell title="Already registered" subtitle="This document produced a bill">
          <Button
            icon="arrow-up-right"
            onClick={() => navigate(`/app/money/bills/${alreadyRegistered}`)}
          >
            Open the bill
          </Button>
        </CardShell>
      ) : (
        <div className="lm-grid-2">
          <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
            <CardShell title="Document" subtitle={object.isLoading ? "Loading…" : undefined}>
              {object.data ? (
                <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
                  {[
                    ["Type", object.data.document_type.replace(/_/g, " ")],
                    ["Received", object.data.received_at?.slice(0, 10) ?? "—"],
                    ["Channel", object.data.origin_channel],
                    ["Checksum", `${object.data.checksum_sha256.slice(0, 12)}…`],
                  ].map(([label, value]) => (
                    <div key={label} style={{ display: "flex", justifyContent: "space-between" }}>
                      <Text variant="small" color="tertiary">
                        {label}
                      </Text>
                      <Text variant="smallMedium" color="primary">
                        {value}
                      </Text>
                    </div>
                  ))}
                </div>
              ) : null}
            </CardShell>
            <CardShell
              title="Extracted fields"
              subtitle={
                latestRun
                  ? `${latestRun.parser_name} · ${latestRun.status.toLowerCase()}${reviewDone ? " · reviewed" : ""}`
                  : "No extraction run recorded yet"
              }
            >
              {latestRun ? (
                <ExtractedFields run={latestRun} />
              ) : (
                <EmptyState
                  icon="file"
                  title="Nothing extracted yet"
                  body="Run on-device OCR to pull text from the file, or enter the bill details directly."
                />
              )}
              <Button
                variant="secondary"
                icon="sparkles"
                onClick={() => void extractNow()}
                loading={extracting}
                disabled={!object.data?.source_media_object_id}
              >
                {latestRun ? "Re-run extraction" : "Extract text on this device"}
              </Button>
            </CardShell>
          </div>
          <CardShell title="Bill details" subtitle="Fields needing confirmation">
            <div className="lm-form">
              <FormField label="Vendor" required>
                <Select
                  value={draft.vendor_party_id}
                  onChange={(event) => set({ vendor_party_id: event.target.value })}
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
              <div className="lm-form-grid">
                <FormField label="Vendor reference" required>
                  <TextField
                    value={draft.vendor_reference}
                    placeholder="e.g. PPS-208"
                    onChange={(event) => set({ vendor_reference: event.target.value })}
                  />
                </FormField>
                <FormField label="Invoice date" required>
                  <TextField
                    type="date"
                    value={draft.vendor_invoice_date}
                    onChange={(event) => set({ vendor_invoice_date: event.target.value })}
                  />
                </FormField>
                <FormField
                  label="Declared total"
                  hint={`${profile.data?.functional_currency ?? "INR"} — exact money, four decimals`}
                  required
                >
                  <TextField
                    value={draft.declared_total}
                    placeholder="0.0000"
                    inputMode="decimal"
                    onChange={(event) => set({ declared_total: event.target.value })}
                  />
                </FormField>
                <FormField label="Due date">
                  <TextField
                    type="date"
                    value={draft.due_date}
                    onChange={(event) => set({ due_date: event.target.value })}
                  />
                </FormField>
              </div>
              <FormField label="Memo">
                <TextField
                  value={draft.memo}
                  placeholder="What this bill is for"
                  onChange={(event) => set({ memo: event.target.value })}
                />
              </FormField>
              {missingBook ? (
                <ErrorState
                  title="No active book"
                  body="This workspace has no primary book yet — the bill can't be drafted until one exists."
                />
              ) : null}
              <div className="lm-sticky-cta">
                <Button onClick={() => void confirm()} loading={busy} disabled={!canSubmit}>
                  Confirm details
                </Button>
                <Text variant="caption" color="tertiary">
                  Registers the bill as a draft — approval and posting stay separate.
                </Text>
              </div>
            </div>
          </CardShell>
        </div>
      )}
    </div>
  );
}
