import { ApiError } from "@finops/api-client";
import { describe, expect, it } from "vitest";

import { errorMessage } from "./admin-api";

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
