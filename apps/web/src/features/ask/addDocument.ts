//! "Add a document" from the Copilot composer (requirement 7.7): the file is
//! stored and registered exactly as the manual upload page does
//! (`money-out/UploadPage.tsx`), so recording it is the same act whichever door
//! it came through. The caller then hands it to Copilot as an attachment.

import { commandIdempotencyKey, documentApi, type MediaObject } from "@finops/api-client";

import { accountingApi } from "../../lib/accounting-api";
import { registerEvidence } from "../money-out/api";

/** The type the manual page offers first: a supplier bill. */
const DOCUMENT_TYPE = "SUPPLIER_BILL";

export interface AddedDocument {
  /** The stored original, which is also what the chat attaches. */
  media: MediaObject;
  evidenceId: string;
  /** Whether the extraction was queued. The document trigger fires only once an
   * extraction is recorded, so a document whose queueing failed is not on its way. */
  queued: boolean;
}

/**
 * Store the original, register it as evidence and queue its extraction. The
 * registration key is derived from the stored object, so adding the same file
 * twice registers it once. A queue failure does not make a successful add look
 * lost (the document's own review page resumes the same extraction), and is
 * reported in `queued` so the caller does not assume Copilot has it.
 */
export async function addDocument(file: File, bookId: string | null): Promise<AddedDocument> {
  const media = await accountingApi.uploadMedia(file);
  const result = await registerEvidence(
    {
      document_type: DOCUMENT_TYPE,
      source_media_object_id: media.id,
      source_bucket: media.bucket,
      source_object_key: media.object_key,
      checksum_sha256: media.checksum_sha256,
      size_bytes: media.size_bytes,
      book_id: bookId,
      detail: { original_filename: media.original_filename ?? file.name },
    },
    commandIdempotencyKey("document.evidence.register", {
      media: media.id,
      checksum: media.checksum_sha256,
      documentType: DOCUMENT_TYPE,
    }),
  );
  const evidenceId = (result.receipt.result as { evidence_id?: string } | null)?.evidence_id;
  if (!evidenceId) throw new Error("The document was stored but its record has no id.");
  const queued = await documentApi.start(evidenceId, false).then(
    () => true,
    () => false,
  );
  return { media, evidenceId, queued };
}
