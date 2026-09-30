import { clientEnvironment } from "./env";
import { ApiError, errorKind } from "./errors";
import type { MediaObject } from "./types";

/** Raw-body media upload — mirrors `POST /api/v1/media` (octet-stream +
 * x-filename). On web `body` is a File/Blob; native callers that hold a
 * file URI should prefer expo-file-system `uploadAsync` with the same
 * headers (see apps/mobile src/lib/media.ts). */
export async function rawUpload(input: {
  name: string;
  contentType: string;
  body: Blob;
}): Promise<MediaObject> {
  const env = clientEnvironment();
  const token = await env.getAccessToken();
  const tenantId = await env.getTenantId();
  const baseUrl = typeof env.apiBaseUrl === "function" ? env.apiBaseUrl() : env.apiBaseUrl;
  const response = await (env.fetchImpl ?? fetch)(`${baseUrl}/api/v1/media`, {
    method: "POST",
    headers: {
      ...(token ? { authorization: `Bearer ${token}` } : {}),
      ...(tenantId ? { "x-tenant-id": tenantId } : {}),
      "content-type": input.contentType || "application/octet-stream",
      "x-filename": input.name,
    },
    body: input.body,
  });
  if (!response.ok) {
    throw new ApiError(response.status, errorKind(response.status), `Upload failed (${response.status}).`);
  }
  const body = (await response.json()) as { object?: MediaObject };
  if (!body.object) throw new ApiError(response.status, "server", "Upload returned no object.");
  return body.object;
}

/** Raw media download → bytes + filename. The app layer decides persistence:
 * web wraps bytes into a Blob + anchor download; mobile writes to the cache
 * directory and opens the share sheet. */
export async function downloadRaw(id: string): Promise<{ bytes: ArrayBuffer; name: string }> {
  const env = clientEnvironment();
  const token = await env.getAccessToken();
  const tenantId = await env.getTenantId();
  const baseUrl = typeof env.apiBaseUrl === "function" ? env.apiBaseUrl() : env.apiBaseUrl;
  const response = await (env.fetchImpl ?? fetch)(
    `${baseUrl}/api/v1/media/${encodeURIComponent(id)}/download`,
    {
      headers: {
        ...(token ? { authorization: `Bearer ${token}` } : {}),
        ...(tenantId ? { "x-tenant-id": tenantId } : {}),
      },
    },
  );
  if (!response.ok) {
    throw new ApiError(response.status, errorKind(response.status), `Download failed (${response.status}).`);
  }
  const disposition = response.headers.get("content-disposition") ?? "";
  const match = /filename="?([^";]+)"?/.exec(disposition);
  return { bytes: await response.arrayBuffer(), name: match?.[1] ?? "download" };
}
