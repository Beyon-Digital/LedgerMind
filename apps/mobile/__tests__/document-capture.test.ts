const mockUpload = jest.fn();
const mockInfo = jest.fn();
const mockCamera = jest.fn();
const mockLibrary = jest.fn();
const mockAskCamera = jest.fn();
const mockLibraryAccess = jest.fn();
const mockAskLibrary = jest.fn();
const mockFiles = jest.fn();
const mockReencode = jest.fn();
jest.mock("expo-image-manipulator", () => ({
  SaveFormat: { JPEG: "jpeg", PNG: "png", WEBP: "webp" },
  manipulateAsync: (...args: unknown[]) => mockReencode(...args),
}));
jest.mock("expo-document-picker", () => ({
  getDocumentAsync: (...args: unknown[]) => mockFiles(...args),
}));
jest.mock("expo-image-picker", () => ({
  UIImagePickerPreferredAssetRepresentationMode: { Compatible: "compatible" },
  requestCameraPermissionsAsync: () => mockAskCamera(),
  requestMediaLibraryPermissionsAsync: () => mockAskLibrary(),
  getMediaLibraryPermissionsAsync: () => mockLibraryAccess(),
  launchCameraAsync: (...args: unknown[]) => mockCamera(...args),
  launchImageLibraryAsync: (...args: unknown[]) => mockLibrary(...args),
}));
jest.mock("expo-file-system/legacy", () => ({
  cacheDirectory: "file:///cache/",
  FileSystemUploadType: { BINARY_CONTENT: "binary" },
  FileSystemSessionType: { BACKGROUND: 0, FOREGROUND: 1 },
  uploadAsync: (...args: unknown[]) => mockUpload(...args),
  getInfoAsync: (...args: unknown[]) => mockInfo(...args),
}));
jest.mock("expo-sharing", () => ({}));
jest.mock("../src/lib/auth", () => ({
  freshAccessToken: async () => "session",
}));
jest.mock("../src/lib/config", () => ({
  runtimeConfig: () => ({ apiBaseUrl: "https://finance.test" }),
}));
jest.mock("../src/lib/workspace", () => ({ activeTenantId: () => "tenant-a" }));

import {
  CaptureDenied,
  DocumentTooLarge,
  MAX_UPLOAD_BYTES,
  PHOTO_QUALITY,
  PhotoUnreadable,
  choosePhoto,
  pickFrom,
  takePhoto,
  uploadDocument,
} from "../src/lib/documents";

const NOW = new Date(2026, 11, 25, 10, 42, 33);
const granted = { granted: true, canAskAgain: true };
const shot = (asset: Record<string, unknown>) => ({
  canceled: false,
  assets: [{ uri: "file:///cache/shot.jpg", mimeType: "image/jpeg", ...asset }],
});

/** What the re-encoder writes: a different file, with no metadata in it. */
const CLEAN = "file:///cache/ImageManipulator/clean.jpg";

beforeEach(() => {
  jest.clearAllMocks();
  mockReencode.mockImplementation(async () => ({
    uri: CLEAN,
    width: 3000,
    height: 2000,
  }));
  mockAskCamera.mockResolvedValue(granted);
  mockLibraryAccess.mockResolvedValue(granted);
  mockInfo.mockResolvedValue({ exists: true, size: 1200 });
  mockUpload.mockResolvedValue({
    status: 200,
    body: JSON.stringify({ object: { id: "m1" } }),
  });
});

