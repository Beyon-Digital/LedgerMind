import { ApiError } from "./errors";
import { rawRequest, type CallOptions } from "./http";
import type { MediaObject } from "./types";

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
        "content-type": input.contentType || "application/octet-stream",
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
  return {
    bytes: await response.arrayBuffer(),
    name: match?.[1] ?? "download",
    contentType:
      response.headers.get("content-type") ?? "application/octet-stream",
  };
}
