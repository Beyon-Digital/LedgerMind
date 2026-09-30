import { useCallback, useEffect, useRef, useState } from "react";

import { accountingApi } from "../lib/accounting-api";
import { activeTenantId, onWorkspaceChange, workspaceEpoch } from "../lib/active-workspace";

interface Message {
  id: number;
  role: "user" | "assistant";
  text: string;
  tool?: string;
  toolStatus?: "Working" | "Done";
  tools?: string[];
}

/** The current tenant's persisted thread key — sessions are owner+tenant
 * scoped server-side, so each workspace keeps its own conversation. */
function sessionStorageKey(): string {
  return `ledgermind.copilot_session.${activeTenantId() ?? "default"}`;
}

const GREETING: Omit<Message, "id"> = {
  role: "assistant",
  text: "Good morning. I can explain your numbers, find what needs attention, or prepare a change for your review.",
};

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
  const [working, setWorking] = useState(false);
  const nextId = useRef(10);
  // Synchronous in-flight guard: `working` state settles a render later, so
  // rapid re-entry (chips, Enter, double submit) must be blocked on a ref.
  const inFlight = useRef(false);
  // Server-owned conversation thread: first turn mints the session id, the
  // server echoes it, and every later turn reuses it (owner-scoped).
  const sessionId = useRef<string | undefined>(undefined);
  // Fetch + render the persisted thread for the CURRENT tenant: the panel
  // never used to reload history, so a close/reopen (or reload) showed an
  // empty conversation even though turns are stored server-side. A stale
  // or foreign id clears its own storage key instead of erroring.
  const restoring = useRef(false);
  const restoreThread = useCallback(async () => {
    const key = sessionStorageKey();
    const stored = localStorage.getItem(key);
    if (!stored || restoring.current) return;
    restoring.current = true;
    const epoch = workspaceEpoch();
    try {
      const session = await accountingApi.copilotSession(stored);
      if (workspaceEpoch() !== epoch) return;
      sessionId.current = stored;
      const turns = session.turns ?? [];
      if (turns.length === 0) return;
      const restored: Message[] = [{ id: 1, ...GREETING }];
      let next = 2;
      for (const turn of turns) {
        restored.push({ id: next++, role: "user", text: turn.user_message });
        restored.push({ id: next++, role: "assistant", text: turn.assistant_answer });
      }
      nextId.current = next;
      setMessages(restored);
    } catch {
      // Drop THIS tenant's stale/foreign id — the key was captured before
      // any mid-fetch switch, so the new workspace's session is untouched.
      localStorage.removeItem(key);
    } finally {
      restoring.current = false;
    }
  }, []);
  useEffect(() => {
    void restoreThread();
    // A workspace switch must never carry the previous tenant's thread: the
    // session id is owner-scoped, and the visible transcript belongs to the
    // tenant that produced it. Reset, then restore the NEW tenant's thread.
    return onWorkspaceChange(() => {
      sessionId.current = undefined;
      nextId.current = 10;
      setMessages([{ id: 1, ...GREETING }]);
      void restoreThread();
    });
  }, [restoreThread]);
  const newThread = () => {
    localStorage.removeItem(sessionStorageKey());
    sessionId.current = undefined;
    nextId.current = 10;
    setMessages([{ id: 1, ...GREETING }]);
  };
  const submit = async (text = prompt) => {
    if (inFlight.current || !text.trim()) return;
    inFlight.current = true;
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
    const epochAtSubmit = workspaceEpoch();
    try {
      // request() attaches authorization + the explicit x-tenant-id workspace.
      const result = await accountingApi.chat({
        message: text,
        mode: mode.toLowerCase(),
        model,
        session_id: sessionId.current,
      });
      // A response finishing after a workspace switch belongs to the old
      // thread — never restore its session id onto the new workspace.
      if (result.session_id && workspaceEpoch() === epochAtSubmit) {
        sessionId.current = result.session_id;
        localStorage.setItem(sessionStorageKey(), result.session_id);
      }
      answer = result.turn?.assistant_answer?.trim() || "Copilot returned no answer.";
      plannedTools =
        result.planned_tools
          ?.map((tool) => tool.name)
          .filter((name): name is string => Boolean(name)) ?? [];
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
      inFlight.current = false;
    }
  };
  return (
    <aside className={`copilot-panel ${open ? "is-open" : ""}`} aria-label="LedgerMind Copilot">
      <header className="copilot-header">
        <div>
          <span className="eyebrow">Copilot</span>
          <h2>Workspace assistant</h2>
        </div>
        <button
          className="icon-button"
          onClick={newThread}
          aria-label="New conversation"
          title="New conversation"
        >
          +
        </button>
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

        <div className="prompt-grid">
          <button disabled={working} onClick={() => void submit("What needs attention today?")}>
            What needs attention?
          </button>
          <button
            disabled={working}
            onClick={() => void submit("Explain this month’s cash movement")}
          >
            Explain cash movement
          </button>
          <button
            disabled={working}
            onClick={() => void submit("Summarize recent journal activity")}
          >
            Summarize journal activity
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
          <span />
          <button type="submit" className="send-button" aria-label="Send" disabled={working}>
            ↑
          </button>
        </div>
      </form>
    </aside>
  );
}
