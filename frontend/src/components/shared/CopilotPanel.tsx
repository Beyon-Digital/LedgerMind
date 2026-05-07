import { useState } from "react";
import { Bot, Send, X, Loader2 } from "lucide-react";
import { clsx } from "clsx";
import { useAuthStore } from "@/lib/stores/auth-store";
import { useCopilotChat, useCopilotMessages } from "@/lib/hooks/useApi";

export function CopilotPanel() {
  const [open, setOpen] = useState(false);
  const [input, setInput] = useState("");
  const activeEntity = useAuthStore((state) => state.activeEntity);
  const { data: messages = [] } = useCopilotMessages(activeEntity?.id);
  const copilotChat = useCopilotChat();

  async function handleSend() {
    if (!input.trim() || !activeEntity) return;
    await copilotChat.mutateAsync({ entity_id: activeEntity.id, message: input });
    setInput("");
  }

  return (
    <>
      {!open && (
        <button
          type="button"
          onClick={() => setOpen(true)}
          className="fixed bottom-6 right-6 z-50 flex h-14 w-14 items-center justify-center rounded-full bg-credit-purple text-white shadow-lg hover:bg-credit-purple/90 hover:scale-105 transition-transform focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-credit-purple focus-visible:ring-offset-2"
          aria-label="Open AI Copilot"
          title="Open AI Copilot"
        >
          <Bot className="h-6 w-6" />
        </button>
      )}

      {open && (
        <div className="fixed bottom-0 right-0 top-0 z-50 flex w-96 flex-col border-l border-gray-200 bg-white shadow-xl">
          <div className="flex items-center justify-between border-b border-gray-200 px-4 py-3">
            <div className="flex items-center gap-2">
              <Bot className="h-5 w-5 text-credit-purple" />
              <span className="font-semibold text-gray-900">AI Copilot</span>
            </div>
            <button
              type="button"
              onClick={() => setOpen(false)}
              className="rounded-md p-1 text-gray-400 hover:bg-gray-100 hover:text-gray-600 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-gray-300"
              aria-label="Close Copilot"
              title="Close Copilot"
            >
              <X className="h-5 w-5" />
            </button>
          </div>

          <div className="flex-1 space-y-3 overflow-y-auto p-4">
            {messages.length === 0 && <p className="mt-8 text-center text-sm text-gray-400">Ask me anything about your finances...</p>}
            {messages.map((message) => (
              <div key={message.id} className={clsx("rounded-lg px-3 py-2 text-sm", message.role === "user" ? "ml-8 bg-debit-blue text-white" : "mr-8 bg-gray-100 text-gray-800")}>
                {message.content}
              </div>
            ))}
          </div>

          <div className="border-t border-gray-200 p-3">
            <div className="flex gap-2">
              <input value={input} onChange={(e) => setInput(e.target.value)} onKeyDown={(e) => e.key === "Enter" && handleSend()} placeholder="Ask about your finances..." className="flex-1 rounded-lg border border-gray-300 px-3 py-2 text-sm focus:border-credit-purple focus:outline-none focus:ring-1 focus:ring-credit-purple" />
              <button
                type="button"
                onClick={handleSend}
                disabled={copilotChat.isPending || !input.trim()}
                className="rounded-lg bg-credit-purple px-3 py-2 text-white hover:bg-credit-purple/90 disabled:opacity-50 disabled:cursor-not-allowed focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-credit-purple focus-visible:ring-offset-2"
                aria-label="Send message"
                title="Send message"
              >
                {copilotChat.isPending ? <Loader2 className="h-4 w-4 animate-spin" /> : <Send className="h-4 w-4" />}
              </button>
            </div>
          </div>
        </div>
      )}
    </>
  );
}
