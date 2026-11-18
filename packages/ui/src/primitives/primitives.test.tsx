import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import { Dialog, DialogContent, DialogTrigger } from "./dialog";
import { EntityPicker, type PickerItem } from "./entity-picker";
import { Field, Input } from "./field";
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
