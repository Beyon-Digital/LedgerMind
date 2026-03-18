import { useState } from "react";
import { Bot, X, Send } from "lucide-react";
import { clsx } from "clsx";
import type { CopilotMessage } from "@/types";

export function CopilotPanel() {
  const [open, setOpen] = useState(false);
  const [input, setInput] = useState("");
  const [messages, setMessages] = useState<CopilotMessage[]>([]);

  function handleSend() {
    if (!input.trim()) return;
    const userMsg: CopilotMessage = {
      id: crypto.randomUUID(),
      role: "user",
      content: input,
      timestamp: new Date().toISOString(),
    };
    setMessages((prev) => [...prev, userMsg]);
    setInput("");
    // Simulate assistant response
    setTimeout(() => {
      const assistantMsg: CopilotMessage = {
        id: crypto.randomUUID(),
        role: "assistant",
        content: `I understand you're asking about: "${userMsg.content}". I'm the LedgerMind AI Copilot — connect to the backend to enable full financial intelligence.`,
        timestamp: new Date().toISOString(),
      };
      setMessages((prev) => [...prev, assistantMsg]);
    }, 500);
  }

  return (
    <>
      {/* Toggle button */}
      {!open && (
        <button
          onClick={() => setOpen(true)}
          className="fixed bottom-6 right-6 z-50 flex h-14 w-14 items-center justify-center rounded-full bg-credit-purple text-white shadow-lg hover:bg-credit-purple/90"
          aria-label="Open AI Copilot"
        >
          <Bot className="h-6 w-6" />
        </button>
      )}

      {/* Panel */}
      {open && (
        <div className="fixed bottom-0 right-0 top-0 z-50 flex w-96 flex-col border-l border-gray-200 bg-white shadow-xl">
          <div className="flex items-center justify-between border-b border-gray-200 px-4 py-3">
            <div className="flex items-center gap-2">
              <Bot className="h-5 w-5 text-credit-purple" />
              <span className="font-semibold text-gray-900">AI Copilot</span>
            </div>
            <button onClick={() => setOpen(false)} className="text-gray-400 hover:text-gray-600">
              <X className="h-5 w-5" />
            </button>
          </div>

          <div className="flex-1 overflow-y-auto p-4 space-y-3">
            {messages.length === 0 && (
              <p className="text-sm text-gray-400 text-center mt-8">
                Ask me anything about your finances...
              </p>
            )}
            {messages.map((msg) => (
              <div
                key={msg.id}
                className={clsx(
                  "rounded-lg px-3 py-2 text-sm",
                  msg.role === "user"
                    ? "ml-8 bg-debit-blue text-white"
                    : "mr-8 bg-gray-100 text-gray-800",
                )}
              >
                {msg.content}
              </div>
            ))}
          </div>

          <div className="border-t border-gray-200 p-3">
            <div className="flex gap-2">
              <input
                value={input}
                onChange={(e) => setInput(e.target.value)}
                onKeyDown={(e) => e.key === "Enter" && handleSend()}
                placeholder="Ask about your finances..."
                className="flex-1 rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-credit-purple focus:outline-none focus:ring-1 focus:ring-credit-purple"
              />
              <button
                onClick={handleSend}
                className="rounded-lg bg-credit-purple px-3 py-2 text-white hover:bg-credit-purple/90"
              >
                <Send className="h-4 w-4" />
              </button>
            </div>
          </div>
        </div>
      )}
    </>
  );
}
