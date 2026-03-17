"use client";

import { useState } from "react";

export function CopilotPanel(): JSX.Element {
  const [prompt, setPrompt] = useState("");
  const [history, setHistory] = useState<string[]>([]);

  return (
    <aside>
      <h3>Copilot</h3>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          if (!prompt.trim()) {
            return;
          }
          setHistory((previous) => [...previous, prompt]);
          setPrompt("");
        }}
      >
        <input value={prompt} onChange={(event) => setPrompt(event.target.value)} placeholder="Ask about your ledger..." />
        <button type="submit">Send</button>
      </form>
      <ul>
        {history.map((item, index) => (
          <li key={`${item}-${index}`}>{item}</li>
        ))}
      </ul>
    </aside>
  );
}
