//! What the active model can read, and which files the composer should take.
//!
//! The server extracts text from PDFs, images and plain text files before a
//! model sees them, so most files work on any model. Sending the raw image or
//! document to the model needs the provider to say so (`vision`, `documents`).
//! These rules turn the model's flags into the file picker's `accept` list and
//! a short reason when a file is refused, so a person hears it before upload.

import type { CopilotModel } from "../../lib/copilot-api";

/** The most bytes one file may have: the upload route's own ceiling. */
export const MAX_FILE_BYTES = 25 * 1024 * 1024;
/** The most files staged on one message. Matches the server's per-message cap. */
export const MAX_ATTACHMENTS = 8;

const TEXT_EXTENSIONS = [".csv", ".ofx", ".qfx", ".txt"] as const;

export type FileKind = "pdf" | "image" | "text" | "other";

export function fileKind(file: Pick<File, "name" | "type">): FileKind {
  const name = file.name.toLowerCase();
  if (file.type === "application/pdf" || name.endsWith(".pdf")) return "pdf";
  if (file.type.startsWith("image/")) return "image";
  if (file.type.startsWith("text/") || TEXT_EXTENSIONS.some((ext) => name.endsWith(ext)))
    return "text";
  return "other";
}

export interface FileCheck {
  ok: boolean;
  /** One sentence a person can act on; empty when the file is fine. */
  reason: string;
}

/**
 * Whether `file` can be attached. Only a model that says it cannot read the
 * file's kind refuses it; a model that never said (older server) takes it,
 * because the server extracts text for every supported kind.
 */
export function checkFile(
  file: Pick<File, "name" | "type" | "size">,
  model: Pick<CopilotModel, "vision" | "documents"> | null,
): FileCheck {
  if (file.size === 0) return { ok: false, reason: `${file.name} is empty.` };
  if (file.size > MAX_FILE_BYTES)
    return { ok: false, reason: `${file.name} is larger than ${MAX_FILE_BYTES / 1024 / 1024} MB.` };
  const kind = fileKind(file);
  if (kind === "other")
    return {
      ok: false,
      reason: `${file.name} is not a PDF, image, CSV, OFX, QFX or text file.`,
    };
  if (kind === "image" && model && model.vision === false)
    return {
      ok: false,
      reason: `${file.name} is an image and the selected model cannot read images. Pick a model with image input, or add the document so its text is extracted.`,
    };
  return { ok: true, reason: "" };
}

/** Split `files` into those to upload and the reasons the others were refused. */
export function screenFiles(
  files: readonly File[],
  staged: number,
  model: Pick<CopilotModel, "vision" | "documents"> | null,
): { accepted: File[]; refusals: string[] } {
  const accepted: File[] = [];
  const refusals: string[] = [];
  for (const file of files) {
    if (staged + accepted.length >= MAX_ATTACHMENTS) {
      refusals.push(`You can attach at most ${MAX_ATTACHMENTS} files to one message.`);
      break;
    }
    const check = checkFile(file, model);
    if (check.ok) accepted.push(file);
    else refusals.push(check.reason);
  }
  return { accepted, refusals };
}

/** The `accept` list for the file picker, narrowed to what the model reads. */
export function acceptFor(model: Pick<CopilotModel, "vision"> | null): string {
  const base = [".pdf", ".csv", ".ofx", ".qfx", ".txt"];
  return model && model.vision === false ? base.join(",") : [...base, "image/*"].join(",");
}

/** "1.2 MB", "340 KB", "12 B". */
export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}
