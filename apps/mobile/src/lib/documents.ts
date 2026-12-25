import * as DocumentPicker from "expo-document-picker";
import * as FileSystem from "expo-file-system/legacy";
import { SaveFormat, manipulateAsync } from "expo-image-manipulator";
import * as ImagePicker from "expo-image-picker";
import * as Sharing from "expo-sharing";
import {
  ApiError,
  documentContentType,
  documentFileExtension,
  errorKind,
  financeV2Api,
} from "@finops/api-client";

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
  /** Already through `prepareDocument`: a photo has been re-encoded. */
  prepared?: true;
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

/** A photo that could not be re-encoded is not sent as it is. */
export class PhotoUnreadable extends Error {
  constructor() {
    super("This photo couldn’t be read. Choose another one.");
    this.name = "PhotoUnreadable";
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
  // Compressed once, in `prepareDocument`.
  quality: 1,
  allowsMultipleSelection: false,
  exif: false,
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

/** How each kind of photo is written again. HEIC becomes JPEG, which the
 * document reader accepts. */
const REENCODED: Record<
  string,
  { format: SaveFormat; compress?: number; mimeType: string; extension: string }
> = {
  "image/jpeg": {
    format: SaveFormat.JPEG,
    compress: PHOTO_QUALITY,
    mimeType: "image/jpeg",
    extension: ".jpg",
  },
  "image/png": {
    format: SaveFormat.PNG,
    mimeType: "image/png",
    extension: ".png",
  },
  "image/webp": {
    format: SaveFormat.WEBP,
    compress: PHOTO_QUALITY,
    mimeType: "image/webp",
    extension: ".webp",
  },
};
REENCODED["image/jpg"] = REENCODED["image/jpeg"]!;
REENCODED["image/heic"] = REENCODED["image/jpeg"]!;
REENCODED["image/heif"] = REENCODED["image/jpeg"]!;

function photoType(doc: PickedDocument): string {
  if (/\.hei[cf]$/i.test(doc.name)) return "image/heic";
  return documentContentType(doc.name, doc.mimeType)
    .split(";")[0]!
    .trim()
    .toLowerCase();
}

/** A photo carries where and when it was taken, and Android's picker copies
 * all of that into the file it hands over. So a photo is drawn again into a new
 * file, which holds the picture and nothing else. Anything that is not a photo
 * is left exactly as it was. */
export async function prepareDocument(
  doc: PickedDocument,
): Promise<PickedDocument> {
  if (doc.prepared) return doc;
  const target = REENCODED[photoType(doc)];
  if (!target) return { ...doc, prepared: true };
  let uri: string;
  try {
    ({ uri } = await manipulateAsync(doc.uri, [], {
      format: target.format,
      ...(target.compress === undefined ? {} : { compress: target.compress }),
    }));
  } catch {
    throw new PhotoUnreadable();
  }
  // The name keeps its own ending unless the kind of file changed.
  const name =
    documentContentType(doc.name) === target.mimeType
      ? doc.name
      : `${doc.name.replace(/\.[^./\\]+$/, "")}${target.extension}`;
  const size = await documentSize({ uri, name });
  return {
    uri,
    name,
    mimeType: target.mimeType,
    ...(size === null ? {} : { size }),
    prepared: true,
  };
}

/** Refuses a document over the server's limit. */
export async function assertUploadable(doc: PickedDocument): Promise<void> {
  const size = await documentSize(doc);
  if (size !== null && size > MAX_UPLOAD_BYTES) throw new DocumentTooLarge();
}

/** One document from the chosen source, ready to send: a photo re-encoded, and
 * the result checked against the upload limit. Null when the person cancels. */
export async function pickFrom(
  source: DocumentSource,
): Promise<PickedDocument | null> {
  const picked =
    source === "camera"
      ? await takePhoto()
      : source === "library"
        ? await choosePhoto()
        : await pickDocument();
  if (!picked) return null;
  const doc = await prepareDocument(picked);
  await assertUploadable(doc);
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
  picked: PickedDocument,
): Promise<MediaObject> {
  // Here as well as in `pickFrom`, so no way in can skip it.
  const doc = await prepareDocument(picked);
  await assertUploadable(doc);
  const headers = await authHeaders();
  const response = await FileSystem.uploadAsync(
    `${runtimeConfig().apiBaseUrl}/api/v1/media`,
    doc.uri,
    {
      httpMethod: "POST",
      uploadType: FileSystem.FileSystemUploadType.BINARY_CONTENT,
      // iOS's default, a background session, never fails without a connection:
      // it waits, and sends the file by itself later.
      sessionType: FileSystem.FileSystemSessionType.FOREGROUND,
      headers: {
        ...headers,
        "content-type": documentContentType(doc.name, doc.mimeType),
        "x-filename": doc.name,
      },
    },
  ).catch(() => {
    throw new ApiError(0, "network", "Can’t reach the server.");
  });
  if (response.status >= 400) {
    throw new ApiError(
      response.status,
      errorKind(response.status),
      `Upload failed (${response.status})`,
    );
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
    {
      headers: await authHeaders(),
      sessionType: FileSystem.FileSystemSessionType.FOREGROUND,
    },
  );
  if (download.status >= 400) {
    throw new Error(`Download failed (${download.status})`);
  }
  if (await Sharing.isAvailableAsync()) {
    await Sharing.shareAsync(download.uri, { mimeType: object.content_type });
  }
}

/** Downloads a file the server makes and opens the system's own sheet on it, to
 * look at, print, save or send. A refusal is thrown with the server's reason,
 * never shared as if it were the file. */
export async function shareDownload(
  path: string,
  name: string,
  type: { mimeType: string; UTI: string },
  /** Take the name the server gives the file, when it gives one. */
  serverName = true,
): Promise<void> {
  const safe = (text: string) =>
    text.replace(/[^\w.-]+/g, "-").replace(/^[-.]+/, "") || "document";
  let uri = `${FileSystem.cacheDirectory}${safe(name)}`;
  const download = await FileSystem.downloadAsync(
    `${runtimeConfig().apiBaseUrl}${path}`,
    uri,
    {
      headers: await authHeaders(),
      sessionType: FileSystem.FileSystemSessionType.FOREGROUND,
    },
  ).catch(() => {
    throw new ApiError(0, "network", "Can’t reach the server.");
  });
  if (download.status >= 400) {
    // What was saved is the refusal, not a document.
    const said = await FileSystem.readAsStringAsync(uri).catch(() => "");
    await FileSystem.deleteAsync(uri, { idempotent: true });
    throw new ApiError(download.status, errorKind(download.status), said);
  }
  const given = /filename="([^"]+)"/.exec(
    Object.entries(download.headers ?? {}).find(
      ([header]) => header.toLowerCase() === "content-disposition",
    )?.[1] ?? "",
  )?.[1];
  if (serverName && given && safe(given) !== safe(name)) {
    const named = `${FileSystem.cacheDirectory}${safe(given)}`;
    await FileSystem.deleteAsync(named, { idempotent: true });
    await FileSystem.moveAsync({ from: uri, to: named });
    uri = named;
  }
  await Sharing.shareAsync(uri, type);
}

/** Opens an issued document's PDF in the system's own sheet, to look at, print,
 * save or send. One issued before the app recorded its facts has them recorded
 * once first. */
export async function openDocumentPdf(
  headerId: string,
  name: string,
): Promise<void> {
  const fetchPdf = () =>
    shareDownload(
      `/api/v2/finance/reads/commercial/document_pdf?header_id=${encodeURIComponent(headerId)}`,
      `${name}.pdf`,
      { mimeType: "application/pdf", UTI: "com.adobe.pdf" },
      false,
    );
  try {
    await fetchPdf();
  } catch (error) {
    const missing =
      error instanceof ApiError &&
      error.message.includes("presentation_not_captured");
    if (!missing) throw error;
    const operation = "commercial.document.capture_presentation";
    await financeV2Api.commandWithRecovery(
      operation,
      { header_id: headerId },
      `${operation}-${headerId}`,
    );
    await fetchPdf();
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
    {
      headers: await authHeaders(),
      sessionType: FileSystem.FileSystemSessionType.FOREGROUND,
    },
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
