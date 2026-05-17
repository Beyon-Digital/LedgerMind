import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { CopilotPanel } from "../components/shared/CopilotPanel";
import { vi, describe, it, expect } from "vitest";
import React from "react";
import "@testing-library/jest-dom";

// Mock the API hooks
vi.mock("@/lib/hooks/useApi", () => ({
  useCopilotMessages: () => ({ data: [] }),
  useCopilotChat: () => ({ mutateAsync: vi.fn(), isPending: false }),
}));

// Mock auth store
vi.mock("@/lib/stores/auth-store", () => ({
  useAuthStore: () => ({ activeEntity: { id: "1" } }),
}));

describe("CopilotPanel Accessibility", () => {
  it("renders icon-only buttons with correct types, titles, and focus styles", async () => {
    const user = userEvent.setup();
    render(<CopilotPanel />);

    const openBtn = screen.getByLabelText("Open AI Copilot");
    expect(openBtn).toHaveAttribute("type", "button");
    expect(openBtn).toHaveAttribute("title", "Open AI Copilot");
    expect(openBtn).toHaveClass("focus-visible:ring-2");

    await user.click(openBtn);

    const closeBtn = screen.getByLabelText("Close Copilot");
    expect(closeBtn).toHaveAttribute("type", "button");
    expect(closeBtn).toHaveAttribute("title", "Close Copilot");
    expect(closeBtn).toHaveClass("focus-visible:ring-2");

    const sendBtn = screen.getByLabelText("Send message");
    expect(sendBtn).toHaveAttribute("type", "button");
    expect(sendBtn).toHaveAttribute("title", "Send message");
    expect(sendBtn).toHaveClass("focus-visible:ring-2");
  });
});
