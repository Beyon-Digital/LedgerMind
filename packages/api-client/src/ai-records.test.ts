import { afterEach, describe, expect, it, vi } from "vitest";

import { aiRecords } from "./ai-records";
import { configureClientEnvironment, resetClientEnvironment } from "./env";

function serve(response: Response) {
  const fetchMock = vi.fn().mockResolvedValue(response);
  configureClientEnvironment({
    apiBaseUrl: "http://test.local",
    getAccessToken: () => "t",
    getTenantId: () => "tenant-1",
    fetchImpl: fetchMock as unknown as typeof fetch,
  });
  return fetchMock;
}

const json = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });

afterEach(resetClientEnvironment);

describe("AI records client", () => {
  it("leaves out filters that are not set", async () => {
    const mock = serve(json({ items: [], next_cursor: null, everyone: false }));
    await aiRecords.list({ purpose: "chat", user_id: undefined, limit: 50 });
    expect(mock.mock.calls[0]![0]).toBe(
      "http://test.local/api/v2/ai-activity?purpose=chat&limit=50",
    );
  });

  it("reads an export part as text with the cursor from its header", async () => {
    serve(new Response('{"id":"a"}\n', { headers: { "x-next-cursor": "c1" } }));
    expect(await aiRecords.exportPart({})).toEqual({
      text: '{"id":"a"}\n',
      next_cursor: "c1",
    });
  });

  it("sends null to follow the platform's period, and the reason of a report", async () => {
    const mock = serve(
      json({ days: 365, own_days: null, platform_days: 365, min_days: 90 }),
    );
    await aiRecords.setRetention(null);
    expect(mock.mock.calls[0]![1]).toMatchObject({
      method: "PUT",
      body: '{"days":null}',
    });
    mock.mockResolvedValue(json({ report_id: "r" }, 201));
    await aiRecords.report("a/b", "Wrong");
    expect(mock.mock.calls[1]![0]).toBe(
      "http://test.local/api/v2/ai-activity/a%2Fb/report",
    );
  });

  it("passes on the server's refusal", async () => {
    serve(
      json({ error: { code: "NOT_FOUND", message: "record not found" } }, 404),
    );
    await expect(aiRecords.get("x")).rejects.toMatchObject({ status: 404 });
  });
});
