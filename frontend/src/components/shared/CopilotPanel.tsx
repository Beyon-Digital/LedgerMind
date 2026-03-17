"use client";

import { useState } from "react";

export function CopilotPanel(): JSX.Element {
  const [prompt, setPrompt] = useState("");
  const [history, setHistory] = useState<Array<{ id: string; text: string }>>([]);
  const createPromptId = (): string =>
    typeof crypto !== "undefined" && typeof crypto.randomUUID === "function"
      ? crypto.randomUUID()
      : `prompt-${Date.now()}`;

  return (
    <aside>
      <h3>Copilot</h3>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          if (!prompt.trim()) {
            return;
          }
          setHistory((previous) => [...previous, { id: createPromptId(), text: prompt }]);
          setPrompt("");
        }}
      >
        <input value={prompt} onChange={(event) => setPrompt(event.target.value)} placeholder="Ask about your ledger..." />
        <button type="submit">Send</button>
      </form>
      <ul>
        {history.map((item) => (
          <li key={item.id}>{item.text}</li>
        ))}
      </ul>
    </aside>
  );
}
