import { describe, expect, it } from "vitest";
import type { JsonValue } from "@finops/api-client";

import { answerOf, conversationOf, dayEnd, dayStart, instructionsOf } from "./words";

describe("the text of a record", () => {
  const request: JsonValue = {
    model: "m",
    instructions: "Be brief.",
    messages: [
      { role: "user", content: [{ type: "text", text: "What do we owe?" }] },
      {
        role: "assistant",
        content: [{ id: "1", function: { name: "list_bills", arguments: { q: "x" } } }],
      },
      { role: "user", content: [{ type: "toolresult", id: "1", content: [{ text: "2 bills" }] }] },
      {
        role: "user",
        content: [
          { type: "text", text: "And this one?" },
          { type: "image", data: { type: "base64", removed: { encoded_bytes: 10 } } },
        ],
      },
    ],
    tools: ["list_bills"],
  };

  it("tells apart the person, Copilot and what the books answered", () => {
    expect(conversationOf(request)).toEqual([
      { who: "person", text: "What do we owe?" },
      { who: "copilot", text: "Used list bills" },
      { who: "tool", text: "2 bills" },
      { who: "person", text: "And this one?" },
    ]);
    expect(instructionsOf(request)).toBe("Be brief.");
  });

  it("reads an answer, an error and a relayed answer, and says when there is none", () => {
    expect(answerOf({ content: [{ type: "text", text: "Two bills." }] })).toBe("Two bills.");
    expect(answerOf({ error: "timeout" })).toBe("timeout");
    expect(answerOf({ choices: [{ message: { role: "assistant", content: "Hi" } }] })).toBe("Hi");
    expect(answerOf(null)).toBeNull();
  });

  it("survives shapes it does not know", () => {
    const odds: JsonValue[] = [
      null,
      1,
      "x",
      [],
      {},
      { messages: "x" },
      { messages: [1, null, {}] },
    ];
    for (const odd of odds) {
      expect(conversationOf(odd)).toEqual([]);
      expect(typeof instructionsOf(odd)).toBe("string");
    }
  });
});

it("covers the whole of the last day and nothing of the next", () => {
  expect(dayEnd("2026-12-24")).toBe(dayStart("2026-12-25"));
  expect(new Date(dayStart("2026-12-24")).getHours()).toBe(0);
});
