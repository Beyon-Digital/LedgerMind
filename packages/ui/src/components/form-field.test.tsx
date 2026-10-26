import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { FormField } from "./form-field";
import { Select, TextField } from "./input";
import { Switch } from "./checkbox";
import { Segmented } from "./tabs";

describe("FormField control associations", () => {
  it("labels shared and native controls with distinct IDs that survive updates", () => {
    const changed = vi.fn();
    const form = (value: string) => (
      <>
        <FormField label="Account name" required>
          <TextField value={value} onChange={changed} />
        </FormField>
        <FormField label="Account type">
          <Select>
            <option>Asset</option>
          </Select>
        </FormField>
        <FormField label="Active">
          <Switch />
        </FormField>
        <FormField label="Memo">
          <textarea />
        </FormField>
      </>
    );
    const view = render(form("Cash"));
    const findControls = () => [
      screen.getByRole("textbox", { name: "Account name" }),
      screen.getByRole("combobox", { name: "Account type" }),
      screen.getByRole("switch", { name: "Active" }),
      screen.getByRole("textbox", { name: "Memo" }),
    ];
    const controls = findControls();
    const ids = controls.map((control) => control.id);
    expect(new Set(ids).size).toBe(4);
    expect(ids.every(Boolean)).toBe(true);
    expect(controls[0]).toHaveAttribute("aria-required", "true");
    fireEvent.change(controls[0]!, { target: { value: "Bank" } });
    expect(changed).toHaveBeenCalledOnce();
    view.rerender(form("Bank"));
    expect(findControls().map((control) => control.id)).toEqual(ids);
    expect(screen.getByRole("textbox", { name: "Account name" })).toHaveValue("Bank");
  });

  it("preserves explicit control IDs and the caller's htmlFor contract", () => {
    render(
      <>
        <FormField label="Reference">
          <TextField id="existing-reference" />
        </FormField>
        <FormField label="Date" htmlFor="chosen-date">
          <input type="date" />
        </FormField>
      </>,
    );
    expect(screen.getByLabelText("Reference")).toHaveAttribute("id", "existing-reference");
    expect(screen.getByLabelText("Date")).toHaveAttribute("id", "chosen-date");
  });

  it("connects field errors without discarding existing descriptions", () => {
    render(
      <>
        <p id="format-note">Use four decimal places.</p>
        <FormField label="Amount" hint="Positive values only." error="Amount is required.">
          <TextField aria-describedby="format-note" />
        </FormField>
      </>,
    );
    const input = screen.getByLabelText("Amount");
    expect(input).toHaveAccessibleDescription("Use four decimal places. Amount is required.");
    expect(input).toHaveAttribute("aria-invalid", "true");
    expect(screen.queryByText("Positive values only.")).not.toBeInTheDocument();
  });

  it("names known control groups while leaving arbitrary children untouched", () => {
    const Custom = (props: { id?: string }) => (
      <div data-testid="custom" data-id={props.id}>
        Custom content
      </div>
    );
    render(
      <>
        <FormField label="Business type">
          <Segmented
            value="service"
            onChange={() => undefined}
            options={[{ value: "service", label: "Services" }]}
          />
        </FormField>
        <FormField label="Summary">
          <Custom />
        </FormField>
      </>,
    );
    expect(screen.getByRole("tablist", { name: "Business type" })).toBeInTheDocument();
    expect(screen.getByTestId("custom")).not.toHaveAttribute("data-id");
  });
});
