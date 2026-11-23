import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import { Dialog, DialogContent, DialogTrigger } from "./dialog";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "./dropdown-menu";
import { Popover, PopoverContent, PopoverTrigger } from "./popover";
import { EntityPicker, type PickerItem } from "./entity-picker";
import { Field, Input } from "./field";
import { RadioGroup, RadioOption } from "./radio-group";
import { Select } from "./select";
import { Button } from "./button";

describe("Field", () => {
  it("wires the label, helper and control together", () => {
    render(
      <Field label="Vendor name" help="As on the invoice">
        {(c) => <Input {...c} />}
      </Field>,
    );
    const input = screen.getByLabelText("Vendor name");
    expect(input).toHaveAttribute("aria-describedby");
    expect(screen.getByText("As on the invoice")).toBeInTheDocument();
  });

  it("shows a specific error in place of the helper and marks the control invalid", () => {
    render(
      <Field label="Account number" help="Digits only" error="Enter 5 to 20 digits">
        {(c) => <Input {...c} />}
      </Field>,
    );
    expect(screen.getByRole("alert")).toHaveTextContent("Enter 5 to 20 digits");
    expect(screen.queryByText("Digits only")).not.toBeInTheDocument();
    expect(screen.getByLabelText("Account number")).toHaveAttribute("aria-invalid", "true");
  });
});

