import { useRef, useState } from "react";
import { Upload } from "@finops/ui/icons";

import { Button, Checkbox, PageHeader, Surface, Text } from "@finops/ui";
import { ChoiceTiles, FilePicker } from "@finops/ui/primitives";
import { commandIdempotencyKey, documentApi, type MediaObject } from "@finops/api-client";
import { accountingApi } from "../../lib/accounting-api";
import { usePrimaryBook } from "../../lib/finance";
import { navigate } from "../../lib/router";
import { queryError } from "../../lib/ui-hooks";
import { registerEvidence, type EvidenceObject } from "./api";
import { documentTypeIcon } from "./rowIcons";

// Backend `valid_document_type` only accepts UPPER_SNAKE tokens.
const DOCUMENT_TYPES = [
  { value: "SUPPLIER_BILL", label: "Supplier bill" },
  { value: "RECEIPT", label: "Receipt" },
  { value: "BANK_STATEMENT", label: "Bank statement" },
  { value: "OTHER", label: "Other document" },
] as const;

/** screen.upload — "Add a document" (flow.document step 1, workspace layout).
 * Uploads to the media vault, registers the evidence object (P09), then
 * hands off to document-review. Recording a document is not posting it. */
export function UploadPage(): React.JSX.Element {
  const book = usePrimaryBook();
  const [file, setFile] = useState<File | null>(null);
  const [documentType, setDocumentType] = useState<string>(DOCUMENT_TYPES[0].value);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState("");
  const [stage, setStage] = useState("");
  const [assistWithAi, setAssistWithAi] = useState(false);
  const savedMedia = useRef<MediaObject | null>(null);
  const savedRegistration = useRef<Parameters<typeof registerEvidence>[0] | null>(null);

  const upload = async () => {
    if (!file) return;
    setBusy(true);
    setNotice("");
    try {
      setStage("Uploading…");
      const object = savedMedia.current ?? (await accountingApi.uploadMedia(file));
      savedMedia.current = object;
      setStage("Saving…");
      savedRegistration.current ??= {
        document_type: documentType,
        source_media_object_id: object.id,
        source_bucket: object.bucket,
        source_object_key: object.object_key,
        checksum_sha256: object.checksum_sha256,
        size_bytes: object.size_bytes,
        book_id: book.data ?? null,
        detail: { original_filename: object.original_filename ?? file.name },
      };
      const result = await registerEvidence(
        savedRegistration.current,
        commandIdempotencyKey("document.evidence.register", {
          media: object.id,
          checksum: object.checksum_sha256,
          documentType: savedRegistration.current.document_type,
        }),
      );
      const evidenceId = (result.receipt.result as { evidence_id?: string } | null)?.evidence_id as
        | EvidenceObject["evidence_id"]
        | undefined;
      if (!evidenceId) {
        setNotice("Document saved, but no id came back. Find it under Documents.");
        return;
      }
      setStage("Preparing extraction…");
      // A queue failure must not make a successful upload look lost. The
      // review screen can resume the same idempotent extraction request.
      await documentApi.start(evidenceId, assistWithAi).catch(() => undefined);
      navigate(`/app/money/documents/${evidenceId}`);
    } catch (reason) {
      setNotice(queryError(reason));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="lm-page">
      <PageHeader title="Add a document" />
      {notice ? (
        <Surface tone="secondary" radius="md" style={{ padding: 12 }} role="alert">
          <Text variant="small" color="primary">
            {notice}
          </Text>
        </Surface>
      ) : null}
      <div className="flex max-w-reading flex-col gap-6">
        <div className="flex flex-wrap items-center gap-3">
          <FilePicker
            label={file ? "Choose a different file" : "Choose a file"}
            icon={Upload}
            accept=".pdf,image/*,.csv,.ofx,.qfx,.txt"
            disabled={busy}
            onFiles={(files) => {
              setFile(files[0] ?? null);
              savedMedia.current = null;
              savedRegistration.current = null;
            }}
          />
          {file ? (
            <Text variant="small" color="secondary">
              {file.name} · {Math.max(1, Math.round(file.size / 1024))} KB
            </Text>
          ) : null}
        </div>
        <div className="flex flex-col gap-2">
          <span aria-hidden="true" className="text-sm font-medium text-text">
            Document type
          </span>
          <ChoiceTiles<string>
            label="Document type"
            value={documentType}
            disabled={busy || !!savedMedia.current}
            onChange={setDocumentType}
            className="grid-cols-2 sm:grid-cols-4 md:grid-cols-4 lg:grid-cols-4"
            options={DOCUMENT_TYPES.map((type) => ({
              ...type,
              icon: documentTypeIcon(type.value),
            }))}
          />
        </div>
        <label style={{ display: "flex", gap: 10, alignItems: "center" }}>
          <Checkbox
            checked={assistWithAi}
            onChange={(event) => setAssistWithAi(event.target.checked)}
            disabled={busy}
          />
          Send extracted text to your AI provider
        </label>
        {stage && busy ? (
          <Text variant="small" role="status">
            {stage}
          </Text>
        ) : null}
        <div>
          <Button icon="upload" onClick={() => void upload()} loading={busy} disabled={!file}>
            Upload and extract details
          </Button>
        </div>
      </div>
    </div>
  );
}
