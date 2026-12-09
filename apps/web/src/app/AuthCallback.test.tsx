import { StrictMode } from "react";
import { render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { readSessionAccessToken } from "../lib/auth-session";
import { protectedForTest } from "../lib/session-vault.fake";
import { AuthCallback } from "./AuthScreens";

// Encryption has its own tests; the callback tests only need a verifier that opens.
vi.mock("../lib/session-vault", () => import("../lib/session-vault.fake"));

function syntheticAccessToken(): string {
  const encode = (value: object) =>
    btoa(JSON.stringify(value)).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
  // Parsing fixture only; the API verifies actual RS256 signatures.
  return `${encode({ alg: "RS256", typ: "JWT", kid: "synthetic" })}.${encode({
    iss: "https://identity.example",
    aud: "studio-api",
    type: "access",
    sub: "10000000-0000-4000-8000-000000000001",
    exp: Math.floor(Date.now() / 1000) + 900,
  })}.${btoa("synthetic-signature").replace(/=+$/, "")}`;
}

beforeEach(() => {
  localStorage.clear();
  sessionStorage.clear();
  window.__LEDGERMIND_CONFIG__ = {
    authIssuerUrl: "https://identity.example",
    authClientId: "studio-web",
    authAudience: "studio-api",
  };
  sessionStorage.setItem(
    "ledgermind.pkce_verifier",
    protectedForTest("synthetic-verifier", "ledgermind.pkce_verifier"),
  );
  sessionStorage.setItem("ledgermind.oauth_state", "synthetic-state");
  sessionStorage.setItem("ledgermind.oauth_started", String(Date.now()));
});

afterEach(() => {
  vi.unstubAllGlobals();
  localStorage.clear();
  sessionStorage.clear();
  window.__LEDGERMIND_CONFIG__ = undefined;
  window.history.replaceState({}, "", "/");
});

describe("rebased auth callback presentation", () => {
  it("completes one PKCE exchange across StrictMode remounts and consumes the return path", async () => {
    window.history.replaceState({}, "", "/auth/callback?code=studio-normal&state=synthetic-state");
    sessionStorage.setItem("ledgermind.after_sign_in", "/app/tools/accounting");
    const token = syntheticAccessToken();
    const fetcher = vi
      .fn()
      .mockResolvedValue(
        Response.json({ access_token: token, token_type: "Bearer", expires_in: 900 }),
      );
    vi.stubGlobal("fetch", fetcher);
    render(
      <StrictMode>
        <AuthCallback />
      </StrictMode>,
    );
    await waitFor(() => expect(window.location.pathname).toBe("/app/tools/accounting"));
    expect(fetcher).toHaveBeenCalledTimes(1);
    expect(fetcher).toHaveBeenCalledWith(
      "https://identity.example/oauth/token",
      expect.objectContaining({ method: "POST" }),
    );
    // The session is kept sealed; the token is not copied out in the clear.
    expect(localStorage.getItem("ledgermind.access_token")).toBeNull();
    expect(readSessionAccessToken()).toBe(token);
    expect(sessionStorage.getItem("ledgermind.after_sign_in")).toBeNull();
  });

  it("connects a cloud intent through main's API while keeping the local bearer", async () => {
    window.history.replaceState({}, "", "/auth/callback?code=studio-cloud&state=synthetic-state");
    localStorage.setItem("ledgermind.access_token", "synthetic-local-bearer");
    sessionStorage.setItem("ledgermind.auth_intent", "cloud");
    const fetcher = vi
      .fn()
      .mockResolvedValueOnce(Response.json({ access_token: "synthetic-cloud-token" }))
      .mockResolvedValueOnce(Response.json({ connected: true }));
    vi.stubGlobal("fetch", fetcher);
    render(
      <StrictMode>
        <AuthCallback />
      </StrictMode>,
    );
    await waitFor(() => expect(window.location.pathname).toBe("/app/settings"));
    expect(fetcher).toHaveBeenCalledTimes(2);
    expect(fetcher).toHaveBeenNthCalledWith(
      2,
      "/api/v1/local/cloud/connect",
      expect.objectContaining({
        headers: expect.objectContaining({ authorization: "Bearer synthetic-local-bearer" }),
      }),
    );
    expect(localStorage.getItem("ledgermind.access_token")).toBe("synthetic-local-bearer");
  });

  it("explains an incomplete callback without sending any token exchange", async () => {
    window.history.replaceState({}, "", "/auth/callback?code=studio-invalid");
    const fetcher = vi.fn();
    vi.stubGlobal("fetch", fetcher);
    render(
      <StrictMode>
        <AuthCallback />
      </StrictMode>,
    );
    await screen.findByText(/This sign-in link is incomplete or expired/);
    expect(fetcher).not.toHaveBeenCalled();
  });
});
