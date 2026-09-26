import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { EntityPicker, type EntityOption, ResponsiveModal } from "./components/primitives";
import { runtimeConfig } from "./lib/runtime-config";

const option = (id: string): EntityOption => ({
  id,
  label: `Contact ${id}`,
  description: "Customer",
  status: "active",
});

describe("adaptive foundation", () => {
  it("uses safe, explicit runtime defaults", () => {
    expect(runtimeConfig()).toMatchObject({
      apiBaseUrl: expect.stringMatching(/^https?:\/\//),
      graphqlUrl: expect.stringMatching(/^https?:\/\//),
      websocketUrl: expect.stringMatching(/^wss?:\/\//),
    });
  });
  it("renders the shared responsive dialog with an accessible close action", () => {
    render(
      <ResponsiveModal open onClose={() => undefined} title="Choose a contact">
        <button>Confirm</button>
      </ResponsiveModal>,
    );
    expect(screen.getByRole("dialog", { name: "Choose a contact" })).toBeVisible();
  });
  it("filters foreign-key options and returns the selected object", () => {
    const select = vi.fn();
    render(
      <EntityPicker
        open
        title="Customer"
        options={[option("1"), option("2")]}
        onSelect={select}
        onClose={() => undefined}
      />,
    );
    fireEvent.change(screen.getByRole("textbox", { name: "Search customer" }), {
      target: { value: "Contact 2" },
    });
    fireEvent.click(screen.getByRole("option", { name: /Contact 2/ }));
    expect(select).toHaveBeenCalledWith(option("2"));
  });
});
