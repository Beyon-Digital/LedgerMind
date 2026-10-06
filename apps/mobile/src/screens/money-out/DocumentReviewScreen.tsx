import React, { useEffect, useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useLocalSearchParams, useRouter } from "expo-router";
import AsyncStorage from "@react-native-async-storage/async-storage";

import {
  Badge,
  Button,
  CardShell,
  ErrorState,
  FormField,
  ListRow,
  NText,
  Surface,
  TextField,
  useTheme,
} from "@finops/ui-native";

import { accountingApi } from "../../lib/api";
import { usePrimaryBook } from "../../lib/finance";
import {
  draftBillDocument,
  extractMediaText,
  getErrorDetail,
  moneyOutReads,
  recordExtraction,
  registerBill,
  reviewExtraction,
  submissionKey,
} from "../../lib/money-out";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";

interface ReviewDraft {
  vendor_party_id: string;
  vendor_reference: string;
  vendor_invoice_date: string;
  declared_total: string;
  due_date: string;
  memo: string;
  bill_id?: string;
}

const EMPTY_DRAFT: ReviewDraft = {
  vendor_party_id: "",
  vendor_reference: "",
  vendor_invoice_date: "",
  declared_total: "",
  due_date: "",
  memo: "",
};

function today(): string {
  return new Date().toISOString().slice(0, 10);
}

const draftKey = (evidenceId: string) =>
  `lm.money-out.doc-review.${evidenceId}`;

/** screen.document-review — "Check extracted details" + flow.offline's
 * local-draft leg. The draft persists to AsyncStorage on every keystroke —
 * "saved on this device" stays honest because nothing reaches the ledger
 * until Confirm runs the command chain. */
