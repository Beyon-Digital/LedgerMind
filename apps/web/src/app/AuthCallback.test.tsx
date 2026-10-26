import { StrictMode } from "react";
import { render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const auth = vi.hoisted(() => ({
  authConfigured: vi.fn(() => true),
  beginSignIn: vi.fn(async () => undefined),
  bootstrapLocalSession: vi.fn(async () => undefined),
  consumeCallback: vi.fn<() => { code: string; state: string; verifier: string } | null>(),
  consumeAuthIntent: vi.fn<() => string | null>(),
  completeCloudConnect: vi.fn(async () => undefined),
  exchangeCallback: vi.fn(async () => undefined),
}));
vi.mock("../lib/auth", () => auth);

import { AuthCallback } from "./AuthScreens";

beforeEach(() => {
  vi.clearAllMocks();
  localStorage.clear();
  sessionStorage.clear();
  auth.consumeCallback.mockReturnValue({
    code: "synthetic-code",
    state: "synthetic-state",
    verifier: "synthetic-verifier",
  });
  auth.consumeAuthIntent.mockReturnValue(null);
});
afterEach(() => {
  localStorage.clear();
  sessionStorage.clear();
  window.history.replaceState({}, "", "/");
});

describe("main auth callback presentation", () => {
  it("completes one PKCE exchange across StrictMode remounts and honors the existing return path", async () => {
    window.history.replaceState({}, "", "/auth/callback?code=synthetic-normal");
    sessionStorage.setItem("ledgermind.after_sign_in", "/app/tools/accounting");
    render(
      <StrictMode>
        <AuthCallback />
      </StrictMode>,
    );
    await waitFor(() => expect(window.location.pathname).toBe("/app/tools/accounting"));
    expect(auth.exchangeCallback).toHaveBeenCalledTimes(1);
    expect(auth.exchangeCallback).toHaveBeenCalledWith("synthetic-code", "synthetic-verifier");
    expect(auth.completeCloudConnect).not.toHaveBeenCalled();
  });

  it("routes a cloud intent through main's connect API without exchanging the local bearer", async () => {
    window.history.replaceState({}, "", "/auth/callback?code=synthetic-cloud");
    localStorage.setItem("ledgermind.access_token", "synthetic-local-bearer");
    auth.consumeAuthIntent.mockReturnValue("cloud");
    render(
      <StrictMode>
        <AuthCallback />
      </StrictMode>,
    );
    await waitFor(() => expect(window.location.pathname).toBe("/app/settings"));
    expect(auth.completeCloudConnect).toHaveBeenCalledTimes(1);
    expect(auth.exchangeCallback).not.toHaveBeenCalled();
    expect(localStorage.getItem("ledgermind.access_token")).toBe("synthetic-local-bearer");
  });

  it("shows an incomplete callback without sending any token exchange", async () => {
    window.history.replaceState({}, "", "/auth/callback?code=synthetic-invalid");
    auth.consumeCallback.mockReturnValue(null);
    render(
      <StrictMode>
        <AuthCallback />
      </StrictMode>,
    );
    await screen.findByText("This sign-in link is incomplete or expired.");
    expect(auth.completeCloudConnect).not.toHaveBeenCalled();
    expect(auth.exchangeCallback).not.toHaveBeenCalled();
  });
});
