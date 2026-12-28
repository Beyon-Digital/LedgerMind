import React, { useRef, useState } from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";

import {
  Button,
  CardShell,
  FormField,
  NText,
  Illustration,
  Segmented,
  Step,
  Surface,
  useTheme,
  Switch,
} from "@finops/ui-native";

import {
  commandIdempotencyKey,
  documentApi,
  type MediaObject,
} from "@finops/api-client";
import { uploadDocument, type PickedDocument } from "../../lib/documents";
import { DocumentSources } from "../../components/document-source";
import { usePrimaryBook } from "../../lib/finance";
import { registerEvidence } from "../../lib/money-out";
import { handStatement } from "../../lib/statement-file";
import { ScreenShell } from "../../components/shell";
import { documentTypeIcon } from "../../lib/row-icons";

const DOCUMENT_TYPES = [
  { value: "SUPPLIER_BILL", label: "Supplier bill" },
  { value: "RECEIPT", label: "Receipt" },
  { value: "BANK_STATEMENT", label: "Bank statement" },
  { value: "OTHER", label: "Other" },
];

/** The three things that happen after a file is picked, in order. The label a
 * step carries is also what `stage` holds while that step runs. */
const STAGES = [
  "Uploading the original…",
  "Saving to your workspace…",
  "Reading it…",
];

/** screen.upload — "Add a document". Takes a photo, or picks one from the
 * photo library or a file, uploads it to the media vault, then records the
 * evidence object — recording is not sending. */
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
  const inFlight = useRef(false);
  const pending = useRef<{
    picked: PickedDocument;
    media?: MediaObject;
    bookId: string | null;
    documentType: string;
  } | null>(null);

  /** Saves the document just chosen, or retries the one that did not save. */
  const upload = async (chosen?: PickedDocument) => {
    if (inFlight.current) return;
    const picked = pending.current?.picked ?? chosen;
    if (!picked) return;
    // A statement is payments to add, not a document to check.
    if (!pending.current && documentType === "BANK_STATEMENT") {
      handStatement(picked);
      router.push("/banking/import" as never);
      return;
    }
    inFlight.current = true;
    setBusy(true);
    setNotice("");
    try {
      pending.current ??= { picked, bookId: book.data ?? null, documentType };
      setPickedName(picked.name);
      setStage("Uploading the original…");
      const media = pending.current.media ?? (await uploadDocument(picked));
      pending.current.media = media;
      setStage("Saving to your workspace…");
      const registered = await registerEvidence(
        {
          document_type: pending.current.documentType,
          source_media_object_id: media.id,
          source_bucket: media.bucket,
          source_object_key: media.object_key,
          checksum_sha256: media.checksum_sha256,
          size_bytes: media.size_bytes,
          book_id: pending.current.bookId,
          detail: { original_filename: media.original_filename ?? picked.name },
        },
        commandIdempotencyKey("document.evidence.register", {
          media: media.id,
          checksum: media.checksum_sha256,
        }),
      );
      const result = registered.receipt.result as { evidence_id?: string };
      const evidenceId = result.evidence_id ?? "";
      if (!evidenceId) throw new Error("Evidence recorded without an id");
      setStage("Reading it…");
      await documentApi.start(evidenceId, assistWithAi).catch(() => undefined);
      router.push(`/money/documents/${evidenceId}` as never);
    } catch (reason) {
      setNotice(reason instanceof Error ? reason.message : "Upload failed.");
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  return (
    <ScreenShell route="/money/evidence" title="Add a document">
      {notice ? (
        <Surface tone="secondary" bordered={false} style={{ padding: 12 }}>
          <NText variant="small" color={colors.textPrimary}>
            {notice}
          </NText>
        </Surface>
      ) : null}
      <CardShell
        icon="upload"
        title="Document"
        subtitle={pickedName || undefined}
      >
        <Illustration name="documents" width={180} />
        <FormField label="What is it?">
          <Segmented
            options={DOCUMENT_TYPES.map((type) => ({
              value: type.value,
              label: type.label,
              icon: documentTypeIcon(type.value),
            }))}
            value={documentType}
            onChange={(value) => {
              if (!busy && !pending.current) setDocumentType(value);
            }}
          />
        </FormField>
        {documentType === "BANK_STATEMENT" ? null : (
          <View style={{ gap: 4 }}>
            <Switch
              label="Fill in the details with AI"
              checked={assistWithAi}
              disabled={busy}
              onCheckedChange={setAssistWithAi}
            />
            <NText variant="small" color={colors.textSecondary}>
              Sends the document’s text to your AI provider. If document
              automation is on, bills and receipts are read by AI either way.
            </NText>
          </View>
        )}
        {busy ? (
          <View accessibilityLiveRegion="polite">
            {STAGES.map((label, i) => {
              const at = Math.max(0, STAGES.indexOf(stage));
              return (
                <Step
                  key={label}
                  index={i + 1}
                  title={label.replace("…", "")}
                  state={i < at ? "done" : i === at ? "current" : "todo"}
                />
              );
            })}
          </View>
        ) : null}
        {busy ? null : (
          <View style={{ gap: 10, marginTop: 14 }}>
            {pending.current ? (
              <>
                <Button icon="upload" onPress={() => void upload()} block>
                  Retry saving this document
                </Button>
                <Button
                  variant="secondary"
                  block
                  onPress={() => {
                    pending.current = null;
                    setPickedName("");
                    setNotice("");
                  }}
                >
                  Choose a different file
                </Button>
              </>
            ) : (
              <DocumentSources onPicked={(document) => void upload(document)} />
            )}
          </View>
        )}
      </CardShell>
    </ScreenShell>
  );
}
