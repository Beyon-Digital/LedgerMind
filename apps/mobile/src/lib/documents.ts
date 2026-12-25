import * as DocumentPicker from "expo-document-picker";
import * as FileSystem from "expo-file-system/legacy";
import * as ImagePicker from "expo-image-picker";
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
  /** Bytes, when the picker or the camera said. */
  size?: number;
}

/** Where a document comes from. Photos go through the same upload and
 * extraction path as picked files. */
export type DocumentSource = "camera" | "library" | "files";

/** The server's own limit (`MEDIA_MAX_UPLOAD_BYTES`, 25 MiB by default). A
 * larger file is refused here, before any byte is sent. */
export const MAX_UPLOAD_BYTES = 25 * 1024 * 1024;

/** A phone photo of a page at this JPEG quality reads as well as the original
 * and is a fraction of its size. */
export const PHOTO_QUALITY = 0.7;

export class DocumentTooLarge extends Error {
  constructor() {
    super("This file is larger than 25 MB. Choose a smaller one.");
    this.name = "DocumentTooLarge";
  }
}

/** The person has not let the app use the camera or their photos. */
export class CaptureDenied extends Error {
  constructor(
    readonly source: "camera" | "library",
    /** False once the system will not ask again: only Settings can change it. */
    readonly canAskAgain: boolean,
  ) {
    super(
      source === "camera"
        ? "LedgerMind can’t use the camera. Allow it in Settings to take a photo."
        : "LedgerMind can’t see your photos. Allow it in Settings to choose one.",
    );
    this.name = "CaptureDenied";
  }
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
  return {
    uri: asset.uri,
    name: asset.name,
    mimeType: asset.mimeType,
    ...(typeof asset.size === "number" ? { size: asset.size } : {}),
  };
}

const two = (n: number) => String(n).padStart(2, "0");

/** "photo-20261225-104233.jpg": a camera photo has no name of its own. */
function photoName(mimeType: string | undefined, now: Date): string {
  const stamp =
    `${now.getFullYear()}${two(now.getMonth() + 1)}${two(now.getDate())}` +
    `-${two(now.getHours())}${two(now.getMinutes())}${two(now.getSeconds())}`;
  return `photo-${stamp}${documentFileExtension(mimeType ?? "") || ".jpg"}`;
}

const PHOTO_OPTIONS: ImagePicker.ImagePickerOptions = {
  mediaTypes: ["images"],
  quality: PHOTO_QUALITY,
  allowsMultipleSelection: false,
  // The app has no use for a photo's metadata. This only stops it being read:
  // iOS drops the location when it re-encodes, Android's picker copies every
  // tag to the new file, so an Android photo can still carry where it was taken.
  exif: false,
  // HEIC is converted to JPEG, which the document reader accepts.
  preferredAssetRepresentationMode:
    ImagePicker.UIImagePickerPreferredAssetRepresentationMode.Compatible,
};

function fromPhoto(
  result: ImagePicker.ImagePickerResult,
  now: Date,
): PickedDocument | null {
  const asset = result.canceled ? undefined : result.assets?.[0];
  if (!asset) return null;
  const mimeType = asset.mimeType ?? "image/jpeg";
  return {
    uri: asset.uri,
    name: asset.fileName?.trim() || photoName(mimeType, now),
    mimeType,
    ...(typeof asset.fileSize === "number" ? { size: asset.fileSize } : {}),
  };
}

/** Take a photo of a document. Asks for the camera at this moment, not before;
 * null when the person backs out of the camera. */
export async function takePhoto(
  now: Date = new Date(),
): Promise<PickedDocument | null> {
  const permission = await ImagePicker.requestCameraPermissionsAsync();
  if (!permission.granted)
    throw new CaptureDenied("camera", permission.canAskAgain);
  return fromPhoto(await ImagePicker.launchCameraAsync(PHOTO_OPTIONS), now);
}

/** Choose one photo from the library. The system's own picker hands over only
 * the photo that is chosen, so nothing is asked up front; where a device does
 * require access and it was refused, that is a `CaptureDenied`. */
export async function choosePhoto(
  now: Date = new Date(),
): Promise<PickedDocument | null> {
  try {
    return fromPhoto(
      await ImagePicker.launchImageLibraryAsync(PHOTO_OPTIONS),
      now,
    );
  } catch (error) {
    const permission =
      await ImagePicker.getMediaLibraryPermissionsAsync().catch(() => null);
    if (permission && !permission.granted)
      throw new CaptureDenied("library", permission.canAskAgain);
    throw error;
  }
}

/** Bytes of a picked document: what the picker said, else what is on disk;
 * null when neither is known (the server then decides). */
export async function documentSize(
  doc: PickedDocument,
): Promise<number | null> {
  if (typeof doc.size === "number") return doc.size;
  try {
    const info = await FileSystem.getInfoAsync(doc.uri);
    return info.exists && typeof info.size === "number" ? info.size : null;
  } catch {
    return null;
  }
}

/** Refuses a document over the server's limit. */
export async function assertUploadable(doc: PickedDocument): Promise<void> {
  const size = await documentSize(doc);
  if (size !== null && size > MAX_UPLOAD_BYTES) throw new DocumentTooLarge();
}

/** One document from the chosen source, checked against the upload limit;
 * null when the person cancels. */
export async function pickFrom(
  source: DocumentSource,
): Promise<PickedDocument | null> {
  const doc =
    source === "camera"
      ? await takePhoto()
      : source === "library"
        ? await choosePhoto()
        : await pickDocument();
  if (doc) await assertUploadable(doc);
  return doc;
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
  await assertUploadable(doc);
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
