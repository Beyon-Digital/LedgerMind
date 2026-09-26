import { useRef, useState } from "react";

import { Badge, Button } from "./primitives";
import { readAccessToken } from "../lib/auth";
import { runtimeConfig } from "../lib/runtime-config";

interface Message {
  id: number;
  role: "user" | "assistant";
  text: string;
  tool?: string;
  toolStatus?: "Working" | "Done";
  tools?: string[];
}

export function Copilot({
  open,
  onClose,
}: {
  open: boolean;
  onClose: () => void;
}): React.JSX.Element | null {
  const [mode, setMode] = useState<"Ask" | "Analyze" | "Agent">("Ask");
  const [model, setModel] = useState("Auto");
  const [prompt, setPrompt] = useState("");
  const [messages, setMessages] = useState<Message[]>([
    {
      id: 1,
      role: "assistant",
      text: "Good morning. I can explain your numbers, find what needs attention, or prepare a change for your review.",
    },
  ]);
  const [approval, setApproval] = useState(false);
  const [working, setWorking] = useState(false);
  const nextId = useRef(10);
  const submit = async (text = prompt) => {
    if (!text.trim()) return;
    const userId = nextId.current++;
    const answerId = nextId.current++;
    const initialAnswer =
      mode === "Agent"
        ? "I’m planning a read-only investigation across your workspace…"
        : mode === "Analyze"
          ? "I’m reading the latest workspace activity…"
          : "I’m checking the workspace context…";
    setMessages((current) => [
      ...current,
      { id: userId, role: "user", text },
      {
        id: answerId,
        role: "assistant",
        text: initialAnswer,
        tool: mode === "Analyze" || mode === "Agent" ? "Grounding in workspace records" : undefined,
        toolStatus: mode === "Analyze" || mode === "Agent" ? "Working" : undefined,
      },
    ]);
    setPrompt("");
    setWorking(true);
    let answer = "";
    let plannedTools: string[] = [];
    try {
      const token = readAccessToken();
      if (token) {
        const response = await fetch(`${runtimeConfig().apiBaseUrl}/api/v1/copilot/chat`, {
          method: "POST",
          headers: { "content-type": "application/json", authorization: `Bearer ${token}` },
          body: JSON.stringify({ message: text, mode: mode.toLowerCase(), model }),
        });
        if (!response.ok) throw new Error(`Copilot request failed (${response.status}).`);
        const result = (await response.json()) as {
          turn?: { assistant_answer?: string };
          planned_tools?: Array<{ name?: string }>;
        };
        answer = result.turn?.assistant_answer?.trim() || "Copilot returned no answer.";
        plannedTools =
          result.planned_tools
            ?.map((tool) => tool.name)
            .filter((name): name is string => Boolean(name)) ?? [];
      } else {
        throw new Error("Sign in to use workspace Copilot.");
      }
    } catch (reason) {
      answer =
        reason instanceof Error ? reason.message : "Copilot could not complete this request.";
    } finally {
      setMessages((current) =>
        current.map((message) =>
          message.id === answerId
            ? {
                ...message,
                text: answer,
                tools: plannedTools,
                toolStatus: message.tool ? "Done" : undefined,
              }
            : message,
        ),
      );
      setWorking(false);
    }
    if (mode === "Agent") setApproval(false);
  };
  return (
    <aside className={`copilot-panel ${open ? "is-open" : ""}`} aria-label="LedgerMind Copilot">
      <header className="copilot-header">
        <div>
          <span className="eyebrow">Copilot</span>
          <h2>Workspace assistant</h2>
        </div>
        <button className="icon-button desktop-close" onClick={onClose} aria-label="Close Copilot">
          ×
        </button>
      </header>
      <div className="copilot-toolbar">
        <button
          className="select-pill"
          aria-label="Choose Copilot model"
          onClick={() => setModel(model === "Auto" ? "OpenRouter recommended" : "Auto")}
        >
          ◈ {model}
        </button>
        <button
          className="select-pill"
          aria-label="Choose Copilot mode"
          onClick={() => setMode(mode === "Ask" ? "Analyze" : mode === "Analyze" ? "Agent" : "Ask")}
        >
          ⌁ {mode}
        </button>
      </div>
      <div className="copilot-thread" aria-live="polite">
        {messages.map((message) => (
          <article key={message.id} className={`message ${message.role}`}>
            <div className="message-mark">{message.role === "assistant" ? "L" : "You"}</div>
            <div className="message-body">
              <p>{message.text}</p>
              {message.tool && (
                <div className="tool-card">
                  <span className="tool-dot" />
                  {message.tool}
                  <span className="tool-status">{message.toolStatus ?? "Done"}</span>
                </div>
              )}
              {message.tools && message.tools.length > 0 && (
                <div className="tool-card">
                  <span className="tool-dot" />
                  Planned read tools: {message.tools.join(", ")}
                </div>
              )}
            </div>
          </article>
        ))}
        {approval && (
          <div className="proposal-card">
            <div className="proposal-head">
              <span>Action proposal</span>
              <Badge tone="warning">Needs review</Badge>
            </div>
            <strong>Prepare a receivables follow-up</strong>
            <p>
              Draft a reminder for 4 overdue invoices. No message or ledger change will happen until
              you approve.
            </p>
            <div className="proposal-actions">
              <Button variant="outline" onClick={() => setApproval(false)}>
                Reject
              </Button>
              <Button onClick={() => setApproval(false)}>Approve draft</Button>
            </div>
          </div>
        )}
        <div className="prompt-grid">
          <button onClick={() => void submit("What needs attention today?")}>
            What needs attention?
          </button>
          <button onClick={() => void submit("Explain this month’s cash movement")}>
            Explain cash movement
          </button>
          <button onClick={() => void submit("Find overdue invoices")}>
            Find overdue invoices
          </button>
        </div>
      </div>
      <form
        className="composer"
        onSubmit={(event) => {
          event.preventDefault();
          void submit();
        }}
      >
        <textarea
          value={prompt}
          onChange={(event) => setPrompt(event.target.value)}
          placeholder={
            mode === "Agent" ? "Give the agent a research task…" : "Ask about your workspace…"
          }
          rows={2}
        />
        <div className="composer-bottom">
          <span>↗ Attach context</span>
          <button type="submit" className="send-button" aria-label="Send" disabled={working}>
            ↑
          </button>
        </div>
      </form>
    </aside>
  );
}
