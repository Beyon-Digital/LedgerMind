//! AI requests in words: what a call was for, how it ended, and the text of what
//! was sent and answered. A record's text is shown as text and nothing else: it
//! is what people and models wrote, never markup to run.

import type { AiRecord, AiRecordPurpose, AiRecordStatus, JsonValue } from "@finops/api-client";

export const PURPOSE_WORDS: Record<AiRecordPurpose, string> = {
  chat: "Chat",
  copilot_chat: "Chat",
  trigger: "Automation",
  suggest: "Suggestion",
  reconcile: "Bank matching",
  document: "Document reading",
  eval: "Test run",
};

export const STATUS_WORDS: Record<AiRecordStatus, string> = {
  answered: "Answered",
  failed: "Failed",
  blocked: "Stopped by a content check",
  asked: "No answer",
};

export const purposeWords = (record: Pick<AiRecord, "purpose">): string =>
  PURPOSE_WORDS[record.purpose] ?? "Other";
export const statusWords = (record: Pick<AiRecord, "status">): string =>
  STATUS_WORDS[record.status] ?? "Other";

/** A calendar day where the person is, as the moments it runs between. */
export const dayStart = (day: string): string => new Date(`${day}T00:00:00`).toISOString();
export function dayEnd(day: string): string {
  const next = new Date(`${day}T00:00:00`);
  next.setDate(next.getDate() + 1);
  return next.toISOString();
}

export interface Said {
  who: "person" | "copilot" | "tool";
  text: string;
}

type Json = JsonValue | undefined;
const isObject = (value: Json): value is { [key: string]: JsonValue } =>
  value !== null && typeof value === "object" && !Array.isArray(value);

/** The words in one piece of a message; a tool call or a file says what it is. */
function wordsIn(piece: Json): string[] {
  if (typeof piece === "string") return [piece];
  if (Array.isArray(piece)) return piece.flatMap(wordsIn);
  if (!isObject(piece)) return [];
  if (typeof piece.text === "string") return [piece.text];
  if (isObject(piece.function) && typeof piece.function.name === "string") {
    return [`Used ${piece.function.name.replace(/_/g, " ")}`];
  }
  if (piece.removed !== undefined) return ["A file"];
  if (piece.content !== undefined) return wordsIn(piece.content);
  return [];
}

const isToolResult = (piece: Json): boolean =>
  isObject(piece) &&
  (piece.type === "toolresult" || piece.type === "tool_result" || piece.role === "tool");

/** The conversation a request carried, oldest first. */
export function conversationOf(request: JsonValue): Said[] {
  const messages = isObject(request) ? request.messages : undefined;
  if (!Array.isArray(messages)) return [];
  return messages.flatMap((message): Said[] => {
    if (!isObject(message)) return [];
    const pieces = Array.isArray(message.content) ? message.content : [message.content];
    const tool = message.role === "tool" || (pieces.length > 0 && pieces.every(isToolResult));
    const text = wordsIn(message.content).join("\n\n").trim();
    if (!text) return [];
    return [{ who: tool ? "tool" : message.role === "assistant" ? "copilot" : "person", text }];
  });
}

/** Our own instructions to the model. */
export function instructionsOf(request: JsonValue): string {
  if (!isObject(request)) return "";
  if (typeof request.instructions === "string") return request.instructions;
  const messages = Array.isArray(request.messages) ? request.messages : [];
  return messages
    .filter((message) => isObject(message) && message.role === "system")
    .flatMap((message) => wordsIn(isObject(message) ? message.content : null))
    .join("\n\n");
}

/** What came back. `null` when nothing was recorded. */
export function answerOf(answer: JsonValue): string | null {
  if (answer === null) return null;
  if (isObject(answer)) {
    if (typeof answer.error === "string") return answer.error;
    if (Array.isArray(answer.choices)) {
      return wordsIn(answer.choices.map((c) => (isObject(c) ? (c.message ?? null) : null))).join(
        "\n\n",
      );
    }
  }
  return wordsIn(answer).join("\n\n").trim() || null;
}
