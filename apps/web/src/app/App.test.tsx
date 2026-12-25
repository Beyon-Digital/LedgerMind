import type { ReactNode } from "react";
import { act, cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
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
const page = vi.hoisted(() => ({ broken: false }));
vi.mock("./routes", () => ({
  RoutePage: () => {
    if (page.broken) throw new Error("synthetic render failure");
    return <p>Synthetic accounting record</p>;
  },
}));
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
import { navigate } from "../lib/router";
import { App } from "./App";

beforeEach(() => {
  session.token = "synthetic-session";
  page.broken = false;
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

  it("sends someone already signed in from sign-in to the workspace choice", () => {
    window.history.replaceState({}, "", "/app/sign-in");
    render(<App />);
    expect(screen.getByText("Workspace choice")).toBeVisible();
    expect(window.location.pathname).toBe("/app/choose-workspace");
    expect(screen.queryByTestId("private-shell")).not.toBeInTheDocument();
  });

  it("shows sign-in to someone signed out", () => {
    session.token = null;
    window.history.replaceState({}, "", "/app/sign-in");
    render(<App />);
    expect(screen.getByText("Sign in")).toBeVisible();
    expect(window.location.pathname).toBe("/app/sign-in");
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

describe("a page that fails to render", () => {
  beforeEach(() => {
    page.broken = true;
    vi.spyOn(console, "error").mockImplementation(() => undefined);
  });
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("shows its error inside the shell, and Try again brings the page back", async () => {
    const user = userEvent.setup();
    render(<App />);
    const shell = screen.getByTestId("private-shell");
    const error = within(shell).getByRole("alert");
    expect(error).toHaveTextContent("This page couldn’t be shown.");
    expect(shell).not.toHaveTextContent("synthetic render failure");
    page.broken = false;
    await user.click(within(error).getByRole("button", { name: "Try again" }));
    expect(within(shell).getByText("Synthetic accounting record")).toBeVisible();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("clears the error when another screen opens", () => {
    render(<App />);
    expect(screen.getByRole("alert")).toBeVisible();
    page.broken = false;
    act(() => navigate("/app/tools/journal"));
    expect(screen.getByText("Synthetic accounting record")).toBeVisible();
    expect(screen.queryByRole("alert")).toBeNull();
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

  it("goes from sign-in to the one workspace when there is a session", () => {
    window.__LEDGERMIND_CONFIG__ = { local: true, desktop: true };
    window.history.replaceState({}, "", "/app/sign-in");
    render(<App />);
    expect(screen.getByTestId("private-shell")).toBeVisible();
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
