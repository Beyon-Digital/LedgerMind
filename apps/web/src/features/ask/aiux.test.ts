import { describe, expect, it } from "vitest";
import { toSnapshot } from "./aiux";

const base: Parameters<typeof toSnapshot>[0] = {
  conversationId: "conversation-1",
  title: "Conversation",
  messages: [],
  liveRunId: "run-1",
  runStatus: "running",
  runError: null,
  streamEvents: [],
  streamTerminal: false,
  running: true,
  pendingProposalId: null,
  pendingAttachments: [],
};

describe("Copilot outcome rendering", () => {
  it("keeps a streamed answer visible when only a tool receipt is durable", () => {
    const snapshot = toSnapshot({
      ...base,
      messages: [
        {
          id: "tool-1",
          conversation_id: "conversation-1",
          run_id: "run-1",
          role: "tool",
          content: {},
          context_refs: [],
          attachment_ids: [],
          model_id: null,
          created_at: "2026-10-18T00:00:00+00:00",
        },
      ],
      streamEvents: [
        { sequence: 1, event_type: "message.delta", data: { text: "Your records show" } },
      ],
    });
    expect(snapshot.messages?.flatMap((message) => message.parts ?? [])).toContainEqual({
      type: "markdown",
      id: "run-1-stream",
      markdown: "Your records show",
    });
  });
  it("never turns a failed or unconfirmed tool into a completed tool", () => {
    const snapshot = toSnapshot({
      ...base,
      streamTerminal: true,
      running: false,
      runStatus: "failed",
      streamEvents: [
        {
          sequence: 1,
          event_type: "tool.started",
          data: { name: "Read invoice", tool_call_id: "a" },
        },
        {
          sequence: 2,
          event_type: "tool.failed",
          data: { name: "Read invoice", tool_call_id: "a" },
        },
        { sequence: 3, event_type: "tool.started", data: { name: "Read bill", tool_call_id: "b" } },
      ],
    });
    expect(snapshot.tools?.map((tool) => tool.status)).toEqual(["failed", "failed"]);
    expect(snapshot.tools?.[1]?.error?.message).toContain("not confirmed");
  });
  it("does not claim financial rollback merely because a run was cancelled", () => {
    const snapshot = toSnapshot({
      ...base,
      runStatus: "cancelled",
      running: false,
      streamTerminal: true,
    });
    const text = snapshot.messages
      ?.flatMap((message) => message.parts ?? [])
      .filter((part) => part.type === "markdown")
      .map((part) => part.markdown)
      .join(" ");
    expect(text).toContain("recorded outcome");
    expect(text).not.toMatch(/nothing (was )?(written|posted)|before it changed anything/i);
  });
});
