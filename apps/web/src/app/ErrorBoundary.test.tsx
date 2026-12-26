import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi, type MockInstance } from "vitest";

import { navigate, usePathname } from "../lib/router";
import { AppBoundary, PageBoundary } from "./ErrorBoundary";

const FAILURE = new Error("synthetic render failure");
const page = { broken: true };

/** A page that fails to render at one address, or while it is marked broken. */
function Screen(): React.JSX.Element {
  const path = usePathname();
  if (page.broken && path !== "/app/tasks") throw FAILURE;
  return <p>Screen at {path}</p>;
}

let logged: MockInstance<typeof console.error>;
beforeEach(() => {
  page.broken = true;
  window.history.replaceState({}, "", "/app/tools/journal");
  logged = vi.spyOn(console, "error").mockImplementation(() => undefined);
});
afterEach(() => {
  vi.restoreAllMocks();
});

describe("a page that fails to render", () => {
  it("is replaced by an inline error with a way to try again and a way Home", () => {
    render(
      <PageBoundary>
        <Screen />
      </PageBoundary>,
    );
    const error = screen.getByRole("alert");
    expect(error).toHaveTextContent("This page couldn’t be shown.");
    expect(within(error).getByRole("button", { name: "Try again" })).toBeVisible();
    expect(within(error).getByRole("link", { name: "Home" })).toHaveAttribute("href", "/app/home");
    expect(screen.queryByText(/Screen at/)).toBeNull();
  });

  it("shows nothing of the error itself, and logs it once", () => {
    render(
      <PageBoundary>
        <Screen />
      </PageBoundary>,
    );
    expect(document.body).not.toHaveTextContent(FAILURE.message);
    expect(document.body).not.toHaveTextContent(/\bat\b.*\.tsx?/);
    expect(logged).toHaveBeenCalledTimes(1);
    expect(logged.mock.calls[0]).toContain(FAILURE);
  });

  it("comes back with Try again once it can render", async () => {
    const user = userEvent.setup();
    render(
      <PageBoundary>
        <Screen />
      </PageBoundary>,
    );
    // Still failing: the error stays.
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(screen.getByRole("alert")).toBeVisible();

    page.broken = false;
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(screen.getByText("Screen at /app/tools/journal")).toBeVisible();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("is cleared by going to another screen", () => {
    render(
      <PageBoundary>
        <Screen />
      </PageBoundary>,
    );
    expect(screen.getByRole("alert")).toBeVisible();
    act(() => navigate("/app/tasks"));
    expect(screen.getByText("Screen at /app/tasks")).toBeVisible();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("is cleared by the Home link", async () => {
    const user = userEvent.setup();
    render(
      <PageBoundary>
        <Screen />
      </PageBoundary>,
    );
    page.broken = false;
    await user.click(screen.getByRole("link", { name: "Home" }));
    expect(window.location.pathname).toBe("/app/home");
    expect(screen.getByText("Screen at /app/home")).toBeVisible();
  });

  it("offers only Try again when the page is Home", () => {
    window.history.replaceState({}, "", "/app/home");
    render(
      <PageBoundary>
        <Screen />
      </PageBoundary>,
    );
    expect(screen.getByRole("button", { name: "Try again" })).toBeVisible();
    expect(screen.queryByRole("link", { name: "Home" })).toBeNull();
  });
});

describe("a failure outside any page", () => {
  it("shows the same error in place of the app, with a Home link that reloads", async () => {
    const user = userEvent.setup();
    render(
      <AppBoundary>
        <Screen />
      </AppBoundary>,
    );
    const error = screen.getByRole("alert");
    expect(error).toHaveTextContent("This page couldn’t be shown.");
    expect(document.body).not.toHaveTextContent(FAILURE.message);
    // A plain link: it loads the app again and does not rely on what failed.
    const home = within(error).getByRole("link", { name: "Home" });
    expect(home).toHaveAttribute("href", "/app/home");
    const pushed = vi.spyOn(window.history, "pushState");
    await user.click(home);
    expect(pushed).not.toHaveBeenCalled();

    page.broken = false;
    await user.click(within(error).getByRole("button", { name: "Try again" }));
    expect(screen.getByText("Screen at /app/tools/journal")).toBeVisible();
  });
});
