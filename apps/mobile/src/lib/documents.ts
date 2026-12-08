import * as DocumentPicker from "expo-document-picker";
import * as FileSystem from "expo-file-system/legacy";
import * as Sharing from "expo-sharing";
import { documentContentType, documentFileExtension } from "@finops/api-client";

import type { MediaObject } from "./api";
import { freshAccessToken } from "./auth";
import { runtimeConfig } from "./config";
import { activeTenantId } from "./workspace";

export interface PickedDocument {
  uri: string;
  name: string;
  mimeType?: string;
}

/** Open the OS document picker; null when the user cancels. */
export async function pickDocument(): Promise<PickedDocument | null> {
  const result = await DocumentPicker.getDocumentAsync({
    type: "*/*",
    copyToCacheDirectory: true,
    multiple: false,
  });
  if (result.canceled || !result.assets?.[0]) return null;
  const asset = result.assets[0];
  return { uri: asset.uri, name: asset.name, mimeType: asset.mimeType };
}

async function authHeaders(): Promise<Record<string, string>> {
  const token = await freshAccessToken();
  const tenant = activeTenantId();
  return {
    ...(token ? { authorization: `Bearer ${token}` } : {}),
    ...(tenant ? { "x-tenant-id": tenant } : {}),
  };
}

/** Raw-body upload via expo-file-system `uploadAsync` — same contract as
 * the web `rawUpload` (octet-stream + x-filename). */
export async function uploadDocument(
  doc: PickedDocument,
): Promise<MediaObject> {
  const response = await FileSystem.uploadAsync(
    `${runtimeConfig().apiBaseUrl}/api/v1/media`,
    doc.uri,
    {
      httpMethod: "POST",
      uploadType: FileSystem.FileSystemUploadType.BINARY_CONTENT,
      headers: {
        ...(await authHeaders()),
        "content-type": documentContentType(doc.name, doc.mimeType),
        "x-filename": doc.name,
      },
    },
  );
  if (response.status >= 400) {
    throw new Error(`Upload failed (${response.status})`);
  }
  const body = JSON.parse(response.body) as { object?: MediaObject };
  if (!body.object) throw new Error("Upload returned no object.");
  return body.object;
}

/** Download to the cache dir and hand off to the OS share sheet. */
export async function shareDocument(object: MediaObject): Promise<void> {
  const name =
    object.original_filename ??
    object.object_key.split("/").at(-1) ??
    object.id;
  const download = await FileSystem.downloadAsync(
    `${runtimeConfig().apiBaseUrl}/api/v1/media/${encodeURIComponent(object.id)}/download`,
    `${FileSystem.cacheDirectory}${name}`,
    { headers: await authHeaders() },
  );
  if (download.status >= 400) {
    throw new Error(`Download failed (${download.status})`);
  }
  if (await Sharing.isAvailableAsync()) {
    await Sharing.shareAsync(download.uri, { mimeType: object.content_type });
  }
}

/** Local media GET returns bytes, not JSON metadata. Use the stable
 * authenticated download endpoint on both local and hosted runtimes. */
let sourceDownloadSequence = 0;
export async function shareStoredDocument(mediaId: string): Promise<void> {
  if (
    !/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(
      mediaId,
    )
  )
    throw new Error("Original document id is invalid.");
  const cacheBase = `${FileSystem.cacheDirectory}document-${mediaId}-${Date.now()}-${++sourceDownloadSequence}`;
  const download = await FileSystem.downloadAsync(
    `${runtimeConfig().apiBaseUrl}/api/v1/media/${encodeURIComponent(mediaId)}/download`,
    cacheBase,
    { headers: await authHeaders() },
  );
  if (download.status >= 400)
    throw new Error(`Original document could not load (${download.status}).`);
  if (!(await Sharing.isAvailableAsync()))
    throw new Error("Document sharing is unavailable on this device.");
  const disposition =
    download.headers["Content-Disposition"] ??
    download.headers["content-disposition"] ??
    "";
  const name = /filename="?([^";]+)"?/.exec(disposition)?.[1] ?? "";
  const mimeType = documentContentType(
    name,
    download.headers["Content-Type"] ?? download.headers["content-type"],
  );
  const extension = documentFileExtension(mimeType);
  const uri = extension ? `${cacheBase}${extension}` : download.uri;
  if (extension) await FileSystem.moveAsync({ from: download.uri, to: uri });
  await Sharing.shareAsync(uri, { mimeType });
}
