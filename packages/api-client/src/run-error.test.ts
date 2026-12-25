import { describe, expect, it } from "vitest";

import { runErrorText } from "./run-error";

describe("runErrorText", () => {
  it("keeps the server's words where they are written for people", () => {
    const message =
      "No AI provider is configured. An administrator sets one under AI providers.";
    expect(runErrorText({ code: "model_not_configured", message })).toBe(
      message,
    );
    expect(runErrorText({ code: "insufficient_credits", message })).toBe(
      message,
    );
    const stopped = "AI has been turned off for your account.";
    expect(runErrorText({ code: "ai_blocked", message: stopped })).toBe(
      stopped,
    );
  });

  it("never shows internal detail", () => {
    const message =
      "provider completion failed: ProviderError: error sending request for url (http://host.docker.internal:8080/claude/v1/messages)";
    expect(runErrorText({ code: "provider_unavailable", message })).toBe(
      "The AI service couldn't be reached. Try again.",
    );
    for (const code of ["internal", "something_new"]) {
      expect(runErrorText({ code, message })).toBe(
        "Something went wrong. Try again.",
      );
    }
    expect(runErrorText({ message })).toBe("Something went wrong. Try again.");
    expect(runErrorText(null)).toBe("Something went wrong. Try again.");
  });

  it("does not claim a change failed when that is unknown", () => {
    expect(runErrorText({ code: "execution_unknown" })).toContain(
      "couldn't confirm",
    );
  });
});
