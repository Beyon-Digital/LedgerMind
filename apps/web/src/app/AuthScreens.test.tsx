import { StrictMode } from "react";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { financeV2Api } from "@finops/api-client";

const mocks = vi.hoisted(() => ({ navigate: vi.fn(), assign: vi.fn() }));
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

const RETURN_KEY = "ledgermind.after_sign_in";

/** Follow a started sign-in to the issuer and back, and say where it lands. */
async function signInRoundTrip(): Promise<string> {
  await waitFor(() => expect(mocks.assign).toHaveBeenCalledTimes(1));
  const authorize = new URL(String(mocks.assign.mock.calls[0]?.[0]));
  expect(authorize.origin).toBe("https://identity.example");
  cleanup();
  const bearer = syntheticAccessToken();
  window.history.replaceState(
    {},
    "",
    `/auth/callback?code=${crypto.randomUUID()}&state=${authorize.searchParams.get("state")}`,
  );
  vi.stubGlobal(
    "fetch",
    vi.fn().mockResolvedValue(
      Response.json({
        access_token: bearer,
        token_type: "Bearer",
        expires_in: 900,
      }),
    ),
  );
  render(<AuthCallback />);
  await waitFor(() => expect(mocks.navigate).toHaveBeenCalled());
  expect(mocks.navigate).toHaveBeenCalledTimes(1);
  return String(mocks.navigate.mock.calls[0]?.[0]);
}

describe("the root address", () => {
  beforeEach(() => {
    vi.stubEnv("DEV", false);
    window.history.replaceState({}, "", "/");
    const real = window.location;
    // jsdom cannot leave the page; everything else about the address is real.
    vi.stubGlobal(
      "location",
      new Proxy({} as Location, {
        get: (_, key) =>
          key === "assign" ? mocks.assign : real[key as "href" | "search" | "pathname"],
      }),
    );
  });
  afterEach(() => {
    window.history.replaceState({}, "", "/");
  });

  it("is a sign-in card, not a product page", () => {
    render(<Marketing />);
    expect(screen.getByRole("heading", { name: "Sign in to LedgerMind" })).toBeVisible();
    expect(screen.getAllByRole("heading")).toHaveLength(1);
    expect(screen.getAllByRole("button").map((button) => button.textContent)).toEqual([
      "Continue with single sign-on",
      "Create workspace",
    ]);
  });

  it("keeps the wish to create a workspace through the sign-in round trip", async () => {
    // What the sign-in gate keeps when the same person opens setup directly.
    window.history.replaceState({}, "", "/app/onboarding");
    const gate = render(<SignInGate />);
    fireEvent.click(screen.getByRole("button", { name: "Continue with single sign-on" }));
    await waitFor(() => expect(mocks.assign).toHaveBeenCalledTimes(1));
    const kept = sessionStorage.getItem(RETURN_KEY);
    expect(kept).toBe("/app/onboarding");
    gate.unmount();
    mocks.assign.mockClear();
    sessionStorage.clear();
    window.history.replaceState({}, "", "/");

    render(<Marketing />);
    fireEvent.click(screen.getByRole("button", { name: "Create workspace" }));
    expect(sessionStorage.getItem(RETURN_KEY)).toBe(kept);
    // The workspace choice opens setup for an account that has none
    // (ChooseWorkspacePage.test.tsx).
    expect(await signInRoundTrip()).toBe("/app/choose-workspace");
    expect(sessionStorage.getItem(RETURN_KEY)).toBeNull();
  });

  it("shows the same card at the address the public site links to", () => {
    const { container, unmount } = render(<Marketing />);
    const root = container.innerHTML;
    unmount();
    expect(render(<SignInPage />).container.innerHTML).toBe(root);
  });

  it("signs in without asking for a new workspace", async () => {
    render(<Marketing />);
    fireEvent.click(screen.getByRole("button", { name: "Continue with single sign-on" }));
    expect(sessionStorage.getItem(RETURN_KEY)).toBeNull();
    expect(await signInRoundTrip()).toBe("/app/choose-workspace");
  });

  it("starts one sign-in when both buttons are pressed", async () => {
    render(<Marketing />);
    fireEvent.click(screen.getByRole("button", { name: "Create workspace" }));
    const signIn = screen.getByRole("button", { name: "Continue with single sign-on" });
    expect(signIn).toBeDisabled();
    fireEvent.click(signIn);
    await waitFor(() => expect(mocks.assign).toHaveBeenCalled());
    expect(mocks.assign).toHaveBeenCalledTimes(1);
  });

  it("offers no way in that cannot work when sign-in is not set up", async () => {
    window.__LEDGERMIND_CONFIG__ = {};
    render(<Marketing />);
    expect(await screen.findByText("Sign-in is unavailable")).toBeVisible();
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
  });

  it("opens the workspace, or a new one, for a person who is signed in", () => {
    localStorage.setItem("ledgermind.access_token", syntheticAccessToken());
    render(<Marketing />);
    expect(screen.getByRole("heading", { name: "Welcome back" })).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Open your workspace" }));
    expect(mocks.navigate).toHaveBeenLastCalledWith("/app/choose-workspace");
    fireEvent.click(screen.getByRole("button", { name: "Create workspace" }));
    expect(mocks.navigate).toHaveBeenLastCalledWith("/app/onboarding");
    expect(mocks.assign).not.toHaveBeenCalled();
  });

  it("links to the public site only when the deployment names one", () => {
    const { unmount } = render(<Marketing />);
    expect(screen.queryByRole("link")).not.toBeInTheDocument();
    unmount();
    window.__LEDGERMIND_CONFIG__ = {
      ...window.__LEDGERMIND_CONFIG__,
      siteUrl: "https://site.example",
    } as typeof window.__LEDGERMIND_CONFIG__;
    render(<Marketing />);
    expect(screen.getByRole("link", { name: "About LedgerMind" })).toHaveAttribute(
      "href",
      "https://site.example/",
    );
  });
});

