import { afterEach, describe, expect, it, vi } from "vitest";
import { commandIdempotencyKey, documentApi, type MediaObject } from "@finops/api-client";

import { accountingApi } from "../../lib/accounting-api";
import * as moneyOut from "../money-out/api";
import { addDocument } from "./addDocument";

const MEDIA = {
  id: "media-1",
  bucket: "media",
  object_key: "tenant/bill.pdf",
  checksum_sha256: "ab".repeat(32),
  size_bytes: 2048,
  original_filename: "harbour-bill.pdf",
} as MediaObject;
const FILE = new File(["%PDF"], "harbour-bill.pdf", { type: "application/pdf" });

function stub(evidenceId: string | null = "evidence-1") {
  vi.spyOn(accountingApi, "uploadMedia").mockResolvedValue(MEDIA);
  const register = vi.spyOn(moneyOut, "registerEvidence").mockResolvedValue({
    receipt: { result: evidenceId === null ? null : { evidence_id: evidenceId } },
  } as unknown as Awaited<ReturnType<typeof moneyOut.registerEvidence>>);
  const start = vi.spyOn(documentApi, "start").mockResolvedValue(undefined as never);
  return { register, start };
}

afterEach(() => vi.restoreAllMocks());

describe("addDocument", () => {
  it("stores the original, registers it exactly as the manual page does, and queues its extraction", async () => {
    const { register, start } = stub();
    const added = await addDocument(FILE, "book-1");
    expect(added).toEqual({ media: MEDIA, evidenceId: "evidence-1", queued: true });
    expect(accountingApi.uploadMedia).toHaveBeenCalledWith(FILE);
    expect(register).toHaveBeenCalledOnce();
    const [input, key] = register.mock.calls[0]!;
    expect(input).toEqual({
      document_type: "SUPPLIER_BILL",
      source_media_object_id: "media-1",
      source_bucket: "media",
      source_object_key: "tenant/bill.pdf",
      checksum_sha256: "ab".repeat(32),
      size_bytes: 2048,
      book_id: "book-1",
      detail: { original_filename: "harbour-bill.pdf" },
    });
    // The key comes from the stored object, so the same file registers once.
    expect(key).toBe(
      commandIdempotencyKey("document.evidence.register", {
        media: "media-1",
        checksum: "ab".repeat(32),
        documentType: "SUPPLIER_BILL",
      }),
    );
    expect(start).toHaveBeenCalledWith("evidence-1", false);
  });

  it("registers without a book when the workspace has none yet", async () => {
    const { register } = stub();
    await addDocument(FILE, null);
    expect(register.mock.calls[0]?.[0]).toMatchObject({ book_id: null });
  });

  it("does not make a stored document look lost when its extraction cannot be queued", async () => {
    const { start } = stub();
    start.mockRejectedValue(new Error("queue down"));
    await expect(addDocument(FILE, "book-1")).resolves.toMatchObject({
      evidenceId: "evidence-1",
      queued: false,
    });
  });

  it("fails when the record has no id, and when the upload or registration fails", async () => {
    stub(null);
    await expect(addDocument(FILE, "book-1")).rejects.toThrow(
      "The document was stored but its record has no id.",
    );
    vi.restoreAllMocks();
    vi.spyOn(accountingApi, "uploadMedia").mockRejectedValue(new Error("Upload refused"));
    const register = vi.spyOn(moneyOut, "registerEvidence");
    await expect(addDocument(FILE, "book-1")).rejects.toThrow("Upload refused");
    expect(register).not.toHaveBeenCalled();
    vi.restoreAllMocks();
    vi.spyOn(accountingApi, "uploadMedia").mockResolvedValue(MEDIA);
    vi.spyOn(moneyOut, "registerEvidence").mockRejectedValue(new Error("Register refused"));
    const start = vi.spyOn(documentApi, "start");
    await expect(addDocument(FILE, "book-1")).rejects.toThrow("Register refused");
    expect(start).not.toHaveBeenCalled();
  });
});
