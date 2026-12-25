import type { ReactNode } from "react";
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const session = vi.hoisted(() => ({
  token: "synthetic-session" as string | null,
  listeners: new Set<() => void>(),
}));
vi.mock("../lib/auth", () => ({ readAccessToken: () => session.token }));
vi.mock("../lib/auth-session", () => ({
  subscribeSession: (listener: () => void) => {
    session.listeners.add(listener);
    return () => session.listeners.delete(listener);
  },
}));
vi.mock("./AppShell", () => ({
  AppShell: ({ children }: { children: ReactNode }) => (
    <main data-testid="private-shell">{children}</main>
  ),
}));
vi.mock("./routes", () => ({ RoutePage: () => <p>Synthetic accounting record</p> }));
vi.mock("./AuthScreens", () => ({
  AuthCallback: () => <p>Callback</p>,
  Marketing: () => <p>Public site</p>,
  Onboarding: () => <p>Setup</p>,
  SignInGate: () => <p>Session sign-in gate</p>,
  SignInPage: () => <p>Sign in</p>,
  VerifyCodePage: () => <p>Verify</p>,
  WelcomePage: () => <p>Welcome</p>,
}));
vi.mock("../features/workspace/ChooseWorkspacePage", () => ({
  ChooseWorkspacePage: () => <p>Workspace choice</p>,
}));
vi.mock("../features/workspace/WorkspaceGate", () => ({
  WorkspaceGate: ({ children }: { children: ReactNode }) => (
    <div data-testid="workspace-gate">{children}</div>
  ),
}));
import { App } from "./App";

beforeEach(() => {
  session.token = "synthetic-session";
  window.history.replaceState({}, "", "/app/tools/accounting");
});
afterEach(() => {
  cleanup();
  session.listeners.clear();
});

describe("reactive session boundary", () => {
  it("unmounts authenticated records as soon as the session ends without a route change", () => {
    render(<App />);
    expect(screen.getByText("Synthetic accounting record")).toBeVisible();
    act(() => {
      session.token = null;
      session.listeners.forEach((listener) => listener());
    });
    expect(screen.getByText("Session sign-in gate")).toBeVisible();
    expect(screen.queryByTestId("private-shell")).not.toBeInTheDocument();
    expect(screen.queryByText("Synthetic accounting record")).not.toBeInTheDocument();
    expect(window.location.pathname).toBe("/app/tools/accounting");
  });

  it("holds the shell until the workspace is known", () => {
    render(<App />);
    const gate = screen.getByTestId("workspace-gate");
    expect(gate).toContainElement(screen.getByTestId("private-shell"));
  });

  it("shows the workspace choice outside the shell", () => {
    window.history.replaceState({}, "", "/app/choose-workspace");
    render(<App />);
    expect(screen.getByText("Workspace choice")).toBeVisible();
    expect(screen.queryByTestId("private-shell")).not.toBeInTheDocument();
  });

  it("reacts to a new valid session and a subsequent invalidation", () => {
    session.token = null;
    render(<App />);
    expect(screen.getByText("Session sign-in gate")).toBeVisible();
    act(() => {
      session.token = "new-synthetic-session";
      session.listeners.forEach((listener) => listener());
    });
    expect(screen.getByTestId("private-shell")).toBeVisible();
    act(() => {
      session.token = null;
      session.listeners.forEach((listener) => listener());
    });
    expect(screen.getByText("Session sign-in gate")).toBeVisible();
  });
});

describe("the desktop app has no public site", () => {
  beforeEach(() => window.history.replaceState({}, "", "/"));
  afterEach(() => {
    delete window.__LEDGERMIND_CONFIG__;
  });

  it("opens straight into the workspace when there is a session", () => {
    window.__LEDGERMIND_CONFIG__ = { local: true, desktop: true };
    render(<App />);
    expect(screen.getByTestId("private-shell")).toBeVisible();
    expect(screen.queryByText("Public site")).not.toBeInTheDocument();
    expect(window.location.pathname).toBe("/app/home");
  });

  it("opens on the sign-in screen when there is none", () => {
    window.__LEDGERMIND_CONFIG__ = { local: true, desktop: true };
    session.token = null;
    render(<App />);
    expect(screen.getByText("Session sign-in gate")).toBeVisible();
    expect(screen.queryByText("Public site")).not.toBeInTheDocument();
    expect(window.location.pathname).toBe("/app/home");
  });

  it("keeps the public site on the hosted web app", () => {
    render(<App />);
    expect(screen.getByText("Public site")).toBeVisible();
    expect(window.location.pathname).toBe("/");
  });
});
