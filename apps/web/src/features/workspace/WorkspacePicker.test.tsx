import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { recentWorkspaces } from "../../lib/workspace-order";
import { WorkspacePicker } from "./WorkspacePicker";

const names = [
  "Zinc Traders",
  "Aster Studio",
  "Maple & Sons LLP",
  "Birch Books",
  "Cedar Clinic",
  "Dune Exports",
  "Elm Logistics",
  "Fern Foods",
];
const MANY = names.map((label, index) => ({
  tenant_id: `t${index}`,
  label,
  role: index === 0 ? "CA_PARTNER" : "COMPANY_OWNER",
}));
const FEW = MANY.slice(0, 3);

const rows = () => screen.getAllByRole("listitem").map((row) => row.textContent ?? "");

beforeEach(() => {
  localStorage.clear();
});
afterEach(cleanup);

describe("a handful of workspaces", () => {
  it("is a plain list by name with each role, and no search or pins", () => {
    render(<WorkspacePicker mappings={FEW} current="t1" onChoose={vi.fn()} />);
    const listed = rows();
    expect(listed).toHaveLength(3);
    expect(listed[0]).toContain("Aster Studio");
    expect(listed[1]).toContain("Maple & Sons LLP");
    expect(listed[2]).toContain("Zinc Traders");
    expect(screen.queryByRole("searchbox")).toBeNull();
    expect(screen.queryByRole("button", { name: /^Pin / })).toBeNull();
    expect(screen.getByText("Current")).toBeTruthy();
    expect(screen.getByText("Accountant (CA)")).toBeTruthy();
  });

  it("opens the chosen workspace and remembers it as recent", async () => {
    const onChoose = vi.fn();
    render(<WorkspacePicker mappings={FEW} onChoose={onChoose} />);
    await userEvent.click(screen.getByRole("button", { name: /Zinc Traders/ }));
    expect(onChoose).toHaveBeenCalledWith("t0");
    expect(recentWorkspaces()).toEqual(["t0"]);
  });
});

describe("many workspaces", () => {
  it("narrows by search and says so when nothing matches", async () => {
    render(<WorkspacePicker mappings={MANY} onChoose={vi.fn()} />);
    const search = screen.getByRole("searchbox", { name: "Search workspaces" });
    await userEvent.type(search, "sons maple");
    expect(screen.getAllByRole("listitem")).toHaveLength(1);
    expect(screen.getByText("Maple & Sons LLP")).toBeTruthy();

    await userEvent.clear(search);
    await userEvent.type(search, "no such client");
    expect(screen.queryAllByRole("listitem")).toHaveLength(0);
    expect(screen.getByText("No workspace matches.")).toBeTruthy();
  });

  it("moves a pinned workspace to the top and back when unpinned", async () => {
    render(<WorkspacePicker mappings={MANY} onChoose={vi.fn()} />);
    expect(rows()[0]).toContain("Aster Studio");

    await userEvent.click(screen.getByRole("button", { name: "Pin Zinc Traders" }));
    expect(rows()[0]).toContain("Zinc Traders");
    const unpin = screen.getByRole("button", { name: "Unpin Zinc Traders" });
    expect(unpin.getAttribute("aria-pressed")).toBe("true");

    await userEvent.click(unpin);
    expect(rows()[0]).toContain("Aster Studio");
  });

  it("shows workspaces opened before ahead of the rest", () => {
    localStorage.setItem("ledgermind.workspaces.recent", JSON.stringify(["t6", "t3"]));
    render(<WorkspacePicker mappings={MANY} onChoose={vi.fn()} />);
    const first = within(screen.getAllByRole("listitem")[0]!);
    expect(first.getByText("Elm Logistics")).toBeTruthy();
    expect(rows()[1]).toContain("Birch Books");
    expect(rows()[2]).toContain("Aster Studio");
  });
});
