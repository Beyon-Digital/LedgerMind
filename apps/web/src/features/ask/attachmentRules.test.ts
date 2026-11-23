import { describe, expect, it } from "vitest";
import {
  MAX_ATTACHMENTS,
  MAX_FILE_BYTES,
  acceptFor,
  checkFile,
  fileKind,
  formatBytes,
  screenFiles,
} from "./attachmentRules";

const file = (name: string, type: string, size = 1000) =>
  ({ name, type, size }) as File;

const noVision = { vision: false, documents: false };
const vision = { vision: true, documents: true };

describe("attachment rules", () => {
  it("classifies files by type and by extension", () => {
    expect(fileKind(file("bill.pdf", "application/pdf"))).toBe("pdf");
    expect(fileKind(file("scan.PDF", ""))).toBe("pdf");
    expect(fileKind(file("photo.png", "image/png"))).toBe("image");
    expect(fileKind(file("bank.ofx", ""))).toBe("text");
    expect(fileKind(file("rows.csv", "text/csv"))).toBe("text");
    expect(fileKind(file("tool.exe", "application/octet-stream"))).toBe("other");
  });

  it("refuses an image only when the model says it cannot read images", () => {
    const image = file("receipt.jpg", "image/jpeg");
    expect(checkFile(image, noVision).ok).toBe(false);
    expect(checkFile(image, noVision).reason).toMatch(/cannot read images/);
    expect(checkFile(image, vision).ok).toBe(true);
    // A server that never reported the flags is trusted: it extracts text.
    expect(checkFile(image, null).ok).toBe(true);
  });

  it("takes a PDF on any model, because the server extracts its text", () => {
    expect(checkFile(file("bill.pdf", "application/pdf"), noVision).ok).toBe(true);
  });

  it("refuses empty, oversized and unsupported files with a reason that names the file", () => {
    expect(checkFile(file("a.txt", "text/plain", 0), vision).reason).toBe("a.txt is empty.");
    expect(checkFile(file("big.pdf", "application/pdf", MAX_FILE_BYTES + 1), vision).reason).toMatch(
      /big\.pdf is larger than 25 MB/,
    );
    expect(checkFile(file("run.exe", "application/octet-stream"), vision).reason).toMatch(
      /run\.exe is not a PDF/,
    );
  });

  it("screens a batch, keeping the good files and reporting each refusal", () => {
    const { accepted, refusals } = screenFiles(
      [file("a.pdf", "application/pdf"), file("b.png", "image/png"), file("c.exe", "")],
      0,
      noVision,
    );
    expect(accepted.map((f) => f.name)).toEqual(["a.pdf"]);
    expect(refusals).toHaveLength(2);
  });

  it("stops at the per-message cap and says so once", () => {
    const many = Array.from({ length: 5 }, (_, i) => file(`f${i}.pdf`, "application/pdf"));
    const { accepted, refusals } = screenFiles(many, MAX_ATTACHMENTS - 2, vision);
    expect(accepted).toHaveLength(2);
    expect(refusals).toEqual([`You can attach at most ${MAX_ATTACHMENTS} files to one message.`]);
  });

  it("offers image files in the picker only when the model reads images", () => {
    expect(acceptFor(noVision)).not.toContain("image/*");
    expect(acceptFor({ vision: true })).toContain("image/*");
    expect(acceptFor(null)).toContain("image/*");
  });

  it("formats sizes", () => {
    expect(formatBytes(12)).toBe("12 B");
    expect(formatBytes(340 * 1024)).toBe("340 KB");
    expect(formatBytes(1.5 * 1024 * 1024)).toBe("1.5 MB");
    expect(formatBytes(-1)).toBe("");
  });
});
