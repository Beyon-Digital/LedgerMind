import { ApiError } from "./errors";
import { rawRequest, type CallOptions } from "./http";
import type { MediaObject } from "./types";

/** Pickers sometimes omit MIME for known document files. Preserve explicit
 * types; filename fallback only fills missing or generic binary metadata. */
export function documentContentType(
  name: string,
  declared?: string | null,
): string {
  const explicit = declared?.trim();
  const mime = explicit?.split(";")[0]?.trim().toLowerCase();
  if (mime && mime !== "application/octet-stream") return explicit!;
  const extension = /\.([^./\\]+)$/.exec(name)?.[1]?.toLowerCase();
  const known: Record<string, string> = {
    pdf: "application/pdf",
    png: "image/png",
    jpg: "image/jpeg",
    jpeg: "image/jpeg",
    webp: "image/webp",
    gif: "image/gif",
    bmp: "image/bmp",
    tif: "image/tiff",
    tiff: "image/tiff",
  };
  return (
    (extension &&
      Object.prototype.hasOwnProperty.call(known, extension) &&
      known[extension]) ||
    explicit ||
    "application/octet-stream"
  );
}

/** Safe cache suffixes for the document formats we can identify explicitly. */
export function documentFileExtension(contentType: string): string {
  const extensions: Record<string, string> = {
    "application/pdf": ".pdf",
    "image/png": ".png",
    "image/jpeg": ".jpg",
    "image/webp": ".webp",
    "image/gif": ".gif",
    "image/bmp": ".bmp",
    "image/tiff": ".tiff",
  };
  const mime = contentType.split(";")[0]?.trim().toLowerCase() ?? "";
  return Object.prototype.hasOwnProperty.call(extensions, mime)
    ? (extensions[mime] ?? "")
    : "";
}

/** Raw-body media upload — mirrors `POST /api/v1/media` (octet-stream +
 * x-filename). On web `body` is a File/Blob; native callers that hold a
 * file URI should prefer expo-file-system `uploadAsync` with the same
 * headers (see apps/mobile src/lib/media.ts). */
export async function rawUpload(
  input: {
    name: string;
    contentType: string;
    body: Blob;
  },
  options: CallOptions = {},
): Promise<MediaObject> {
  const response = await rawRequest(
    "/api/v1/media",
    {
      method: "POST",
      headers: {
        "content-type": documentContentType(input.name, input.contentType),
        "x-filename": input.name,
      },
      body: input.body,
    },
    options,
  );
  const body = (await response.json()) as { object?: MediaObject };
  if (!body.object)
    throw new ApiError(response.status, "server", "Upload returned no object.");
  return body.object;
}

/** Raw media download → bytes + filename. The app layer decides persistence:
 * web wraps bytes into a Blob + anchor download; mobile writes to the cache
 * directory and opens the share sheet. */
export async function downloadRaw(
  id: string,
  options: CallOptions = {},
): Promise<{ bytes: ArrayBuffer; name: string; contentType: string }> {
  const response = await rawRequest(
    `/api/v1/media/${encodeURIComponent(id)}/download`,
    {},
    options,
  );
  const disposition = response.headers.get("content-disposition") ?? "";
  const match = /filename="?([^";]+)"?/.exec(disposition);
  const name = match?.[1] ?? "download";
  return {
    bytes: await response.arrayBuffer(),
    name,
    contentType: documentContentType(
      name,
      response.headers.get("content-type"),
    ),
  };
}