export function DocumentReviewScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const { id: raw } = useLocalSearchParams<{ id: string }>();
  const evidenceId = decodeURIComponent(raw ?? "");
  const tenant = useActiveTenant();
  const queryClient = useQueryClient();
  const book = usePrimaryBook();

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
  const versions = useQuery({
    queryKey: [
      ...workspaceKeys.tenant(tenant),
      "money-out",
      "evidence-versions",
      evidenceId,
    ],
    queryFn: () => moneyOutReads.listEvidenceVersions(evidenceId),
    staleTime: stale.feed,
    enabled: !!object.data,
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
  const saveTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  // flow.offline — hydrate the on-device draft once.
  useEffect(() => {
    let cancelled = false;
    void AsyncStorage.getItem(draftKey(evidenceId)).then((stored) => {
      if (cancelled) return;
      if (stored) {
        try {
          const parsed = JSON.parse(stored) as {
            draft?: ReviewDraft;
            savedAt?: string;
          };
          if (parsed.draft) setDraft({ ...EMPTY_DRAFT, ...parsed.draft });
          if (parsed.savedAt) setSavedAt(parsed.savedAt);
        } catch {
          /* corrupt draft — start clean */
        }
      }
      setHydrated(true);
    });
    return () => {
      cancelled = true;
    };
  }, [evidenceId]);

  // flow.offline — debounce-persist every edit; "saved on this device" is the
  // designed copy for the offline draft leg.
  useEffect(() => {
    if (!hydrated) return;
    if (saveTimer.current) clearTimeout(saveTimer.current);
    saveTimer.current = setTimeout(() => {
      const stamp = new Date().toISOString();
      void AsyncStorage.setItem(
        draftKey(evidenceId),
        JSON.stringify({ draft, savedAt: stamp }),
      );
      setSavedAt(stamp);
    }, 400);
    return () => {
      if (saveTimer.current) clearTimeout(saveTimer.current);
    };
  }, [draft, hydrated, evidenceId]);

  const vendorOptions = useMemo(
    () =>
      (vendors.data?.contacts ?? [])
        .filter((c) => c.party_id)
        .map((c) => ({ partyId: c.party_id!, name: c.name })),
    [vendors.data],
  );
  const selectedVendorName =
    vendorOptions.find((v) => v.partyId === draft.vendor_party_id)?.name ?? "";
  const [vendorPickerOpen, setVendorPickerOpen] = useState(false);

  const latestRun = runs.data?.runs?.[0] ?? null;
  const alreadyRegistered = draft.bill_id ?? "";

  const refreshEvidence = async () => {
    await queryClient.invalidateQueries({
      queryKey: [
        ...workspaceKeys.tenant(tenant),
        "money-out",
        "evidence",
        evidenceId,
      ],
    });
    await queryClient.invalidateQueries({
      queryKey: [
        ...workspaceKeys.tenant(tenant),
        "money-out",
        "evidence-runs",
        evidenceId,
      ],
    });
    await runs.refetch();
  };

  const extractNow = async () => {
    const mediaId = object.data?.source_media_object_id;
    if (!mediaId) {
      setNotice(
        "This document has no media object attached — extraction can't run.",
      );
      return;
    }
    setBusy("extract");
    setNotice("");
    try {
      const extracted = await extractMediaText(mediaId);
      const version = versions.data?.versions?.[0];
      if (!version) throw new Error("No evidence version to record against");
      await recordExtraction(
        {
          evidence_version_id: version.version_id,
          parser_name: extracted.engine || "ocrs",
          parser_version: "1",
          status: extracted.text.trim() ? "COMPLETED" : "PARTIAL",
          extracted_fields: { text: extracted.text },
          warnings: extracted.cached ? ["result served from cache"] : [],
        },
        submissionKey("extraction.record", { version: version.version_id }),
      );
      await refreshEvidence();
    } catch (reason) {
      const detail = getErrorDetail(reason);
      setNotice(
        /OCR_MODELS_UNAVAILABLE|not an image|UNSUPPORTED|Failed to fetch|not_found|NetworkError|Load failed/i.test(
          detail,
        )
          ? "Extraction isn't available for this file — enter the bill details by hand."
          : detail,
      );
    } finally {
      setBusy("");
    }
  };

  const confirm = async () => {
    if (!book.data || !draft.vendor_party_id) return;
    setBusy("confirm");
    setNotice("");
    try {
      if (latestRun && !latestRun.review_decision) {
        await reviewExtraction(
          latestRun.run_id,
          "CORRECTED",
          {
            vendor_reference: draft.vendor_reference,
            vendor_invoice_date: draft.vendor_invoice_date,
            declared_total: draft.declared_total,
            memo: draft.memo,
          },
          submissionKey("extraction.review", { run: latestRun.run_id }),
        );
      }
      const currency = entity.data?.functional_currency ?? "INR";
      const drafted = await draftBillDocument(
        {
          party_id: draft.vendor_party_id,
          book_id: book.data,
          currency,
          due_date: draft.due_date || null,
          memo: draft.memo || draft.vendor_reference,
          lines: [
            {
              description:
                draft.memo || draft.vendor_reference || "Supplier bill",
              quantity: "1.0000",
              unit_price: draft.declared_total,
            },
          ],
        },
        submissionKey("commercial.document.draft", {
          evidenceId,
          ref: draft.vendor_reference,
        }),
      );
      const header = drafted.receipt.result as { header_id?: string };
      const registered = await registerBill(
        {
          header_id: header.header_id ?? "",
          vendor_reference: draft.vendor_reference,
          vendor_invoice_date: draft.vendor_invoice_date,
          evidence_id: evidenceId,
        },
        submissionKey("payables.bill.register", {
          evidenceId,
          ref: draft.vendor_reference,
        }),
      );
      const bill = registered.receipt.result as {
        bill?: { bill_id?: string; duplicate_state?: string };
        duplicate_of_bill_id?: string | null;
        duplicate_conflict?: boolean;
        suspect_of_bill_id?: string | null;
      };
      const billId = bill.bill?.bill_id ?? "";
      setDraft((prev) => ({ ...prev, bill_id: billId }));
      const flagged =
        bill.duplicate_conflict ||
        bill.suspect_of_bill_id ||
        bill.duplicate_of_bill_id;
      router.push(
        (flagged
          ? `/money/bills/${billId}/duplicate`
          : `/money/bills/${billId}`) as never,
      );
    } catch (reason) {
      setNotice(getErrorDetail(reason));
    } finally {
      setBusy("");
    }
  };

  if (object.error) {
    return (
      <ScreenShell title="Check extracted details">
        <ErrorState
          title="Couldn't load the document"
          body={queryError(object.error)}
          onRetry={() => void object.refetch()}
        />
      </ScreenShell>
    );
  }

  return (
    <ScreenShell title="Check extracted details">
      <NText variant="body" color={colors.textSecondary}>
        Check what the document says — nothing registers until you confirm.
      </NText>
      {savedAt ? (
        <Badge tone="neutral">
          Saved on this device · {shortDate(savedAt)}
        </Badge>
      ) : null}
      {notice ? (
        <Surface tone="secondary" bordered={false} style={{ padding: 12 }}>
          <NText variant="small" color={colors.textPrimary}>
            {notice}
          </NText>
        </Surface>
      ) : null}
      <CardShell
        title="Document"
        subtitle={
          object.data
            ? object.data.document_type.replace(/_/g, " ")
            : "Loading…"
        }
      >
        {object.data ? (
          <>
            {[
              ["Received", object.data.received_at?.slice(0, 10) ?? "—"],
              ["Channel", object.data.origin_channel],
              ["Checksum", `${object.data.checksum_sha256.slice(0, 12)}…`],
            ].map(([label, value]) => (
              <ListRow key={label} title={label} subtitle={value} />
            ))}
          </>
        ) : null}
        <Button
          variant="secondary"
          icon="sparkles"
          onPress={() => void extractNow()}
          loading={busy === "extract"}
          block
        >
          {latestRun ? "Re-run extraction" : "Extract details"}
        </Button>
      </CardShell>
      {latestRun ? (
        <CardShell
          title="Extraction"
          subtitle={`${latestRun.parser_name} ${latestRun.parser_version} · ${latestRun.status}`}
        >
          <NText variant="small" color={colors.textSecondary} numberOfLines={6}>
            {(latestRun.extracted_fields as { text?: string })?.text?.slice(
              0,
              400,
            ) || "No text extracted."}
          </NText>
        </CardShell>
      ) : null}
      {alreadyRegistered ? (
        <CardShell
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
          title="Details to check"
          subtitle="Edited fields go back as your review"
        >
          <FormField label="Vendor" hint="Vendors from your contacts">
            {vendorPickerOpen ? (
              <Surface tone="secondary" bordered={false} style={{ padding: 4 }}>
                {vendorOptions.length === 0 ? (
                  <NText variant="small" color={colors.textTertiary}>
                    No vendors with canonical party ids yet.
                  </NText>
                ) : (
                  vendorOptions.map((vendor) => (
                    <ListRow
                      key={vendor.partyId}
                      title={vendor.name}
                      onPress={() => {
                        setDraft((prev) => ({
                          ...prev,
                          vendor_party_id: vendor.partyId,
                        }));
                        setVendorPickerOpen(false);
                      }}
                    />
                  ))
                )}
              </Surface>
            ) : (
              <Button
                variant="secondary"
                onPress={() => setVendorPickerOpen(true)}
                block
              >
                {selectedVendorName || "Choose a vendor"}
              </Button>
            )}
          </FormField>
          <FormField label="Vendor reference" hint="Invoice number as printed">
            <TextField
              value={draft.vendor_reference}
              placeholder="INV-0001"
              onChangeText={(text) =>
                setDraft((prev) => ({ ...prev, vendor_reference: text }))
              }
            />
          </FormField>
          <FormField label="Invoice date" hint="YYYY-MM-DD">
            <TextField
              value={draft.vendor_invoice_date}
              placeholder={today()}
              onChangeText={(text) =>
                setDraft((prev) => ({ ...prev, vendor_invoice_date: text }))
              }
            />
          </FormField>
          <FormField
            label={`Declared total (${entity.data?.functional_currency ?? "INR"})`}
            hint="The total as printed — backend validates the math"
          >
            <TextField
              value={draft.declared_total}
              placeholder="0.00"
              keyboardType="decimal-pad"
              onChangeText={(text) =>
                setDraft((prev) => ({ ...prev, declared_total: text }))
              }
            />
          </FormField>
          <FormField label="Due date" hint="Optional — YYYY-MM-DD">
            <TextField
              value={draft.due_date}
              placeholder="—"
              onChangeText={(text) =>
                setDraft((prev) => ({ ...prev, due_date: text }))
              }
            />
          </FormField>
          <FormField label="Memo">
            <TextField
              value={draft.memo}
              placeholder="What is this bill for?"
              onChangeText={(text) =>
                setDraft((prev) => ({ ...prev, memo: text }))
              }
            />
          </FormField>
          <Button
            onPress={() => void confirm()}
            loading={busy === "confirm"}
            disabled={
              !draft.vendor_party_id ||
              !draft.vendor_reference.trim() ||
              !draft.vendor_invoice_date.trim() ||
              !draft.declared_total.trim() ||
              !book.data
            }
            block
          >
            Confirm and register the bill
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
