import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { desktop } from "../../lib/desktop";
import { BooksOnThisComputer } from "./BooksOnThisComputer";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  delete window.__LEDGERMIND_DESKTOP__;
  delete window.__LEDGERMIND_CONFIG__;
});

it("opens the shell's window at the backups", async () => {
  window.__LEDGERMIND_CONFIG__ = { local: true, desktop: true };
  window.__LEDGERMIND_DESKTOP__ = { places: [] };
  const follow = vi.spyOn(desktop, "follow").mockImplementation(() => undefined);
  render(<BooksOnThisComputer />);
  await userEvent.click(screen.getByRole("button", { name: "Back up or restore" }));
  expect(follow).toHaveBeenCalledWith("ledgermind://workspaces/books");
});

it("is not offered for a server's books, nor in a browser", () => {
  window.__LEDGERMIND_DESKTOP__ = { places: [] };
  expect(render(<BooksOnThisComputer />).container.innerHTML).toBe("");
  delete window.__LEDGERMIND_DESKTOP__;
  window.__LEDGERMIND_CONFIG__ = { local: true, desktop: true };
  expect(render(<BooksOnThisComputer />).container.innerHTML).toBe("");
});
