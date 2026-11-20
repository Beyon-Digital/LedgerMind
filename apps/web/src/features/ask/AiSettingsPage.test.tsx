import { cleanup, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace } from "../../lib/active-workspace";
import { autonomyRead, install, makeWorld, routineRead, type World } from "../home/surfaceWorld";
import { AiSettingsPage } from "./AiSettingsPage";

vi.mock("../../lib/copilot-hooks", () => ({
  useCopilotCapabilities: () => ({ isLoading: false, error: null, data: { domains: [] } }),
  useCopilotModels: () => ({ isLoading: false, error: null, data: { models: [] } }),
}));
vi.mock("./MemoryNotesCard", () => ({
  MemoryNotesCard: () => <p>notes card</p>,
}));

let client: QueryClient;

function renderPage(world: World = makeWorld()): void {
  install(world);
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  render(
    <QueryClientProvider client={client}>
      <AiSettingsPage />
    </QueryClientProvider>,
  );
}

afterEach(() => {
  cleanup();
  client?.clear();
  clearWorkspace();
  resetClientEnvironment();
});

// Replaces the earlier test that asserted Copilot keeps no notes and offers no
// Forget action: notes are now listed and forgettable (see MemoryNotesCard.test).
describe("AiSettingsPage", () => {
  it("hosts the private notes card and never claims to clear memory by itself", () => {
    renderPage();
    expect(screen.getByText("notes card")).toBeVisible();
    expect(screen.queryByText(/No private preferences stored/)).not.toBeInTheDocument();
    expect(screen.queryByText(/Memory cleared/)).not.toBeInTheDocument();
  });

  it("puts Autonomy first and offers exactly one primary action on the page", async () => {
    renderPage();
    expect(await screen.findByRole("heading", { name: "Always needs a person" })).toBeVisible();
    const headings = screen.getAllByRole("heading", { level: 2 }).map((h) => h.textContent);
    expect(headings[0]).toBe("Autonomy");
    const primaries = screen
      .getAllByRole("button")
      .filter((button) => button.className.includes("bg-accent"));
    expect(primaries).toHaveLength(1);
    expect(primaries[0]).toHaveTextContent("Save");
  });

  it("keeps the review-first Modes words under Review everything", async () => {
    renderPage();
    expect(await screen.findByText(/never executed without your approval/)).toBeVisible();
    expect(
      screen.getByText("Stages a proposal you review first — nothing posts until you approve."),
    ).toBeVisible();
  });

  it("says in Modes what runs on its own under Routine, with the exact cap", async () => {
    renderPage(makeWorld({ autonomy: routineRead("5000.5000") }));
    expect(
      await screen.findByText(
        "Stages a proposal. Journals up to INR 5000.5000 in an open period post on their own; everything else waits for your approval.",
      ),
    ).toBeVisible();
    expect(screen.queryByText(/never executed without your approval/)).not.toBeInTheDocument();
  });

  it("points Modes at the custom rules under a custom set", async () => {
    renderPage(makeWorld({ autonomy: autonomyRead({ preset: "custom", label: "Custom" }) }));
    expect(
      await screen.findByText(
        "Stages a proposal. Your custom rules, listed under Autonomy, decide what runs on its own.",
      ),
    ).toBeVisible();
  });
});
