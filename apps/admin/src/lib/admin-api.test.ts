import { ApiError } from "@finops/api-client";
import { describe, expect, it, vi } from "vitest";

import { configureApi } from "@/app/App";

import { adminApi, errorMessage } from "./admin-api";

describe("errorMessage", () => {
  it("says the API is unreachable only for a transport failure (status 0)", () => {
    const transport = new ApiError(0, "network", "Failed to fetch");
    expect(errorMessage(transport)).toMatch(/unreachable/i);
  });

  it("shows the server's reason for a 422 even though the shared client files it as 'network'", () => {
    // errorKind() has no case for 422, so the shared client reports kind "network".
    const rejected = new ApiError(
      422,
      "network",
      "azure_openai requires an endpoint (422)",
      "INVALID",
    );
    const text = errorMessage(rejected);
    expect(text).toBe("azure_openai requires an endpoint");
    expect(text).not.toMatch(/unreachable/i);
  });

  it("falls back to the status when the server sent no message", () => {
    expect(errorMessage(new ApiError(422, "network", ""))).toBe("Request failed (422).");
  });

  it("keeps the message for ordinary HTTP error kinds", () => {
    expect(errorMessage(new ApiError(409, "conflict", "tenant is not active (409)"))).toBe(
      "tenant is not active",
    );
  });
});

describe("tenantAiUsage", () => {
  it("URL-encodes the tenant id and passes the range as days", async () => {
    const fetchImpl = vi.fn(
      async () =>
        new Response(JSON.stringify({ tenant_id: "a/b c", range_days: 7 }), {
          status: 200,
          headers: { "content-type": "application/json" },
        }),
    );
    configureApi(fetchImpl as unknown as typeof fetch);
    await adminApi.tenantAiUsage("a/b c", 7);
    expect(fetchImpl).toHaveBeenCalledTimes(1);
    const url = new URL(String((fetchImpl.mock.calls[0] as unknown[])[0]));
    expect(url.pathname).toBe("/api/v2/admin/tenants/a%2Fb%20c/ai-usage");
    expect(url.searchParams.get("days")).toBe("7");
  });
});
