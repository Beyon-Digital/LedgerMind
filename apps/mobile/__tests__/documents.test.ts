const mockDownload = jest.fn();
const mockUpload = jest.fn();
const mockMove = jest.fn();
const mockShare = jest.fn();
jest.mock("expo-document-picker", () => ({ getDocumentAsync: jest.fn() }));
// A photo is drawn again before it is sent; here the new file is the same one.
jest.mock("expo-image-manipulator", () => ({
  SaveFormat: { JPEG: "jpeg", PNG: "png", WEBP: "webp" },
  manipulateAsync: async (uri: string) => ({ uri }),
}));
jest.mock("expo-file-system/legacy", () => ({
  cacheDirectory: "file:///cache/",
  FileSystemUploadType: { BINARY_CONTENT: "binary" },
  FileSystemSessionType: { BACKGROUND: 0, FOREGROUND: 1 },
  downloadAsync: (...args: unknown[]) => mockDownload(...args),
  uploadAsync: (...args: unknown[]) => mockUpload(...args),
  moveAsync: (...args: unknown[]) => mockMove(...args),
}));
jest.mock("expo-sharing", () => ({
  isAvailableAsync: async () => true,
  shareAsync: (...args: unknown[]) => mockShare(...args),
}));
jest.mock("../src/lib/auth", () => ({
  freshAccessToken: async () => "session",
}));
jest.mock("../src/lib/config", () => ({
  runtimeConfig: () => ({ apiBaseUrl: "https://finance.test" }),
}));
jest.mock("../src/lib/workspace", () => ({ activeTenantId: () => "tenant-a" }));

import { shareStoredDocument, uploadDocument } from "../src/lib/documents";

const MEDIA = "11111111-1111-1111-1111-111111111111";
beforeEach(() => {
  jest.clearAllMocks();
  mockDownload.mockImplementation(async (_url: string, uri: string) => ({
    uri,
    status: 200,
    headers: {
      "Content-Type": "application/octet-stream",
      "Content-Disposition": 'attachment; filename="../../scan.PNG"',
    },
  }));
  mockUpload.mockResolvedValue({
    status: 200,
    body: JSON.stringify({ object: { id: MEDIA } }),
  });
  mockMove.mockResolvedValue(undefined);
  mockShare.mockResolvedValue(undefined);
});

it("shares a generic-MIME source using its known extension while keeping the cache path UUID based", async () => {
  await shareStoredDocument(MEDIA);
  const source = mockDownload.mock.calls[0][1] as string;
  expect(source).toMatch(
    new RegExp(`^file:///cache/document-${MEDIA}-[0-9]+-[0-9]+$`),
  );
  expect(mockMove).toHaveBeenCalledWith({ from: source, to: `${source}.png` });
  expect(mockShare).toHaveBeenCalledWith(`${source}.png`, {
    mimeType: "image/png",
  });
  expect(source).not.toContain("scan");
  expect(mockDownload.mock.calls[0][2]).toEqual({
    headers: { authorization: "Bearer session", "x-tenant-id": "tenant-a" },
    // It fails now without a connection, rather than waiting for one.
    sessionType: 1,
  });
});

it("preserves explicit unsupported MIME and shares without inventing a file extension", async () => {
  mockDownload.mockImplementation(async (_url: string, uri: string) => ({
    uri,
    status: 200,
    headers: {
      "content-type": "text/plain",
      "content-disposition": 'attachment; filename="named.pdf"',
    },
  }));
  await shareStoredDocument(MEDIA);
  expect(mockMove).not.toHaveBeenCalled();
  expect(mockShare).toHaveBeenCalledWith(mockDownload.mock.calls[0][1], {
    mimeType: "text/plain",
  });
});

it("infers native picker MIME without changing authorization or tenant headers", async () => {
  await uploadDocument({ uri: "file:///picked", name: "scan.PNG" });
  expect(mockUpload.mock.calls[0][2]).toMatchObject({
    headers: {
      "content-type": "image/png",
      "x-filename": "scan.PNG",
      authorization: "Bearer session",
      "x-tenant-id": "tenant-a",
    },
  });
});

it("rejects unsafe media identifiers before creating a cache path", async () => {
  await expect(shareStoredDocument("../../outside")).rejects.toThrow(
    "id is invalid",
  );
  expect(mockDownload).not.toHaveBeenCalled();
});
