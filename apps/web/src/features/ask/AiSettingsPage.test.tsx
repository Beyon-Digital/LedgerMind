import { cleanup, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace } from "../../lib/active-workspace";
import { install, makeWorld, type World } from "../home/surfaceWorld";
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
    expect(await screen.findByRole("group", { name: "Autonomy" })).toBeVisible();
    const autonomy = screen.getByRole("region", { name: "Autonomy" });
    for (const later of [screen.getByText("Model"), screen.getByText("notes card")]) {
      expect(
        autonomy.compareDocumentPosition(later) & Node.DOCUMENT_POSITION_FOLLOWING,
      ).toBeTruthy();
    }
    const primaries = screen
      .getAllByRole("button")
      .filter((button) => button.className.includes("bg-accent"));
    expect(primaries).toHaveLength(1);
    expect(primaries[0]).toHaveTextContent("Save");
  });

  it("links to the activity log", () => {
    renderPage();
    expect(screen.getByRole("link", { name: "AI activity" })).toHaveAttribute(
      "href",
      "/app/ask/activity",
    );
  });
});
