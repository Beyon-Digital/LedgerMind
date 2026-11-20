import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it } from "vitest";

import { Tabs, TabsContent, TabsList, TabsTrigger } from "./tabs";

function Example({ onChange }: { onChange?: (value: string) => void }) {
  const [value, setValue] = useState("orders");
  return (
    <Tabs
      value={value}
      onValueChange={(next) => {
        setValue(next);
        onChange?.(next);
      }}
    >
      <TabsList aria-label="Purchases">
        <TabsTrigger value="orders">Orders</TabsTrigger>
        <TabsTrigger value="requests">Requests</TabsTrigger>
      </TabsList>
      <TabsContent value="orders">The orders</TabsContent>
      <TabsContent value="requests">The requests</TabsContent>
    </Tabs>
  );
}

describe("Tabs", () => {
  it("marks the open tab, shows only its panel, and switches on click", async () => {
    const user = userEvent.setup();
    render(<Example />);
    expect(screen.getByRole("tablist", { name: "Purchases" })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "Orders" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("tab", { name: "Requests" })).toHaveAttribute("aria-selected", "false");
    expect(screen.getByRole("tabpanel")).toHaveTextContent("The orders");
    expect(screen.queryByText("The requests")).toBeNull();
    await user.click(screen.getByRole("tab", { name: "Requests" }));
    expect(screen.getByRole("tabpanel")).toHaveTextContent("The requests");
    expect(screen.queryByText("The orders")).toBeNull();
  });

  it("moves between tabs with the arrow keys", async () => {
    const user = userEvent.setup();
    const seen: string[] = [];
    render(<Example onChange={(value) => seen.push(value)} />);
    await user.tab();
    expect(screen.getByRole("tab", { name: "Orders" })).toHaveFocus();
    await user.keyboard("{ArrowRight}");
    expect(screen.getByRole("tab", { name: "Requests" })).toHaveFocus();
    expect(screen.getByRole("tab", { name: "Requests" })).toHaveAttribute("aria-selected", "true");
    await user.keyboard("{ArrowLeft}");
    expect(screen.getByRole("tab", { name: "Orders" })).toHaveAttribute("aria-selected", "true");
    expect(seen).toEqual(["requests", "orders"]);
  });

  it("carries the slots the focus ring and the open-tab rule are keyed on", () => {
    render(<Example />);
    const open = screen.getByRole("tab", { name: "Orders" });
    expect(open).toHaveAttribute("data-slot", "tabs-trigger");
    expect(open).toHaveAttribute("data-state", "active");
    expect(open.className).toContain("data-[state=active]:border-accent");
    expect(screen.getByRole("tablist")).toHaveAttribute("data-slot", "tabs-list");
  });
});
