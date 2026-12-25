import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import { Combobox, type ComboboxOption } from "./combobox";
import { Field } from "./field";

const accounts: ComboboxOption[] = [
  { value: "acc-1", label: "Cash on hand", detail: "1000" },
  { value: "acc-2", label: "Bank: current account", detail: "1010", keywords: ["HDFC"] },
  { value: "acc-3", label: "Accounts receivable", detail: "1200" },
  { value: "acc-4", label: "Suspense", detail: "1999", disabled: true },
];

function optionNames(): (string | null)[] {
  return screen.getAllByRole("option").map((row) => row.textContent);
}

describe("Combobox", () => {
  it("opens from the keyboard, narrows as you type, and chooses with the arrows and Enter", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(
      <Combobox
        aria-label="Account"
        options={accounts}
        onValueChange={onChange}
        placeholder="Choose an account"
      />,
    );
    const control = screen.getByRole("combobox", { name: "Account" });
    expect(control).toHaveTextContent("Choose an account");
    expect(control).toHaveAttribute("aria-expanded", "false");
    expect(control).toHaveAttribute("aria-haspopup", "listbox");
    expect(control).toHaveAttribute("data-slot", "combobox");

    await user.tab();
    expect(control).toHaveFocus();
    await user.keyboard("{Enter}");
    const search = await screen.findByPlaceholderText("Search");
    await waitFor(() => expect(search).toHaveFocus());
    expect(control).toHaveAttribute("aria-expanded", "true");
    expect(optionNames()).toHaveLength(4);
    // Names are shown; stored values never are.
    expect(screen.queryByText("acc-1")).not.toBeInTheDocument();

    await user.keyboard("acc");
    expect(optionNames()).toEqual(["Bank: current account1010", "Accounts receivable1200"]);
    await user.keyboard("{ArrowDown}{Enter}");
    expect(onChange).toHaveBeenCalledWith("acc-3");
    await waitFor(() => expect(screen.queryByRole("listbox")).not.toBeInTheDocument());
    // It held the choice itself: nothing was passed as `value`.
    expect(control).toHaveTextContent("Accounts receivable");
    expect(control).toHaveFocus();
  });

  it("finds an option by its second line and by its keywords, whatever the case", async () => {
    const user = userEvent.setup();
    render(<Combobox aria-label="Account" options={accounts} />);
    await user.click(screen.getByRole("combobox", { name: "Account" }));
    const search = await screen.findByPlaceholderText("Search");
    await user.type(search, "1200");
    expect(optionNames()).toEqual(["Accounts receivable1200"]);
    await user.clear(search);
    await user.type(search, "hdfc");
    expect(optionNames()).toEqual(["Bank: current account1010"]);
    await user.clear(search);
    await user.type(search, "account BANK");
    expect(optionNames()).toEqual(["Bank: current account1010"]);
  });

  it("says so when nothing matches", async () => {
    const user = userEvent.setup();
    render(<Combobox aria-label="Account" options={accounts} emptyText="No accounts match" />);
    await user.click(screen.getByRole("combobox", { name: "Account" }));
    await user.type(await screen.findByPlaceholderText("Search"), "zzz");
    expect(await screen.findByText("No accounts match")).toBeInTheDocument();
    expect(screen.queryByRole("option")).not.toBeInTheDocument();
  });

  it("shows only what the caller holds when controlled, and marks the current choice", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    const { rerender } = render(
      <Combobox aria-label="Account" options={accounts} value="acc-1" onValueChange={onChange} />,
    );
    const control = screen.getByRole("combobox", { name: "Account" });
    expect(control).toHaveTextContent("Cash on hand");
    await user.click(control);
    const current = await screen.findByRole("option", { name: /Cash on hand/ });
    expect(within(current).getByLabelText("Selected")).toBeInTheDocument();
    await user.click(screen.getByRole("option", { name: /Accounts receivable/ }));
    expect(onChange).toHaveBeenCalledWith("acc-3");
    expect(control).toHaveTextContent("Cash on hand");
    rerender(
      <Combobox aria-label="Account" options={accounts} value="acc-3" onValueChange={onChange} />,
    );
    expect(control).toHaveTextContent("Accounts receivable");
    rerender(
      <Combobox aria-label="Account" options={accounts} value={null} onValueChange={onChange} />,
    );
    expect(control).toHaveTextContent("Select");
  });

  it("opens with the arrow keys on the current choice, so Enter keeps it", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(
      <Combobox
        aria-label="Account"
        clearable
        options={accounts}
        defaultValue="acc-2"
        onValueChange={onChange}
      />,
    );
    const control = screen.getByRole("combobox", { name: "Account" });
    await user.click(control);
    const current = await screen.findByRole("option", { name: /Bank: current account/ });
    await waitFor(() => expect(current).toHaveAttribute("data-selected", "true"));
    // Not the "Clear selection" row above it.
    expect(screen.getByRole("option", { name: "Clear selection" })).toHaveAttribute(
      "data-selected",
      "false",
    );
    await user.keyboard("{Enter}");
    await waitFor(() => expect(screen.queryByRole("listbox")).not.toBeInTheDocument());
    expect(onChange).not.toHaveBeenCalled();
    expect(control).toHaveTextContent("Bank: current account");
    // One row down from the current choice is the next option.
    await user.click(control);
    await screen.findByRole("option", { name: /Bank: current account/ });
    await user.keyboard("{ArrowDown}{Enter}");
    expect(onChange).toHaveBeenCalledWith("acc-3");
  });

  it("starts from defaultValue and can be cleared back to nothing", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(
      <Combobox
        aria-label="Account"
        clearable
        options={accounts}
        defaultValue="acc-2"
        onValueChange={onChange}
      />,
    );
    const control = screen.getByRole("combobox", { name: "Account" });
    expect(control).toHaveTextContent("Bank: current account");
    await user.click(control);
    await user.click(await screen.findByText("Clear selection"));
    expect(onChange).toHaveBeenCalledWith(null);
    expect(control).toHaveTextContent("Select");
  });

  it("does not choose a disabled option", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(<Combobox aria-label="Account" options={accounts} onValueChange={onChange} />);
    await user.click(screen.getByRole("combobox", { name: "Account" }));
    const row = await screen.findByRole("option", { name: /Suspense/ });
    expect(row).toHaveAttribute("aria-disabled", "true");
    await user.click(row);
    expect(onChange).not.toHaveBeenCalled();
    // The arrows pass over it: the last reachable row is the third.
    await user.keyboard("{End}{Enter}");
    expect(onChange).toHaveBeenCalledWith("acc-3");
  });

  it("closes on Escape without choosing and returns focus to the control", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(<Combobox aria-label="Account" options={accounts} onValueChange={onChange} />);
    const control = screen.getByRole("combobox", { name: "Account" });
    await user.click(control);
    await user.type(await screen.findByPlaceholderText("Search"), "cash");
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("listbox")).not.toBeInTheDocument());
    expect(control).toHaveFocus();
    expect(onChange).not.toHaveBeenCalled();
    // The search starts empty the next time.
    await user.click(control);
    expect(await screen.findByPlaceholderText("Search")).toHaveValue("");
  });

  it("does not open when disabled", async () => {
    const user = userEvent.setup();
    render(<Combobox aria-label="Account" options={accounts} disabled />);
    const control = screen.getByRole("combobox", { name: "Account" });
    expect(control).toBeDisabled();
    await user.click(control);
    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
  });

  it("takes its name, description and invalid mark from a Field", () => {
    render(
      <Field label="Account" error="Choose an account">
        {(control) => <Combobox {...control} options={accounts} />}
      </Field>,
    );
    const control = screen.getByRole("combobox", { name: "Account" });
    expect(control).toHaveAttribute("aria-invalid", "true");
    expect(control).toHaveAccessibleDescription("Choose an account");
  });
});
