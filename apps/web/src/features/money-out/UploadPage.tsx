import { useRef, useState } from "react";

import { Button, CardShell, FormField, PageHeader, Select, Surface, Text } from "@finops/ui";
import { accountingApi } from "../../lib/accounting-api";
import { usePrimaryBook } from "../../lib/finance";
import { navigate } from "../../lib/router";
import { queryError } from "../../lib/ui-hooks";
import { registerEvidence, submissionKey, type EvidenceObject } from "./api";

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

  const upload = async () => {
    if (!file) return;
    setBusy(true);
    setNotice("");
    try {
      const object = await accountingApi.uploadMedia(file);
      const result = await registerEvidence(
        {
          document_type: documentType,
          source_media_object_id: object.id,
          source_bucket: object.bucket,
          source_object_key: object.object_key,
          checksum_sha256: object.checksum_sha256,
          size_bytes: object.size_bytes,
          book_id: book.data ?? null,
          detail: { original_filename: object.original_filename ?? file.name },
        },
        submissionKey("evidence.register", {
          media: object.id,
          checksum: object.checksum_sha256,
          documentType,
        }),
      );
      const evidenceId = (result.receipt.result as { evidence_id?: string } | null)?.evidence_id as
        | EvidenceObject["evidence_id"]
        | undefined;
      if (!evidenceId) {
        setNotice("Evidence registered but the receipt returned no id — open Evidence to find it.");
        return;
      }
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
        subtitle="Recording a document is not posting it — extraction and review stay separate steps."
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
            <input
              ref={inputRef}
              type="file"
              hidden
              onChange={(event) => setFile(event.target.files?.[0] ?? null)}
            />
            <FormField
              label="File"
              hint={
                file
                  ? `${file.name} · ${Math.max(1, Math.round(file.size / 1024))} KB`
                  : "PDF, image, or statement file"
              }
            >
              <Button variant="secondary" icon="upload" onClick={() => inputRef.current?.click()}>
                {file ? "Choose a different file" : "Choose a file"}
              </Button>
            </FormField>
            <FormField label="Document type">
              <Select
                value={documentType}
                onChange={(event) => setDocumentType(event.target.value)}
              >
                {DOCUMENT_TYPES.map((type) => (
                  <option key={type.value} value={type.value}>
                    {type.label}
                  </option>
                ))}
              </Select>
            </FormField>
            <Button onClick={() => void upload()} loading={busy} disabled={!file}>
              Upload and check details
            </Button>
          </div>
        </CardShell>
        <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
          <CardShell title="Recording to" subtitle="The workspace identity stamped on the evidence">
            <div className="lm-form">
              <Text variant="small" color="secondary">
                {book.isLoading
                  ? "Resolving the active book…"
                  : book.data
                    ? `Primary book · ${book.data.slice(0, 8)}…`
                    : "No active book — the evidence registers unscoped; the bill step will ask for a book."}
              </Text>
              <Text variant="caption" color="tertiary">
                Unknown upload outcome forbids a blind retry — a resubmitted upload replays the same
                command key.
              </Text>
            </div>
          </CardShell>
        </div>
      </div>
    </div>
  );
}
