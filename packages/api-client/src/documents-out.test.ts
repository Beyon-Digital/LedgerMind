import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  documentsOutApi,
  documentsOutReason,
  publicDocumentApi,
} from "./documents-out";
import { configureClientEnvironment, resetClientEnvironment } from "./env";

const fetcher = vi.fn();

function sent(call: number) {
  const [url, init] = fetcher.mock.calls[call] as [string, RequestInit];
  const body = init.body ? JSON.parse(init.body as string) : null;
  return { path: url.replace("https://ledger.example", ""), init, body };
}

function done(result: unknown) {
  return Response.json({
    state: "SUCCEEDED",
    receipt: { state: "SUCCEEDED", result },
  });
}

beforeEach(() => {
  fetcher.mockReset();
  configureClientEnvironment({
    apiBaseUrl: "https://ledger.example",
    getTenantId: () => "tenant-a",
    getAccessToken: () => "access",
    fetchImpl: fetcher,
  });
});
afterEach(resetClientEnvironment);

describe("sending a document", () => {
  it("uses the stored address and one purpose until it is sent again", async () => {
    fetcher.mockImplementation(async () => done({ intent_id: "i" }));
    await documentsOutApi.send({ headerId: "h" }, "key-1");
    await documentsOutApi.send({ headerId: "h", again: 2 }, "key-2");
    expect(sent(0).path).toBe(
      "/api/v2/finance/commands/document_delivery.dispatch",
    );
    expect(sent(0).body).toEqual({
      idempotency_key: "key-1",
      payload: {
        header_id: "h",
        channel: "EMAIL",
        recipient_channel_id: null,
        locale: null,
        purpose: null,
      },
    });
    expect(sent(1).body.payload.purpose).toBe("RESEND-2");
  });

  it("freezes an older document's details once, then draws its PDF", async () => {
    fetcher
      .mockResolvedValueOnce(
        Response.json(
          {
            error: {
              code: "FEATURE_UNAVAILABLE",
              reason: "presentation_not_captured",
            },
          },
          { status: 409 },
        ),
      )
      .mockResolvedValueOnce(done({}))
      .mockResolvedValueOnce(new Response("%PDF-1.7"));
    const file = await documentsOutApi.documentPdf("h");
    expect(await file.text()).toBe("%PDF-1.7");
    expect(sent(1).body.payload).toEqual({ header_id: "h" });
    expect(sent(2).path).toBe(sent(0).path);
  });

  it("does not retry a PDF that fails for another reason", async () => {
    fetcher.mockResolvedValue(new Response("", { status: 403 }));
    await expect(documentsOutApi.documentPdf("h")).rejects.toThrow();
    expect(fetcher).toHaveBeenCalledOnce();
  });
});

describe("links", () => {
  it("returns the new link's address from the list", async () => {
    fetcher
      .mockResolvedValueOnce(done({ link_id: "new" }))
      .mockResolvedValueOnce(
        Response.json({
          ok: true,
          data: {
            items: [
              { link_id: "old", url: null },
              { link_id: "new", url: "https://books.example/d/t" },
            ],
          },
        }),
      );
    const link = await documentsOutApi.createLink({ header_id: "h" }, 30, "k");
    expect(link.url).toBe("https://books.example/d/t");
    expect(sent(1).path).toBe(
      "/api/v2/finance/reads/commercial/list_document_links?header_id=h",
    );
  });
});

describe("the customer page", () => {
  it("sends no sign-in, no workspace and no cookies", async () => {
    const plain = vi
      .fn()
      .mockResolvedValue(Response.json({ ok: true, data: { payment: null } }));
    const found = await publicDocumentApi.get(
      "https://api.example",
      "a/b",
      plain,
    );
    expect(found).toEqual({ ok: true, data: { payment: null } });
    const [url, init] = plain.mock.calls[0] as [string, RequestInit];
    expect(url).toBe("https://api.example/api/v2/public/documents/a%2Fb");
    expect(init.credentials).toBe("omit");
    expect(init.headers).toBeUndefined();
  });

  it("names each way a link can fail", async () => {
    const answer = async (status: number) => {
      const plain = vi.fn().mockResolvedValue(new Response("", { status }));
      return publicDocumentApi.get("", "t", plain);
    };
    expect(await answer(404)).toEqual({ ok: false, failure: "closed" });
    expect(await answer(429)).toEqual({ ok: false, failure: "busy" });
    expect(await answer(503)).toEqual({ ok: false, failure: "unavailable" });
    const offline = vi.fn().mockRejectedValue(new TypeError("offline"));
    expect(await publicDocumentApi.get("", "t", offline)).toEqual({
      ok: false,
      failure: "unavailable",
    });
  });

  it("stops reminders with a POST", async () => {
    const plain = vi
      .fn()
      .mockResolvedValue(
        Response.json({ ok: true, data: { reminders: "STOPPED" } }),
      );
    await publicDocumentApi.stopReminders("", "t", plain);
    const [url, init] = plain.mock.calls[0] as [string, RequestInit];
    expect(url).toBe("/api/v2/public/documents/t/stop-reminders");
    expect(init.method).toBe("POST");
  });
});

describe("recurring invoices", () => {
  it("saves the lines as the first version, from the start date", async () => {
    fetcher
      .mockResolvedValueOnce(done({ template: { template_id: "t" } }))
      .mockResolvedValueOnce(done({}));
    const lines = [{ description: "Care", quantity: "1", unit_price: "500" }];
    await documentsOutApi.createRecurringInvoice(
      {
        code: "CARE",
        book_id: "b",
        party_id: "p",
        currency: "INR",
        frequency: "MONTHLY",
        start_date: "2027-01-01",
        lines,
      },
      "k",
    );
    expect(sent(0).body.payload).toMatchObject({
      generation_mode: "DRAFT",
      document_kind: "INVOICE",
    });
    expect(sent(1).body).toEqual({
      idempotency_key: "k-lines",
      payload: {
        template_id: "t",
        effective_from: "2027-01-01",
        spec: { kind: "FIXED", lines },
      },
    });
  });
});

describe("reasons in words", () => {
  it("reads codes with a prefix or detail and never shows a raw code", () => {
    expect(documentsOutReason("send_failed:recipient_missing")).toBe(
      "This customer has no email address.",
    );
    expect(documentsOutReason("recipient_invalid:domain")).toBe(
      "The email address is not valid.",
    );
    expect(documentsOutReason("something_new")).toBe("It could not be sent.");
    expect(documentsOutReason(null)).toBe("");
  });
});
