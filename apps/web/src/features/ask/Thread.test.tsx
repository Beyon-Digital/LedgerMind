import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import { Thread } from "./Thread";
import type { ThreadEntry } from "./thread-model";

const answer = (over: Partial<Extract<ThreadEntry, { kind: "assistant" }>> = {}): ThreadEntry => ({
  kind: "assistant",
  id: "a-1",
  text: "Two invoices are overdue.",
  state: "complete",
  steps: [],
  sources: [],
  ...over,
});

describe("Thread", () => {
  it("says what started an automatic run, and attributes nothing to the person", () => {
    render(
      <Thread
        busy={false}
        entries={[
          { kind: "system", id: "s-1", text: "Started automatically: supplier bill uploaded" },
          answer(),
        ]}
      />,
    );
    expect(screen.getByRole("feed", { name: "Conversation" })).toBeVisible();
    expect(screen.getByRole("article", { name: /^System message/ })).toHaveTextContent(
      "Started automatically: supplier bill uploaded",
    );
    expect(screen.queryByRole("article", { name: /^You message/ })).not.toBeInTheDocument();
  });

  it("keeps a tool step closed until it is opened, and never shows raw data", async () => {
    const user = userEvent.setup();
    render(
      <Thread
        busy={false}
        entries={[
          answer({
            steps: [
              {
                id: "t-1",
                operation: "reporting.overview",
                title: "Financial overview",
                status: "denied",
                statusWords: "Not allowed",
                note: "This call was not allowed, so it did not run.",
              },
            ],
          }),
        ]}
      />,
    );
    const step = screen.getByRole("button", { name: /Financial overview Not allowed/ });
    expect(step).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByText("reporting.overview")).not.toBeInTheDocument();
    await user.click(step);
    expect(screen.getByText("reporting.overview")).toBeVisible();
  });

  it("renders model markdown without raw HTML, script links or remote images", () => {
    const { container } = render(
      <Thread
        busy={false}
        entries={[
          answer({
            text: [
              "<img src=x onerror=alert(1)>",
              "[run](javascript:alert(1)) and [docs](https://example.test/a)",
              "![chart](https://tracker.example.test/p.png)",
            ].join("\n\n"),
          }),
        ]}
      />,
    );
    expect(container.querySelector("img")).toBeNull();
    expect(screen.queryByRole("link", { name: "run" })).not.toBeInTheDocument();
    expect(screen.getByRole("link", { name: "docs" })).toHaveAttribute(
      "rel",
      "noopener noreferrer",
    );
    expect(screen.getByText("chart")).toBeVisible();
  });

  it("offers to resend only after the latest reply failed", async () => {
    const resend = vi.fn();
    const failed = answer({ id: "a-2", state: "failed", text: "The model is unavailable." });
    const { rerender } = render(<Thread busy={false} onResend={resend} entries={[failed]} />);
    await userEvent.click(screen.getByRole("button", { name: "Edit and resend" }));
    expect(resend).toHaveBeenCalledOnce();
    rerender(<Thread busy={false} onResend={resend} entries={[failed, answer()]} />);
    expect(screen.queryByRole("button", { name: "Edit and resend" })).not.toBeInTheDocument();
  });

  it("keeps a provider's raw payload closed under the failure in words", async () => {
    render(
      <Thread
        busy={false}
        entries={[
          answer({
            state: "failed",
            text: 'Copilot couldn\'t finish this response. HttpError: 400 Bad Request with message: {"error":{"type":"invalid_request_error"}}',
          }),
        ]}
      />,
    );
    expect(screen.getByText(/HttpError: 400 Bad Request$/)).toBeVisible();
    expect(screen.queryByText(/invalid_request_error/)).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Technical details" }));
    expect(screen.getByText(/invalid_request_error/)).toBeVisible();
  });

  it("offers copy on a finished reply only", () => {
    render(<Thread busy entries={[answer({ state: "streaming" })]} />);
    expect(screen.queryByRole("button", { name: "Copy reply" })).not.toBeInTheDocument();
  });

  it("moves between messages with the keyboard", async () => {
    const user = userEvent.setup();
    render(<Thread busy={false} entries={[answer(), answer({ id: "a-2", text: "Done." })]} />);
    const [first, second] = screen.getAllByRole("article");
    first!.focus();
    await user.keyboard("{PageDown}");
    expect(second).toHaveFocus();
    await user.keyboard("{Home}");
    expect(first).toHaveFocus();
  });
});
