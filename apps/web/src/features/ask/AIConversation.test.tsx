import { act, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AIConversation, EmitterSession } from "@finops/ui/aiux";

afterEach(() => vi.restoreAllMocks());

describe("conversation scroll placement", () => {
  it("opens empty guidance at the top, follows a new answer, and resets a cleared thread", () => {
    vi.spyOn(HTMLElement.prototype, "scrollHeight", "get").mockReturnValue(900);
    const session = new EmitterSession({ messages: [] });
    render(
      <AIConversation
        session={session}
        header={null}
        composer={null}
        emptyState={<h1>Ask your books</h1>}
      />,
    );
    const feed = screen.getByRole("feed", { name: "Conversation" });
    expect(feed.scrollTop).toBe(0);
    act(() =>
      session.update({
        messages: [
          {
            id: "synthetic-answer",
            role: "assistant",
            status: "complete",
            parts: [{ type: "markdown", id: "synthetic-part", markdown: "Synthetic answer" }],
          },
        ],
      }),
    );
    expect(feed.scrollTop).toBe(900);
    act(() => session.update({ messages: [] }));
    expect(feed.scrollTop).toBe(0);
  });
});
