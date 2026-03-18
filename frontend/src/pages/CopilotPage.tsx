import { useState } from "react";
import { Bot, Send, Lightbulb } from "lucide-react";
import type { CopilotMessage, CopilotSuggestion } from "@/types";
import { clsx } from "clsx";

const pendingSuggestions: CopilotSuggestion[] = [
  { id: "s1", type: "categorise", description: "12 bank transactions need categorisation", payload: {}, status: "pending" },
  { id: "s2", type: "journal", description: "Auto-generated journal entry for March rent", payload: {}, status: "pending" },
  { id: "s3", type: "anomaly", description: "Unusual $4,500 transaction flagged for review", payload: {}, status: "pending" },
];

export function CopilotPage() {
  const [input, setInput] = useState("");
  const [messages, setMessages] = useState<CopilotMessage[]>([
    { id: "welcome", role: "assistant", content: "Hello! I'm your LedgerMind AI Copilot. I can help you categorise transactions, create journal entries, generate reports, and answer questions about your finances. What would you like to do?", timestamp: new Date().toISOString() },
  ]);

  function handleSend() {
    if (!input.trim()) return;
    const userMsg: CopilotMessage = { id: crypto.randomUUID(), role: "user", content: input, timestamp: new Date().toISOString() };
    setMessages((prev) => [...prev, userMsg]);
    setInput("");
    setTimeout(() => {
      const reply: CopilotMessage = { id: crypto.randomUUID(), role: "assistant", content: `I'll look into "${userMsg.content}" for you. Connect the backend API to enable full AI-powered financial analysis.`, timestamp: new Date().toISOString() };
      setMessages((prev) => [...prev, reply]);
    }, 500);
  }

  return (
    <div className="space-y-6">
      <h1 className="text-2xl font-bold text-gray-900">AI Copilot</h1>

      <div className="grid grid-cols-1 gap-6 lg:grid-cols-3">
        {/* Chat */}
        <div className="lg:col-span-2 flex flex-col rounded-xl border border-gray-200 bg-white shadow-sm" style={{ height: "600px" }}>
          <div className="flex items-center gap-2 border-b border-gray-200 px-4 py-3">
            <Bot className="h-5 w-5 text-credit-purple" />
            <span className="font-semibold text-gray-900">Financial Chat</span>
          </div>
          <div className="flex-1 overflow-y-auto p-4 space-y-3">
            {messages.map((msg) => (
              <div key={msg.id} className={clsx("rounded-lg px-4 py-3 text-sm", msg.role === "user" ? "ml-12 bg-debit-blue text-white" : "mr-12 bg-gray-100 text-gray-800")}>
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
              <button onClick={handleSend} className="rounded-lg bg-credit-purple px-4 py-2 text-white hover:bg-credit-purple/90">
                <Send className="h-4 w-4" />
              </button>
            </div>
          </div>
        </div>

        {/* Pending approvals */}
        <div className="rounded-xl border border-gray-200 bg-white shadow-sm">
          <div className="border-b border-gray-200 px-4 py-3">
            <h3 className="text-sm font-semibold text-gray-900">Pending Approvals</h3>
          </div>
          <div className="divide-y divide-gray-100">
            {pendingSuggestions.map((s) => (
              <div key={s.id} className="px-4 py-3">
                <div className="flex items-start gap-2">
                  <Lightbulb className="h-4 w-4 text-yellow-500 mt-0.5" />
                  <div className="flex-1">
                    <p className="text-sm text-gray-800">{s.description}</p>
                    <div className="mt-2 flex gap-2">
                      <button className="rounded px-2 py-1 text-xs font-medium text-ledger-green bg-green-50 hover:bg-green-100">
                        Approve
                      </button>
                      <button className="rounded px-2 py-1 text-xs font-medium text-ledger-red bg-red-50 hover:bg-red-100">
                        Reject
                      </button>
                      <button className="rounded px-2 py-1 text-xs font-medium text-gray-600 bg-gray-50 hover:bg-gray-100">
                        Review
                      </button>
                    </div>
                  </div>
                </div>
              </div>
            ))}
          </div>
        </div>
      </div>
    </div>
  );
}