describe("taking a photo of a document", () => {
  it("asks for the camera at the moment of use, then names the photo", async () => {
    mockCamera.mockResolvedValue(shot({ fileName: null, fileSize: 800_000 }));
    const photo = await takePhoto(NOW);
    expect(mockAskCamera).toHaveBeenCalledTimes(1);
    expect(photo).toEqual({
      uri: "file:///cache/shot.jpg",
      name: "photo-20261225-104233.jpg",
      mimeType: "image/jpeg",
      size: 800_000,
    });
  });

  it("takes one still image as a compressed JPEG, without location data", async () => {
    mockCamera.mockResolvedValue(shot({}));
    await takePhoto(NOW);
    expect(mockCamera).toHaveBeenCalledWith(
      expect.objectContaining({
        mediaTypes: ["images"],
        // Compressed once, when it is re-encoded.
        quality: 1,
        exif: false,
        allowsMultipleSelection: false,
        preferredAssetRepresentationMode: "compatible",
      }),
    );
    expect(PHOTO_QUALITY).toBeGreaterThanOrEqual(0.6);
    expect(PHOTO_QUALITY).toBeLessThan(1);
  });

  it("does not open the camera when it was refused, and says whether it can ask again", async () => {
    mockAskCamera.mockResolvedValue({ granted: false, canAskAgain: false });
    const refusal = await takePhoto(NOW).catch((error: unknown) => error);
    expect(refusal).toBeInstanceOf(CaptureDenied);
    expect((refusal as CaptureDenied).source).toBe("camera");
    expect((refusal as CaptureDenied).canAskAgain).toBe(false);
    expect((refusal as CaptureDenied).message).toMatch(/Settings/);
    expect(mockCamera).not.toHaveBeenCalled();
  });

  it("is nothing when the person backs out of the camera", async () => {
    mockCamera.mockResolvedValue({ canceled: true, assets: null });
    expect(await takePhoto(NOW)).toBeNull();
  });
});

describe("choosing from the photo library", () => {
  it("opens the system picker without asking for the whole library", async () => {
    mockLibrary.mockResolvedValue(
      shot({ fileName: "IMG_0042.JPG", fileSize: 2_000_000 }),
    );
    expect(await choosePhoto(NOW)).toEqual({
      uri: "file:///cache/shot.jpg",
      name: "IMG_0042.JPG",
      mimeType: "image/jpeg",
      size: 2_000_000,
    });
    expect(mockAskLibrary).not.toHaveBeenCalled();
    expect(mockLibrary).toHaveBeenCalledWith(
      expect.objectContaining({ mediaTypes: ["images"], exif: false }),
    );
  });

  it("names a refusal where the device does require access", async () => {
    mockLibrary.mockRejectedValue(new Error("Missing permission"));
    mockLibraryAccess.mockResolvedValue({ granted: false, canAskAgain: true });
    const refusal = await choosePhoto(NOW).catch((error: unknown) => error);
    expect(refusal).toBeInstanceOf(CaptureDenied);
    expect((refusal as CaptureDenied).source).toBe("library");
  });

  it("passes on a failure that is not about access", async () => {
    mockLibrary.mockRejectedValue(new Error("picker crashed"));
    await expect(choosePhoto(NOW)).rejects.toThrow("picker crashed");
  });
});

describe("the 25 MiB limit", () => {
  it("refuses a photo that is still over the limit once re-encoded", async () => {
    mockCamera.mockResolvedValue(shot({ fileSize: 900_000 }));
    mockInfo.mockResolvedValue({ exists: true, size: MAX_UPLOAD_BYTES + 1 });
    await expect(pickFrom("camera")).rejects.toBeInstanceOf(DocumentTooLarge);
  });

  it("measures the re-encoded photo, not the larger original", async () => {
    mockCamera.mockResolvedValue(shot({ fileSize: MAX_UPLOAD_BYTES * 2 }));
    mockInfo.mockResolvedValue({ exists: true, size: 1_400_000 });
    expect((await pickFrom("camera"))?.size).toBe(1_400_000);
  });

  it("lets a file of exactly the limit through", async () => {
    mockFiles.mockResolvedValue({
      canceled: false,
      assets: [
        { uri: "file:///doc.pdf", name: "doc.pdf", size: MAX_UPLOAD_BYTES },
      ],
    });
    expect((await pickFrom("files"))?.name).toBe("doc.pdf");
  });

  it("measures the file on disk when the picker gave no size, and sends nothing over the limit", async () => {
    mockInfo.mockResolvedValue({ exists: true, size: MAX_UPLOAD_BYTES + 5 });
    await expect(
      uploadDocument({ uri: "file:///big.pdf", name: "big.pdf" }),
    ).rejects.toThrow("larger than 25 MB");
    expect(mockUpload).not.toHaveBeenCalled();
  });

  it("uploads a photo the same way as a picked file", async () => {
    mockCamera.mockResolvedValue(shot({ fileName: null, fileSize: 900_000 }));
    const photo = await pickFrom("camera");
    await uploadDocument(photo!);
    expect(mockUpload).toHaveBeenCalledWith(
      "https://finance.test/api/v1/media",
      CLEAN,
      expect.objectContaining({
        httpMethod: "POST",
        headers: expect.objectContaining({
          "content-type": "image/jpeg",
          "x-filename": expect.stringMatching(/^photo-\d{8}-\d{6}\.jpg$/),
          authorization: "Bearer session",
          "x-tenant-id": "tenant-a",
        }),
      }),
    );
  });

  it("leaves the decision to the server when the size cannot be read", async () => {
    mockInfo.mockRejectedValue(new Error("no such file"));
    await uploadDocument({ uri: "file:///x.pdf", name: "x.pdf" });
    expect(mockUpload).toHaveBeenCalledTimes(1);
  });
});

