import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Workspaces, type Shell, type View } from "./Workspaces";

afterEach(cleanup);

const base: View = {
  current: "this-computer",
  unreachable: false,
  places: [
    { id: "this-computer", name: "This computer", server: null },
    { id: "local-1", name: "Side business", server: null },
    { id: "server-1", name: "app.example.com", server: "https://app.example.com" },
  ],
};

function setup(view: Partial<View> = {}, fails?: string) {
  const done = () => (fails ? Promise.reject(fails) : Promise.resolve({ ...base, ...view }));
  const shell: Shell = {
    open: vi.fn(() => (fails ? Promise.reject(fails) : Promise.resolve())),
    addLocal: vi.fn(done),
    addServer: vi.fn(done),
    remove: vi.fn(done),
  };
  render(<Workspaces view={{ ...base, ...view }} shell={shell} />);
  return shell;
}

const button = (name: string) => screen.getByRole<HTMLButtonElement>("button", { name });
const click = async (name: string) => {
  await act(async () => {
    fireEvent.click(button(name));
  });
};
const type = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });

describe("workspaces", () => {
  it("marks the open one and opens another with one press", async () => {
    const shell = setup();
    expect(screen.getByText("Current").closest("li")?.textContent).toContain("This computer");
    expect(screen.queryByRole("button", { name: "Open This computer" })).toBeNull();
    await click("Open Side business");
    expect(shell.open).toHaveBeenCalledWith("local-1");
  });

  it("creates a workspace on this computer", async () => {
    const shell = setup();
    expect(button("Create").disabled).toBe(true);
    type("Workspace name", "Second shop");
    await click("Create");
    expect(shell.addLocal).toHaveBeenCalledWith("Second shop");
  });

  it("adds a server, or says why it could not", async () => {
    const shell = setup({}, "Nothing answers at https://other.example.com.");
    type("Server address", "other.example.com");
    await click("Connect");
    expect(shell.addServer).toHaveBeenCalledWith("other.example.com");
    expect(screen.getByRole("alert").textContent).toBe(
      "Nothing answers at https://other.example.com.",
    );
  });

  it("removes only servers that are not open", async () => {
    const shell = setup();
    expect(screen.queryByRole("button", { name: "Remove Side business" })).toBeNull();
    await click("Remove app.example.com");
    expect(shell.remove).toHaveBeenCalledWith("server-1");
  });

  it("says when the open server does not answer, and lets another be opened", () => {
    setup({ current: "server-1", unreachable: true });
    expect(screen.getByRole("alert").textContent).toBe("Can’t reach app.example.com.");
    expect(button("Open This computer").disabled).toBe(false);
    expect(button("Open app.example.com").disabled).toBe(false);
  });
});
