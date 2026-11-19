import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { AiSettingsPage } from "./AiSettingsPage";

vi.mock("../../lib/copilot-hooks", () => ({
  useCopilotCapabilities: () => ({ isLoading: false, error: null, data: { domains: [] } }),
  useCopilotModels: () => ({ isLoading: false, error: null, data: { models: [] } }),
}));
vi.mock("./MemoryNotesCard", () => ({
  MemoryNotesCard: () => <p>notes card</p>,
}));

afterEach(cleanup);

// Replaces the earlier test that asserted Copilot keeps no notes and offers no
// Forget action: notes are now listed and forgettable (see MemoryNotesCard.test).
describe("AiSettingsPage", () => {
  it("hosts the private notes card and never claims to clear memory by itself", () => {
    render(<AiSettingsPage />);
    expect(screen.getByText("notes card")).toBeVisible();
    expect(screen.queryByText(/No private preferences stored/)).not.toBeInTheDocument();
    expect(screen.queryByText(/Memory cleared/)).not.toBeInTheDocument();
  });
});
