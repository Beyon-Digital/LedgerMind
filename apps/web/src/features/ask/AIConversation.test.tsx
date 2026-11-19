import { act, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AIConversation, EmitterSession } from "@finops/ui/aiux";

import { toSnapshot } from "./aiux";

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

describe("a conversation an automatic run started", () => {
  const message = (over: Record<string, unknown>) => ({
    id: "m1",
    conversation_id: "c1",
    run_id: "run-1",
    role: "user",
    content: {},
    context_refs: [],
    attachment_ids: [],
    model_id: null,
    created_at: "2026-11-19T07:00:00+00:00",
    ...over,
  });
  const snapshot = (kind: string) =>
    toSnapshot({
      conversationId: "c1",
      title: "Document received",
      messages: [
        message({
          id: "m1",
          content: {
            type: "trigger",
            kind,
            text: "A document was uploaded and read. Propose exactly one ap.draft_bill for it.",
          },
        }),
        message({
          id: "m2",
          role: "assistant",
          content: { type: "text", text: "I drafted a bill for Acme." },
        }),
      ],
      liveRunId: null,
      runStatus: undefined,
      runError: null,
      streamEvents: [],
      streamTerminal: true,
      running: false,
      pendingProposalId: null,
      pendingAttachments: [],
    });

  it("says what started it instead of showing the instruction as the person's own words", () => {
    render(
      <AIConversation
        session={new EmitterSession(snapshot("DOCUMENT_REGISTERED"))}
        header={null}
        composer={null}
      />,
    );
    expect(screen.getByText("Started automatically: supplier bill uploaded")).toBeVisible();
    expect(screen.getByText("I drafted a bill for Acme.")).toBeVisible();
    // The fixed instruction is not shown, and nothing reads as written by "You".
    expect(screen.queryByText(/Propose exactly one ap\.draft_bill/)).not.toBeInTheDocument();
    expect(screen.queryByRole("article", { name: /^You message/ })).not.toBeInTheDocument();
    expect(screen.getByRole("article", { name: /^System message/ })).toBeVisible();
  });

  it("names each kind of trigger, and still reads as automatic for one it does not know", () => {
    const labels = (kind: string) =>
      snapshot(kind)
        .messages?.flatMap((m) => m.parts ?? [])
        .flatMap((part) => (part.type === "status" ? [part.text] : []));
    expect(labels("BANK_IMPORT_COMMITTED")).toEqual(["Started automatically: bank import"]);
    expect(labels("DAILY_SWEEP")).toEqual(["Started automatically: daily review"]);
    expect(labels("SOMETHING_ELSE")).toEqual(["Started automatically"]);
  });
});
