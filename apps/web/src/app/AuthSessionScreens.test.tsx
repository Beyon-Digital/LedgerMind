import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const session = vi.hoisted(() => ({
  notice: null as string | null,
  pending: false,
  listeners: new Set<() => void>(),
  retry: vi.fn<() => Promise<void>>(),
  email: vi.fn(),
}));
vi.mock("../lib/auth-session", () => ({
  sessionNotice: () => session.notice,
  pendingRevocations: () => session.pending,
  subscribeSession: (listener: () => void) => {
    session.listeners.add(listener);
    return () => session.listeners.delete(listener);
  },
}));
vi.mock("../lib/auth", () => ({
  authConfigured: () => true,
  beginSignIn: vi.fn(),
  bootstrapLocalSession: vi.fn(),
  finishAuthCallback: vi.fn(),
  rememberAuthReturnPath: vi.fn(),
  consumeAuthReturnPath: vi.fn(),
  retrySignOut: session.retry,
}));
vi.mock("../lib/email-auth", () => ({
  EmailAuthUnavailable: class extends Error {},
  devAuthAvailable: vi.fn(),
  acceptToken: vi.fn(),
  requestEmailCode: session.email,
  verifyEmailCode: vi.fn(),
}));
vi.mock("../lib/runtime-config", () => ({ isLocalRuntime: () => false }));
import { SignInGate, SignInPage } from "./AuthScreens";

beforeEach(() => {
  vi.stubEnv("DEV", false);
  session.notice = null;
  session.pending = false;
  session.retry.mockReset();
  session.email.mockReset();
});
afterEach(() => {
  cleanup();
  session.listeners.clear();
  vi.unstubAllEnvs();
});

describe("session recovery presentation", () => {
  it("retains an actionable secure sign-out retry after a revocation failure", async () => {
    session.notice = "The identity service could not confirm secure sign-out.";
    session.pending = true;
    session.retry.mockRejectedValue(new Error("Connection unavailable"));
    render(<SignInGate />);
    expect(screen.getByText(session.notice)).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Retry secure sign-out" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Connection unavailable");
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "Retry secure sign-out" })).toBeEnabled(),
    );
    expect(session.retry).toHaveBeenCalledOnce();
  });

  it("waits for the shared lifecycle and explains hosted code verification without an app email form", async () => {
    let complete!: () => void;
    session.pending = true;
    session.retry.mockImplementation(
      () =>
        new Promise<void>((resolve) => {
          complete = resolve;
        }),
    );
    render(<SignInPage />);
    fireEvent.click(screen.getByRole("button", { name: "Retry secure sign-out" }));
    expect(screen.getByRole("button", { name: "Retry secure sign-out" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Continue with single sign-on" })).toBeVisible();
    expect(
      screen.getByText(/central identity service to send and verify an email or phone/),
    ).toBeVisible();
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
    expect(session.email).not.toHaveBeenCalled();
    await act(async () => {
      session.pending = false;
      session.listeners.forEach((listener) => listener());
      complete();
    });
    expect(screen.queryByRole("button", { name: "Retry secure sign-out" })).not.toBeInTheDocument();
  });

  it("updates the sign-in gate when an expiry notice arrives after mount", () => {
    render(<SignInGate />);
    const notice = "Your session expired. Sign in again.";
    act(() => {
      session.notice = notice;
      session.listeners.forEach((listener) => listener());
    });
    expect(screen.getByText(notice)).toBeVisible();
    expect(screen.queryByRole("button", { name: "Retry secure sign-out" })).not.toBeInTheDocument();
  });
});