describe("where a photo was taken never leaves the phone", () => {
  const sent = () => ({
    uri: mockUpload.mock.calls[0][1] as string,
    headers: mockUpload.mock.calls[0][2].headers as Record<string, string>,
  });

  it.each(["camera", "library"] as const)(
    "uploads the re-encoded file of a photo from the %s, never the original",
    async (source) => {
      const original = shot({ fileName: "IMG_0042.JPG" });
      mockCamera.mockResolvedValue(original);
      mockLibrary.mockResolvedValue(original);
      await uploadDocument((await pickFrom(source))!);
      expect(mockReencode).toHaveBeenCalledTimes(1);
      expect(mockReencode).toHaveBeenCalledWith("file:///cache/shot.jpg", [], {
        format: "jpeg",
        compress: PHOTO_QUALITY,
      });
      expect(sent().uri).toBe(CLEAN);
      expect(sent().headers["x-filename"]).toBe("IMG_0042.JPG");
    },
  );

  it("does the same for a photo chosen through Files", async () => {
    mockFiles.mockResolvedValue({
      canceled: false,
      assets: [{ uri: "file:///scan.jpeg", name: "scan.jpeg" }],
    });
    await uploadDocument((await pickFrom("files"))!);
    expect(sent().uri).toBe(CLEAN);
  });

  it("does it at upload for a document that skipped the pickers", async () => {
    await uploadDocument({ uri: "file:///old.jpg", name: "old.jpg" });
    expect(mockReencode).toHaveBeenCalledTimes(1);
    expect(sent().uri).toBe(CLEAN);
  });

  it("turns HEIC into JPEG, with the name and type to match", async () => {
    await uploadDocument({
      uri: "file:///a.heic",
      name: "Lunch.HEIC",
      mimeType: "image/heic",
    });
    expect(sent().headers).toMatchObject({
      "content-type": "image/jpeg",
      "x-filename": "Lunch.jpg",
    });
  });

  it("keeps a PNG a PNG", async () => {
    await uploadDocument({ uri: "file:///a.png", name: "a.png" });
    expect(mockReencode.mock.calls[0][2]).toEqual({ format: "png" });
    expect(sent().headers["content-type"]).toBe("image/png");
  });

  it("leaves documents that are not photos exactly as they were", async () => {
    await uploadDocument({ uri: "file:///bill.pdf", name: "bill.pdf" });
    await uploadDocument({ uri: "file:///gstr.json", name: "gstr.json" });
    expect(mockReencode).not.toHaveBeenCalled();
    expect(sent().uri).toBe("file:///bill.pdf");
  });

  it("sends nothing when the photo cannot be re-encoded", async () => {
    mockReencode.mockRejectedValue(new Error("decode"));
    await expect(
      uploadDocument({ uri: "file:///x.jpg", name: "x.jpg" }),
    ).rejects.toBeInstanceOf(PhotoUnreadable);
    expect(mockUpload).not.toHaveBeenCalled();
  });

  it("fails now when there is no connection, and never sends itself later", async () => {
    // iOS keeps a background upload and retries it until it gets through.
    await uploadDocument({ uri: "file:///bill.pdf", name: "bill.pdf" });
    expect(mockUpload.mock.calls[0][2]).toMatchObject({ sessionType: 1 });

    mockUpload.mockRejectedValue(new Error("The Internet connection is off"));
    await expect(
      uploadDocument({ uri: "file:///bill.pdf", name: "bill.pdf" }),
    ).rejects.toMatchObject({ kind: "network", status: 0 });
  });

  it("says which status refused an upload", async () => {
    mockUpload.mockResolvedValue({ status: 503, body: "" });
    await expect(
      uploadDocument({ uri: "file:///bill.pdf", name: "bill.pdf" }),
    ).rejects.toMatchObject({
      kind: "server",
      status: 503,
      message: "Upload failed (503)",
    });
  });
});
