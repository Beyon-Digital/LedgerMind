import { useRef, useState } from "react";

import {
  Button,
  CardShell,
  Checkbox,
  FormField,
  Illustration,
  PageHeader,
  Select,
  Surface,
  Text,
} from "@finops/ui";
import { commandIdempotencyKey, documentApi, type MediaObject } from "@finops/api-client";
import { accountingApi } from "../../lib/accounting-api";
import { usePrimaryBook } from "../../lib/finance";
import { navigate } from "../../lib/router";
import { queryError } from "../../lib/ui-hooks";
import { registerEvidence, type EvidenceObject } from "./api";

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
  const inputRef = useRef<HTMLInputElement>(null);
  const book = usePrimaryBook();
  const [file, setFile] = useState<File | null>(null);
  const [documentType, setDocumentType] = useState<string>(DOCUMENT_TYPES[0].value);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState("");
  const [stage, setStage] = useState("");
  const [assistWithAi, setAssistWithAi] = useState(false);
  const savedMedia = useRef<MediaObject | null>(null);
  const savedRegistration = useRef<Parameters<typeof registerEvidence>[0] | null>(null);
  const recordingBook = savedRegistration.current ? savedRegistration.current.book_id : book.data;

  const upload = async () => {
    if (!file) return;
    setBusy(true);
    setNotice("");
    try {
      setStage("Uploading your original document…");
      const object = savedMedia.current ?? (await accountingApi.uploadMedia(file));
      savedMedia.current = object;
      setStage("Saving the document to your workspace…");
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
        setNotice("Evidence registered but the receipt returned no id — open Evidence to find it.");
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
      <PageHeader
        title="Add a document"
        subtitle="Add a bill, receipt, or statement. We’ll extract the details for you to check."
      />
      {notice ? (
        <Surface tone="secondary" radius="md" style={{ padding: 12 }} role="alert">
          <Text variant="small" color="primary">
            {notice}
          </Text>
        </Surface>
      ) : null}
      <div className="lm-grid-2">
        <CardShell title="Document" subtitle="Stored in the vault, then registered as evidence">
          <div className="lm-form">
            <Illustration name="documents" width={180} />
            <input
              ref={inputRef}
              type="file"
              hidden
              accept=".pdf,image/*,.csv,.ofx,.qfx,.txt"
              onChange={(event) => {
                setFile(event.target.files?.[0] ?? null);
                savedMedia.current = null;
                savedRegistration.current = null;
              }}
            />
            <FormField
              label="File"
              hint={
                file
                  ? `${file.name} · ${Math.max(1, Math.round(file.size / 1024))} KB`
                  : "PDF, image, or statement file"
              }
            >
              <Button
                variant="secondary"
                icon="upload"
                disabled={busy}
                onClick={() => inputRef.current?.click()}
              >
                {file ? "Choose a different file" : "Choose a file"}
              </Button>
            </FormField>
            <FormField label="Document type">
              <Select
                aria-label="Document type"
                value={documentType}
                disabled={busy || !!savedMedia.current}
                onChange={(event) => setDocumentType(event.target.value)}
              >
                {DOCUMENT_TYPES.map((type) => (
                  <option key={type.value} value={type.value}>
                    {type.label}
                  </option>
                ))}
              </Select>
            </FormField>
            <label style={{ display: "flex", gap: 10, alignItems: "center" }}>
              <Checkbox
                checked={assistWithAi}
                onChange={(event) => setAssistWithAi(event.target.checked)}
                disabled={busy}
              />
              Use configured AI for field suggestions
            </label>
            <Text variant="caption" color="secondary">
              When selected, extracted document text is sent to your workspace’s configured AI
              provider for field suggestions. Original files stay in the vault. You check every
              suggestion.
            </Text>
            <Text variant="caption" color="secondary">
              If your workspace has turned on document automation, a supplier bill or receipt is
              also read by the AI assistant to prepare a draft bill, whether or not this is
              selected. The draft waits for a person to approve it.
            </Text>
            {stage && busy ? (
              <Text variant="small" role="status">
                {stage}
              </Text>
            ) : null}
            <Button onClick={() => void upload()} loading={busy} disabled={!file}>
              Upload and extract details
            </Button>
          </div>
        </CardShell>
        <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
          <CardShell title="Recording to" subtitle="The workspace identity stamped on the evidence">
            <div className="lm-form">
              <Text variant="small" color="secondary">
                {book.isLoading && !savedRegistration.current
                  ? "Resolving the active book…"
                  : recordingBook
                    ? `Primary book · ${recordingBook.slice(0, 8)}…`
                    : "No active book — the evidence registers unscoped; the bill step will ask for a book."}
              </Text>
              <Text variant="caption" color="tertiary">
                Extraction runs in the background. You can return later; nothing posts or imports
                until you confirm.
              </Text>
            </div>
          </CardShell>
        </div>
      </div>
    </div>
  );
}
