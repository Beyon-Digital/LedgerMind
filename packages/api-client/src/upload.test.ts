import { afterEach, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "./env";
import {
  documentContentType,
  documentFileExtension,
  downloadRaw,
  rawUpload,
} from "./upload";

afterEach(() => resetClientEnvironment());

it("infers only known PDF/image extensions for absent or generic MIME and preserves explicit types", () => {
  expect(documentContentType("Invoice.PDF", "")).toBe("application/pdf");
  expect(documentContentType("scan.PNG", undefined)).toBe("image/png");
  expect(documentContentType("scan.jpeg", "application/octet-stream")).toBe(
    "image/jpeg",
  );
  expect(
    documentContentType(
      "scan.webp",
      "application/octet-stream; charset=binary",
    ),
  ).toBe("image/webp");
  expect(documentContentType("scan.gif")).toBe("image/gif");
  expect(documentContentType("scan.bmp")).toBe("image/bmp");
  expect(documentContentType("scan.tiff")).toBe("image/tiff");
  expect(documentContentType("unknown.exe")).toBe("application/octet-stream");
  expect(documentContentType("unknown.constructor")).toBe(
    "application/octet-stream",
  );
  expect(documentContentType("named.pdf", "text/plain")).toBe("text/plain");
  expect(documentContentType("named.png", "image/jpeg")).toBe("image/jpeg");
  expect(documentFileExtension("Application/PDF; version=1.7")).toBe(".pdf");
  expect(documentFileExtension("image/jpeg")).toBe(".jpg");
  expect(documentFileExtension("image/png")).toBe(".png");
  expect(documentFileExtension("application/octet-stream")).toBe("");
  expect(documentFileExtension("text/plain")).toBe("");
  expect(documentFileExtension("constructor")).toBe("");
});

it("uploads a picker image with inferred MIME when its metadata is generic", async () => {
  const fetchImpl = vi.fn(async (_url: unknown, init: RequestInit = {}) => {
    expect(new Headers(init.headers).get("content-type")).toBe("image/png");
    return new Response(JSON.stringify({ object: { id: "media" } }), {
      status: 200,
    });
  });
  configureClientEnvironment({
    apiBaseUrl: "https://example.invalid",
    getAccessToken: () => "test",
    getTenantId: () => "a",
    fetchImpl,
  });
  await expect(
    rawUpload({
      name: "scan.PNG",
      contentType: "application/octet-stream",
      body: new Blob(["image"]),
    }),
  ).resolves.toMatchObject({ id: "media" });
});

it("restores source preview MIME from the response filename without changing bytes", async () => {
  configureClientEnvironment({
    apiBaseUrl: "https://example.invalid",
    getAccessToken: () => "test",
    getTenantId: () => "a",
    fetchImpl: vi.fn(
      async () =>
        new Response("%PDF-source", {
          status: 200,
          headers: {
            "content-type": "application/octet-stream",
            "content-disposition": 'attachment; filename="Statement.PDF"',
          },
        }),
    ),
  });
  const source = await downloadRaw("media");
  expect(source.name).toBe("Statement.PDF");
  expect(source.contentType).toBe("application/pdf");
  expect(new TextDecoder().decode(source.bytes)).toBe("%PDF-source");
});
