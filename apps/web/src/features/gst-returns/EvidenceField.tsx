//! The documents kept with a filing or a payment: the portal's acknowledgment,
//! the challan or its receipt. Each is stored as soon as it is chosen.

import { useMutation } from "@tanstack/react-query";
import { FileUp, X } from "@finops/ui/icons";
import { Button, FilePicker, InlineError } from "@finops/ui/primitives";

import { accountingApi } from "../../lib/accounting-api";
import { useAttempt, type Attempt } from "../../lib/attempt";
import { usePrimaryBook } from "../../lib/finance";
import { registerEvidence } from "../money-out/api";
import { gstMessage } from "./api";

export interface KeptDocument {
  evidence_id: string;
  name: string;
}

/** Stores one file and registers it as evidence. */
export async function keepDocument(
  attempt: Attempt,
  file: File,
  documentType: string,
  bookId: string | null,
): Promise<KeptDocument> {
  const media = await accountingApi.uploadMedia(file);
  const input = {
    document_type: documentType,
    source_media_object_id: media.id,
    source_bucket: media.bucket,
    source_object_key: media.object_key,
    checksum_sha256: media.checksum_sha256,
    size_bytes: media.size_bytes,
    book_id: bookId,
    detail: { original_filename: media.original_filename ?? file.name },
  };
  const kept = await attempt.run<{ evidence_id?: string }>(input, (key) =>
    registerEvidence(input, key),
  );
  if (!kept?.evidence_id) throw new Error("The file was saved, but no id came back. Try again.");
  return { evidence_id: kept.evidence_id, name: file.name };
}

export function EvidenceField({
  label,
  add,
  documents,
  onChange,
  error,
  disabled = false,
}: {
  label: string;
  /** The button's words. */
  add: string;
  documents: readonly KeptDocument[];
  onChange: (documents: KeptDocument[]) => void;
  error?: string | null;
  disabled?: boolean;
}): React.JSX.Element {
  const book = usePrimaryBook();
  const attempt = useAttempt("evidence.register");
  const upload = useMutation({
    mutationFn: (file: File) => keepDocument(attempt, file, "OTHER", book.data ?? null),
    onSuccess: (kept) => {
      if (!documents.some((entry) => entry.evidence_id === kept.evidence_id))
        onChange([...documents, kept]);
    },
  });
  return (
    <fieldset className="m-0 flex min-w-0 flex-col gap-2 border-0 p-0">
      <legend className="mb-2 p-0 text-sm font-medium text-text">
        {label} <span className="font-normal text-text-2">(required)</span>
      </legend>
      {documents.length > 0 ? (
        <ul aria-label={label} className="m-0 flex list-none flex-col p-0">
          {documents.map((entry) => (
            <li
              key={entry.evidence_id}
              className="flex items-center justify-between gap-2 border-b border-border"
            >
              <span className="min-w-0 break-words text-sm text-text">{entry.name}</span>
              <Button
                variant="ghost"
                size="icon"
                aria-label={`Remove ${entry.name}`}
                disabled={disabled}
                onClick={() =>
                  onChange(documents.filter((other) => other.evidence_id !== entry.evidence_id))
                }
              >
                <X aria-hidden="true" />
              </Button>
            </li>
          ))}
        </ul>
      ) : null}
      <FilePicker
        label={upload.isPending ? "Uploading…" : add}
        icon={FileUp}
        className="self-start"
        accept=".pdf,.png,.jpg,.jpeg"
        disabled={disabled || upload.isPending || documents.length >= 10}
        onFiles={(files) => files[0] && upload.mutate(files[0])}
      />
      {upload.isError ? <InlineError message={gstMessage(upload.error)} /> : null}
      {error ? (
        <p role="alert" className="text-sm text-danger">
          {error}
        </p>
      ) : null}
    </fieldset>
  );
}
