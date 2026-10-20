import React, { useState } from "react";
import { useRouter } from "expo-router";

import {
  Button,
  CardShell,
  FormField,
  NText,
  Illustration,
  NSwitch,
  Segmented,
  Surface,
  useTheme,
} from "@finops/ui-native";

import { documentApi } from "@finops/api-client";
import { pickDocument, uploadDocument } from "../../lib/documents";
import { usePrimaryBook } from "../../lib/finance";
import { registerEvidence, submissionKey } from "../../lib/money-out";
import { ScreenShell } from "../../components/shell";

const DOCUMENT_TYPES = [
  { value: "SUPPLIER_BILL", label: "Supplier bill" },
  { value: "RECEIPT", label: "Receipt" },
  { value: "BANK_STATEMENT", label: "Bank statement" },
  { value: "OTHER", label: "Other" },
];

/** screen.upload — "Add a document". Picks a file, uploads it to the media
 * vault, then records the evidence object — recording is not sending. */
export function UploadScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const book = usePrimaryBook();
  const [documentType, setDocumentType] = useState<string>(
    DOCUMENT_TYPES[0].value,
  );
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState("");
  const [pickedName, setPickedName] = useState("");
  const [assistWithAi, setAssistWithAi] = useState(false);
  const [stage, setStage] = useState("");

  const upload = async () => {
    if (busy) return;
    const picked = await pickDocument();
    if (!picked) return;
    setPickedName(picked.name);
    setBusy(true);
    setNotice("");
    try {
      setStage("Uploading the original…");
      const media = await uploadDocument(picked);
      setStage("Saving to your workspace…");
      const registered = await registerEvidence(
        {
          document_type: documentType,
          source_media_object_id: media.id,
          source_bucket: media.bucket,
          source_object_key: media.object_key,
          checksum_sha256: media.checksum_sha256,
          size_bytes: media.size_bytes,
          book_id: book.data ?? null,
          detail: { original_filename: media.original_filename ?? picked.name },
        },
        submissionKey("evidence.register", {
          media: media.id,
          checksum: media.checksum_sha256,
        }),
      );
      const result = registered.receipt.result as { evidence_id?: string };
      const evidenceId = result.evidence_id ?? "";
      if (!evidenceId) throw new Error("Evidence recorded without an id");
      setStage("Preparing extraction…");
      await documentApi.start(evidenceId, assistWithAi).catch(() => undefined);
      router.push(`/money/documents/${evidenceId}` as never);
    } catch (reason) {
      setNotice(reason instanceof Error ? reason.message : "Upload failed.");
    } finally {
      setBusy(false);
    }
  };

  return (
    <ScreenShell title="Add a document">
      <NText variant="body" color={colors.textSecondary}>
        Add a bill, receipt, or statement. We’ll extract the details for you to
        check.
      </NText>
      {notice ? (
        <Surface tone="secondary" bordered={false} style={{ padding: 12 }}>
          <NText variant="small" color={colors.textPrimary}>
            {notice}
          </NText>
        </Surface>
      ) : null}
      <CardShell
        title="Document"
        subtitle={pickedName || "Choose a PDF, image, or statement"}
      >
        <Illustration name="documents" width={180} />
        <FormField label="What is it?">
          <Segmented
            options={DOCUMENT_TYPES.map((type) => ({
              value: type.value,
              label: type.label,
            }))}
            value={documentType}
            onChange={setDocumentType}
          />
        </FormField>
        <FormField
          label="Use configured AI for suggestions"
          hint="When enabled, extracted document text is sent to your workspace’s AI provider. You check every suggestion."
        >
          <NSwitch
            value={assistWithAi}
            onValueChange={(value) => {
              if (!busy) setAssistWithAi(value);
            }}
          />
        </FormField>
        {busy ? <NText accessibilityLiveRegion="polite">{stage}</NText> : null}
        <Button
          icon="upload"
          onPress={() => void upload()}
          loading={busy}
          disabled={busy}
          block
        >
          {pickedName ? "Pick again & upload" : "Pick a file"}
        </Button>
      </CardShell>
      <CardShell
        title="Recording to"
        subtitle={`Book ${book.data ? `${book.data.slice(0, 8)}…` : "unassigned"} — evidence stays immutable once recorded.`}
      >
        <NText variant="caption" color={colors.textTertiary}>
          The document lands in the vault first; you check the details before
          anything registers as a bill.
        </NText>
      </CardShell>
    </ScreenShell>
  );
}
