const mockUpload = jest.fn();
const mockInfo = jest.fn();
const mockCamera = jest.fn();
const mockLibrary = jest.fn();
const mockAskCamera = jest.fn();
const mockLibraryAccess = jest.fn();
const mockAskLibrary = jest.fn();
const mockFiles = jest.fn();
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

beforeEach(() => {
  jest.clearAllMocks();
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
        quality: PHOTO_QUALITY,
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
  it("refuses a photo over the limit before it is handed to a screen", async () => {
    mockCamera.mockResolvedValue(shot({ fileSize: MAX_UPLOAD_BYTES + 1 }));
    await expect(pickFrom("camera")).rejects.toBeInstanceOf(DocumentTooLarge);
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
      "file:///cache/shot.jpg",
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
