import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ConnectionChoice, type View } from "./ConnectionChoice";

afterEach(cleanup);

function setup(view: Partial<View> = {}, fails?: string) {
  const choose = vi.fn(() => (fails ? Promise.reject(fails) : Promise.resolve()));
  render(
    <ConnectionChoice view={{ server: null, unreachable: false, ...view }} onChoose={choose} />,
  );
  return choose;
}

const button = (name: string) => screen.getByRole<HTMLButtonElement>("button", { name });
const pick = (name: RegExp) => fireEvent.click(screen.getByRole("radio", { name }));
const click = async (name: string) => {
  await act(async () => {
    fireEvent.click(button(name));
  });
};

describe("where LedgerMind runs", () => {
  it("starts on this computer, with nothing to change", () => {
    setup();
    expect(screen.getByRole<HTMLInputElement>("radio", { name: /This computer/ }).checked).toBe(
      true,
    );
    expect(button("Use this computer").disabled).toBe(true);
  });

  it("connects to the server the person types", async () => {
    const choose = setup();
    pick(/LedgerMind server/);
    expect(button("Connect").disabled).toBe(true);
    fireEvent.change(screen.getByLabelText("Server address"), {
      target: { value: "app.example.com" },
    });
    await click("Connect");
    expect(choose).toHaveBeenCalledWith("app.example.com");
  });

  it("says why a server could not be used", async () => {
    setup({}, "Nothing answers at https://app.example.com.");
    pick(/LedgerMind server/);
    fireEvent.change(screen.getByLabelText("Server address"), {
      target: { value: "app.example.com" },
    });
    await click("Connect");
    expect(screen.getByRole("alert").textContent).toBe(
      "Nothing answers at https://app.example.com.",
    );
    expect(button("Connect").disabled).toBe(false);
  });

  it("offers the way back from a server that does not answer", async () => {
    const choose = setup({ server: "https://app.example.com", unreachable: true });
    expect(screen.getByRole("alert").textContent).toBe("Can’t reach https://app.example.com.");
    expect(button("Connect").disabled).toBe(false);
    pick(/This computer/);
    await click("Use this computer");
    expect(choose).toHaveBeenCalledWith(null);
  });
});