describe("a new workspace's country", () => {
  const country = () => screen.getByRole("combobox", { name: "Country" });
  const currency = () => screen.getByRole("combobox", { name: "Base currency" });
  const yearStart = () => screen.getByRole("combobox", { name: "Financial year start month" });
  const choose = (field: HTMLElement, value: string) =>
    fireEvent.change(field, { target: { value } });

  it("starts as India: rupees, with the year from April", () => {
    render(<Onboarding />);
    expect(country()).toHaveValue("IN");
    expect(currency()).toHaveValue("INR");
    expect(yearStart()).toHaveDisplayValue("April");
  });

  it("brings its own currency and year start", () => {
    render(<Onboarding />);
    choose(country(), "AU");
    expect(currency()).toHaveDisplayValue("AUD · Australian dollar");
    expect(yearStart()).toHaveDisplayValue("July");
    choose(country(), "US");
    expect(currency()).toHaveValue("USD");
    expect(yearStart()).toHaveDisplayValue("January");
  });

  it("keeps a value the person changed, and still fills in the other", async () => {
    const provision = vi
      .spyOn(financeV2Api, "provisionCompany")
      .mockRejectedValue(new Error("Offline"));
    render(<Onboarding />);
    choose(currency(), "EUR");
    choose(country(), "AU");
    expect(currency()).toHaveValue("EUR");
    expect(yearStart()).toHaveDisplayValue("July");
    choose(yearStart(), "10");
    choose(country(), "GB");
    expect(currency()).toHaveValue("EUR");
    expect(yearStart()).toHaveDisplayValue("October");

    fireEvent.change(screen.getByRole("textbox", { name: "Business name" }), {
      target: { value: "Studio" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Create workspace" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Offline");
    expect(provision.mock.calls[0]?.[0]).toMatchObject({
      preferences: { base_currency: "EUR", country: "GB", fiscal_year_start_month: 10 },
    });
    expect(currency()).toHaveValue("EUR");
  });
});
