import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { AiSettingsPage } from "./AiSettingsPage";

vi.mock("../../lib/copilot-hooks", () => ({
  useCopilotCapabilities: () => ({ isLoading: false, error: null, data: { domains: [] } }),
  useCopilotModels: () => ({ isLoading: false, error: null, data: { models: [] } }),
}));

afterEach(cleanup);

describe("AiSettingsPage", () => {
  it("says plainly that Copilot keeps no private notes, with no fake forget action", () => {
    render(<AiSettingsPage />);
    expect(screen.getByText("Copilot doesn’t keep private notes about you yet.")).toBeVisible();
    expect(screen.queryByRole("button", { name: /forget/i })).not.toBeInTheDocument();
    expect(screen.queryByText(/No private preferences stored/)).not.toBeInTheDocument();
    expect(screen.queryByText(/Memory cleared/)).not.toBeInTheDocument();
  });
});