describe("Dialog", () => {
  it("opens with an accessible name, closes on Escape, and has one close control", async () => {
    const user = userEvent.setup();
    render(
      <Dialog>
        <DialogTrigger asChild>
          <Button>Open</Button>
        </DialogTrigger>
        <DialogContent title="Add payee" description="Bank details are stored encrypted.">
          <p>Body</p>
        </DialogContent>
      </Dialog>,
    );
    await user.click(screen.getByRole("button", { name: "Open" }));
    expect(screen.getByRole("dialog", { name: "Add payee" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Close" })).toBeInTheDocument();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });
});

describe("Select", () => {
  it("chooses an option by name", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(
      <Select
        aria-label="Account type"
        value={null}
        onValueChange={onChange}
        placeholder="Choose"
        options={[
          { value: "CSV", label: "CSV file" },
          { value: "OFX", label: "OFX file" },
        ]}
      />,
    );
    await user.click(screen.getByRole("combobox", { name: "Account type" }));
    await user.click(await screen.findByRole("option", { name: "OFX file" }));
    expect(onChange).toHaveBeenCalledWith("OFX");
  });
});

describe("EntityPicker", () => {
  const vendors: PickerItem[] = [
    { id: "p1", label: "Acme Supplies", detail: "accounts@acme.example" },
    { id: "p2", label: "Zenith Traders" },
  ];

  it("searches by name, never shows an identifier, and selects by keyboard or click", async () => {
    const user = userEvent.setup();
    const search = vi.fn(async (q: string) =>
      vendors.filter((v) => v.label.toLowerCase().includes(q.toLowerCase())),
    );
    const onChange = vi.fn();
    render(
      <EntityPicker
        aria-label="Vendor"
        value={null}
        onChange={onChange}
        search={search}
        placeholder="Choose a vendor"
      />,
    );
    await user.click(screen.getByRole("combobox", { name: "Vendor" }));
    expect(await screen.findByText("Acme Supplies")).toBeInTheDocument();
    expect(screen.queryByText("p1")).not.toBeInTheDocument();
    await user.type(screen.getByPlaceholderText("Search"), "zen");
    await waitFor(() => expect(search).toHaveBeenLastCalledWith("zen", expect.any(AbortSignal)));
    await user.click(await screen.findByText("Zenith Traders"));
    expect(onChange).toHaveBeenCalledWith(vendors[1]);
  });

  it("shows an empty state and a retry when the search fails", async () => {
    const user = userEvent.setup();
    const search = vi.fn().mockRejectedValueOnce(new Error("boom")).mockResolvedValue([]);
    render(
      <EntityPicker
        aria-label="Vendor"
        value={null}
        onChange={() => {}}
        search={search}
        emptyText="No vendors yet"
      />,
    );
    await user.click(screen.getByRole("combobox", { name: "Vendor" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t load results");
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("No vendors yet")).toBeInTheDocument();
  });

  it("shows the chosen name on the control and can be cleared", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(
      <EntityPicker
        aria-label="Vendor"
        clearable
        value={vendors[0]!}
        onChange={onChange}
        search={async () => vendors}
      />,
    );
    expect(screen.getByRole("combobox", { name: "Vendor" })).toHaveTextContent("Acme Supplies");
    await user.click(screen.getByRole("combobox", { name: "Vendor" }));
    await user.click(await screen.findByText("Clear selection"));
    expect(onChange).toHaveBeenCalledWith(null);
  });
});

describe("DropdownMenu", () => {
  function Menu({ onChoose }: { onChoose: (what: string) => void }) {
    return (
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button aria-label="Add to message">Add</Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent aria-label="Add to message">
          <DropdownMenuItem icon={<svg />} shortcut="Ctrl U" onSelect={() => onChoose("upload")}>
            Upload a file
          </DropdownMenuItem>
          <DropdownMenuSeparator />
          <DropdownMenuItem disabled onSelect={() => onChoose("never")}>
            Not available
          </DropdownMenuItem>
          <DropdownMenuItem onSelect={() => onChoose("review")}>Review it myself</DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    );
  }

  it("opens from the keyboard, moves by arrow keys past a disabled row, and chooses with Enter", async () => {
    const user = userEvent.setup();
    const onChoose = vi.fn();
    render(<Menu onChoose={onChoose} />);
    const trigger = screen.getByRole("button", { name: "Add to message" });
    expect(trigger).toHaveAttribute("aria-haspopup", "menu");
    trigger.focus();
    await user.keyboard("{Enter}");
    const menu = await screen.findByRole("menu", { name: "Add to message" });
    expect(menu).toBeInTheDocument();
    expect(screen.getAllByRole("menuitem").map((row) => row.textContent)).toEqual([
      "Upload a file" + "Ctrl U",
      "Not available",
      "Review it myself",
    ]);
    expect(screen.getByRole("separator")).toBeInTheDocument();
    // The first row has focus; the arrow skips the disabled row.
    await user.keyboard("{ArrowDown}");
    await user.keyboard("{Enter}");
    expect(onChoose).toHaveBeenCalledWith("review");
    expect(onChoose).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(screen.queryByRole("menu")).not.toBeInTheDocument());
    expect(trigger).toHaveFocus();
  });

  it("closes on Escape and returns focus to the trigger without choosing anything", async () => {
    const user = userEvent.setup();
    const onChoose = vi.fn();
    render(<Menu onChoose={onChoose} />);
    const trigger = screen.getByRole("button", { name: "Add to message" });
    await user.click(trigger);
    expect(await screen.findByRole("menu")).toBeInTheDocument();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu")).not.toBeInTheDocument());
    expect(trigger).toHaveFocus();
    expect(onChoose).not.toHaveBeenCalled();
  });

  it("does not run a disabled row", async () => {
    const user = userEvent.setup();
    const onChoose = vi.fn();
    render(<Menu onChoose={onChoose} />);
    await user.click(screen.getByRole("button", { name: "Add to message" }));
    const row = await screen.findByRole("menuitem", { name: "Not available" });
    expect(row).toHaveAttribute("aria-disabled", "true");
    await user.click(row);
    expect(onChoose).not.toHaveBeenCalled();
  });
});

describe("Popover", () => {
  it("opens on click with its own name, closes on Escape and returns focus to the trigger", async () => {
    const user = userEvent.setup();
    render(
      <Popover>
        <PopoverTrigger asChild>
          <Button>Notifications</Button>
        </PopoverTrigger>
        <PopoverContent aria-label="Needs you">
          <a href="/app/tasks">Open Tasks</a>
        </PopoverContent>
      </Popover>,
    );
    const trigger = screen.getByRole("button", { name: "Notifications" });
    await user.click(trigger);
    expect(await screen.findByRole("dialog", { name: "Needs you" })).toBeInTheDocument();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(trigger).toHaveFocus();
  });
});

describe("RadioGroup", () => {
  function Choice({ onChange }: { onChange: (value: string) => void }) {
    return (
      <fieldset>
        <legend>Autonomy</legend>
        <RadioGroup defaultValue="review" onValueChange={onChange}>
          <RadioOption
            value="review"
            title="Review everything"
            description="A person approves each change."
          />
          <RadioOption
            value="routine"
            title="Routine on its own"
            description="Small journals post by themselves."
          />
          <RadioOption value="off" title="Off" disabled />
        </RadioGroup>
      </fieldset>
    );
  }

  it("names each option by its title and description and marks the chosen one", () => {
    render(<Choice onChange={vi.fn()} />);
    expect(screen.getByRole("radio", { name: /Review everything/ })).toBeChecked();
    expect(screen.getByRole("radio", { name: /Routine on its own/ })).not.toBeChecked();
    expect(screen.getByRole("radiogroup")).toBeInTheDocument();
  });

  it("chooses by click and by arrow key, and a disabled option stays disabled", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(<Choice onChange={onChange} />);
    await user.click(screen.getByRole("radio", { name: /Routine on its own/ }));
    expect(onChange).toHaveBeenLastCalledWith("routine");
    expect(screen.getByRole("radio", { name: /Routine on its own/ })).toBeChecked();
    // Radix moves focus a tick after keydown and checks it only while the key is
    // still down, so hold the key until the choice shows.
    await user.keyboard("{ArrowUp>}");
    await waitFor(() =>
      expect(screen.getByRole("radio", { name: /Review everything/ })).toBeChecked(),
    );
    await user.keyboard("{/ArrowUp}");
    expect(screen.getByRole("radio", { name: /Off/ })).toBeDisabled();
  });
});
