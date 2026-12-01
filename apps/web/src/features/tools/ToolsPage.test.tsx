import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import { forgetEverything, recordVisit } from "../../lib/adaptive/store";
import { ToolsPage } from "./ToolsPage";

const TENANT = "tools-tenant";

beforeEach(() => {
  localStorage.clear();
  forgetEverything();
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: TENANT }],
    active_tenant_context: TENANT,
  });
});
afterEach(() => {
  cleanup();
  forgetEverything();
  clearWorkspace();
});

const links = () => screen.getAllByRole("link").map((link) => link.textContent);

describe("ToolsPage", () => {
  it("shows a few tools in group order and keeps the rest behind one disclosure", async () => {
    render(<ToolsPage />);
    expect(screen.queryByRole("heading", { name: "Recent" })).toBeNull();
    expect(links()).toHaveLength(8);
    expect(screen.getByRole("heading", { name: "Money" })).toBeTruthy();
    expect(screen.queryByRole("link", { name: "Vendors" })).toBeNull();

    await userEvent.click(screen.getByRole("button", { name: "Show all tools" }));
    expect(screen.getByRole("link", { name: "Vendors" })).toHaveAttribute(
      "href",
      "/app/tools/vendors",
    );
    expect(screen.getByRole("heading", { name: "People" })).toBeTruthy();
    // Every destination is still here once, so nothing is lost by the fold.
    const all = links();
    expect(new Set(all).size).toBe(all.length);
    expect(all).toEqual(expect.arrayContaining(["Bank activity", "Documents", "Inventory"]));
  });

  it("leaves out what the tabs and the Money screen already reach", async () => {
    render(<ToolsPage />);
    await userEvent.click(screen.getByRole("button", { name: "Show all tools" }));
    const all = links();
    for (const repeated of ["Money coming in", "Money going out", "Tax"]) {
      expect(all).not.toContain(repeated);
    }
  });

  it("puts the most visited tools first, once, and counts a record page for its tool", () => {
    const at = Date.now();
    recordVisit(TENANT, "/app/tools/reports", "", at);
    recordVisit(TENANT, "/app/tools/inventory", "", at);
    recordVisit(TENANT, "/app/tools/inventory/items/:id", "", at);
    recordVisit(TENANT, "/app/tools", "", at);
    render(<ToolsPage />);
    const heading = screen.getByRole("heading", { name: "Recent" });
    const recent = within(heading.closest("section") as HTMLElement)
      .getAllByRole("link")
      .map((link) => link.textContent);
    expect(recent).toEqual(["Inventory", "Reports"]);
    expect(links().filter((name) => name === "Reports")).toHaveLength(1);
    expect(links()).toHaveLength(8);
  });
});
