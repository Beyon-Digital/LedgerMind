import { messageText, streamedText } from "../stream-text";

const delta = (sequence: number, text: string, turn?: number) => ({
  sequence,
  event_type: "message.delta",
  data: turn === undefined ? { delta: text } : { delta: text, turn },
});

describe("streamed answer text", () => {
  it("joins the deltas of a single turn in order", () => {
    expect(
      streamedText([
        delta(2, "Your ", 1),
        delta(3, "books ", 1),
        delta(4, "balance.", 1),
      ]),
    ).toBe("Your books balance.");
  });

  it("hides the text of an earlier turn once a later turn starts", () => {
    const events = [
      delta(2, "Let me check ", 1),
      delta(3, "the books.", 1),
      {
        sequence: 4,
        event_type: "tool.started",
        data: { name: "trial_balance" },
      },
      delta(5, "They ", 2),
      delta(6, "balance.", 2),
    ];
    expect(streamedText(events.slice(0, 3))).toBe("Let me check the books.");
    expect(streamedText(events)).toBe("They balance.");
  });

  it("still joins deltas that carry no turn", () => {
    expect(streamedText([delta(2, "Hel"), delta(3, "lo")])).toBe("Hello");
    expect(
      streamedText([
        { sequence: 2, event_type: "message.delta", data: { text: "Hello" } },
      ]),
    ).toBe("Hello");
  });

  it("counts a missing turn as turn 0", () => {
    expect(streamedText([delta(2, "old "), delta(3, "new", 1)])).toBe("new");
  });

  it("ignores events that are not deltas", () => {
    expect(
      streamedText([
        { sequence: 1, event_type: "run.started", data: { mode: "ask" } },
        delta(2, "Hi", 1),
      ]),
    ).toBe("Hi");
  });
});

describe("message text", () => {
  it("reads a string or the first text-like field", () => {
    expect(messageText("plain")).toBe("plain");
    expect(messageText({ type: "text", text: "hello" })).toBe("hello");
    expect(messageText({ other: 1 })).toBe("");
    expect(messageText(null)).toBe("");
  });
});
