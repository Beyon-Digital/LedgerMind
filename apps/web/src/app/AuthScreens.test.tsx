import { StrictMode } from "react";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { financeV2Api } from "@finops/api-client";

const mocks = vi.hoisted(() => ({ navigate: vi.fn() }));
vi.mock("../lib/router", async (original) => ({
  ...(await original<typeof import("../lib/router")>()),
  navigate: mocks.navigate,
}));

import { protectedForTest } from "../lib/session-vault.fake";
import { AuthCallback, Marketing, Onboarding, SignInGate, SignInPage } from "./AuthScreens";

// Encryption has its own tests; the callback tests only need a verifier that opens.
vi.mock("../lib/session-vault", () => import("../lib/session-vault.fake"));

function syntheticAccessToken(): string {
  const encode = (value: object) =>
    btoa(JSON.stringify(value)).replaceAll("+", "-").replaceAll("/", "_").replace(/=+$/, "");
  // Parsing fixture only; the API verifies actual RS256 signatures.
  return `${encode({ alg: "RS256", typ: "JWT", kid: "synthetic" })}.${encode({
    iss: "https://identity.example",
    aud: "ledger-api",
    type: "access",
    sub: "10000000-0000-4000-8000-000000000001",
    exp: Math.floor(Date.now() / 1000) + 900,
  })}.${btoa("synthetic-signature").replace(/=+$/, "")}`;
}

afterEach(() => vi.restoreAllMocks());

beforeEach(() => {
  vi.clearAllMocks();
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
  localStorage.clear();
  sessionStorage.clear();
  window.__LEDGERMIND_CONFIG__ = {
    authIssuerUrl: "https://identity.example",
    authClientId: "ledger-web",
    authAudience: "ledger-api",
  };
});

describe("authentication screens", () => {
  it("finishes the shared exchange after StrictMode cleans up its first effect", async () => {
    window.history.replaceState({}, "", "/auth/callback?code=strict-mode&state=expected");
    sessionStorage.setItem(
      "ledgermind.pkce_verifier",
      protectedForTest("verifier", "ledgermind.pkce_verifier"),
    );
    sessionStorage.setItem("ledgermind.oauth_state", "expected");
    sessionStorage.setItem("ledgermind.after_sign_in", "/app/documents?filter=ready");
    let finish!: (response: Response) => void;
    const fetcher = vi.fn().mockImplementation(
      () =>
        new Promise<Response>((resolve) => {
          finish = resolve;
        }),
    );
    vi.stubGlobal("fetch", fetcher);
    render(
      <StrictMode>
        <AuthCallback />
      </StrictMode>,
    );
    // The saved verifier is opened before the code is exchanged.
    await waitFor(() => expect(fetcher).toHaveBeenCalled());
    await act(async () => {
      finish(
        Response.json({
          access_token: syntheticAccessToken(),
          token_type: "Bearer",
          expires_in: 900,
        }),
      );
    });
    await waitFor(() => expect(mocks.navigate).toHaveBeenCalledWith("/app/documents?filter=ready"));
    expect(fetcher).toHaveBeenCalledTimes(1);
    expect(mocks.navigate).toHaveBeenCalledTimes(1);
  });

  it("provides recovery for every callback failure, including provider outages", async () => {
    window.history.replaceState({}, "", "/auth/callback?code=outage&state=expected");
    sessionStorage.setItem(
      "ledgermind.pkce_verifier",
      protectedForTest("verifier", "ledgermind.pkce_verifier"),
    );
    sessionStorage.setItem("ledgermind.oauth_state", "expected");
    vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json({}, { status: 503 })));
    render(<AuthCallback />);
    const retry = await screen.findByRole("button", { name: "Back to sign-in" });
    expect(screen.getByText(/identity provider is unavailable/)).toBeVisible();
    fireEvent.click(retry);
    expect(mocks.navigate).toHaveBeenCalledWith("/app/sign-in");
  });

  it("opens an existing workspace from the landing page without starting a new one", () => {
    render(<Marketing />);
    fireEvent.click(screen.getByRole("button", { name: "Open the workspace" }));
    expect(mocks.navigate).toHaveBeenCalledWith("/app/choose-workspace");
  });

  it("shows configured SSO without advertising email delivery in production", async () => {
    vi.stubEnv("DEV", false);
    const fetcher = vi.fn();
    vi.stubGlobal("fetch", fetcher);
    render(<SignInPage />);
    expect(screen.getByRole("button", { name: "Continue with single sign-on" })).toBeVisible();
    await waitFor(() => expect(screen.queryByRole("status")).not.toBeInTheDocument());
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
    expect(screen.queryByText(/send a one-time code/)).not.toBeInTheDocument();
    expect(fetcher).not.toHaveBeenCalled();
  });

  it("shows a useful error and allows another local connection retry", async () => {
    window.__LEDGERMIND_CONFIG__ = { local: true };
    const fetcher = vi.fn().mockRejectedValue(new Error("Network unavailable"));
    vi.stubGlobal("fetch", fetcher);
    render(<SignInGate />);
    fireEvent.click(screen.getByRole("button", { name: "Retry connection" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("reopen the app");
    const retry = screen.getByRole("button", { name: "Retry connection" });
    expect(retry).toBeEnabled();
    fireEvent.click(retry);
    await waitFor(() => expect(fetcher).toHaveBeenCalledTimes(2));
  });

  it("resumes an interrupted setup operation without provisioning a second workspace", async () => {
    const operation = {
      id: "setup-operation",
      operation: "meta.provision_company",
      requester_identity: "identity",
      idempotency_key: "setup-key",
      request_digest: "digest",
      state: "PENDING",
      completed_steps: [],
      result_organization_id: null,
      result_entity_id: null,
      result_tenant_id: null,
      failure_code: null,
      failure_detail: null,
      created_at: "2026-10-20T12:00:00+00:00",
      completed_at: null,
    };
    const provision = vi.spyOn(financeV2Api, "provisionCompany").mockResolvedValue(operation);
    const progress = vi
      .spyOn(financeV2Api, "provisioningOperation")
      .mockRejectedValueOnce(new Error("Connection lost"))
      .mockResolvedValueOnce({ ...operation, state: "ACTIVE" });
    render(<Onboarding />);
    fireEvent.change(screen.getByRole("textbox", { name: "Business name" }), {
      target: { value: "Studio" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Create workspace" }));
    fireEvent.click(await screen.findByRole("button", { name: "Check setup progress" }));
    await waitFor(() => expect(mocks.navigate).toHaveBeenCalledWith("/app/welcome"));
    expect(provision).toHaveBeenCalledTimes(1);
    expect(progress).toHaveBeenNthCalledWith(2, "setup-operation");
  });
});
