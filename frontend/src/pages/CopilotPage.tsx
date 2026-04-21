import { useMemo, useState } from "react";
import { Bot, Lightbulb, Loader2, Send, Sparkles } from "lucide-react";
import { clsx } from "clsx";
import { useAuthStore } from "@/lib/stores/auth-store";
import {
  useCopilotChat,
  useCopilotMessages,
  useCopilotSuggestions,
  usePipelineStatus,
  useRunPipeline,
  useUpdateCopilotSuggestion,
} from "@/lib/hooks/useApi";
import { UpgradePrompt } from "@/components/shared/UpgradePrompt";
import type { CopilotMessage } from "@/types";

export function CopilotPage() {
  const activeEntity = useAuthStore((state) => state.activeEntity);
  const hasFeature = useAuthStore((s) => s.hasFeature);
  const { data: persistedMessages = [] } = useCopilotMessages(activeEntity?.id);
  const { data: suggestions = [] } = useCopilotSuggestions(activeEntity?.id);
  const copilotChat = useCopilotChat();
  const approve = useUpdateCopilotSuggestion("approve");
  const reject = useUpdateCopilotSuggestion("reject");
  const runAiPipeline = useRunPipeline("ai-suggestions");
  const [input, setInput] = useState("");
  const [pipelineTaskId, setPipelineTaskId] = useState<string | undefined>();
  const { data: pipelineTask } = usePipelineStatus(pipelineTaskId);
  const pipelineRunning = pipelineTask && !["completed", "failed", "success"].includes(pipelineTask.status);

  const welcomeMessage = useMemo<CopilotMessage[]>(
    () => [
      {
        id: "welcome",
        role: "assistant",
        content:
          "Hello! I'm your LedgerMind AI Copilot. Ask for help with categorisation, invoices, payroll, or reconciliation and I'll propose actions backed by the API.",
        timestamp: new Date().toISOString(),
      },
    ],
    [],
  );
  const messages =
    persistedMessages.length > 0 ? [...welcomeMessage, ...persistedMessages] : welcomeMessage;

  async function handleSend() {
    if (!input.trim() || !activeEntity) return;
    await copilotChat.mutateAsync({ entity_id: activeEntity.id, message: input });
    setInput("");
  }

  async function handleRefresh() {
    if (!activeEntity) return;
    const result = await runAiPipeline.mutateAsync({ entity_id: activeEntity.id });
    if (result.taskId) setPipelineTaskId(result.taskId);
  }

  return (
    <div className="space-y-6">
      <div className="flex items-center justify-between">
        <h1 className="text-2xl font-bold text-gray-900">AI Copilot</h1>
        <button
          onClick={handleRefresh}
          disabled={runAiPipeline.isPending || !!pipelineRunning}
          className="flex items-center gap-2 rounded-lg bg-credit-purple px-4 py-2 text-sm font-medium text-white hover:bg-credit-purple/90 disabled:opacity-60"
        >
          {(runAiPipeline.isPending || pipelineRunning) && (
            <Loader2 className="h-4 w-4 animate-spin" />
          )}
          {pipelineRunning ? "Refreshing…" : "Refresh suggestions"}
        </button>
      </div>

      {!hasFeature("ai_pipeline") && (
        <UpgradePrompt feature="ai_pipeline" requiredTier="Growth" compact />
      )}

      <div className="grid grid-cols-1 gap-6 lg:grid-cols-3">
        {/* Chat */}
        <div
          className="lg:col-span-2 flex flex-col rounded-xl border border-gray-200 bg-white shadow-sm"
          style={{ height: "600px" }}
        >
          <div className="flex items-center gap-2 border-b border-gray-200 px-4 py-3">
            <Bot className="h-5 w-5 text-credit-purple" />
            <span className="font-semibold text-gray-900">Financial Chat</span>
          </div>
          <div className="flex-1 space-y-3 overflow-y-auto p-4">
            {messages.map((message) => (
              <div
                key={message.id}
                className={clsx(
                  "rounded-lg px-4 py-3 text-sm",
                  message.role === "user"
                    ? "ml-12 bg-debit-blue text-white"
                    : "mr-12 bg-gray-100 text-gray-800",
                )}
              >
                {message.content}
              </div>
            ))}
            {copilotChat.isPending && (
              <div className="mr-12 flex items-center gap-2 rounded-lg bg-gray-100 px-4 py-3 text-sm text-gray-500">
                <Loader2 className="h-4 w-4 animate-spin" />
                Thinking…
              </div>
            )}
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
                disabled={copilotChat.isPending}
                className="rounded-lg bg-credit-purple px-4 py-2 text-white hover:bg-credit-purple/90 disabled:opacity-60"
              >
                <Send className="h-4 w-4" />
              </button>
            </div>
          </div>
        </div>

        {/* Suggestions / Approvals */}
        <div className="rounded-xl border border-gray-200 bg-white shadow-sm">
          <div className="border-b border-gray-200 px-4 py-3">
            <h3 className="text-sm font-semibold text-gray-900">Pending Approvals</h3>
          </div>
          <div className="divide-y divide-gray-100">
            {suggestions.length === 0 ? (
              <p className="px-4 py-6 text-sm text-gray-500">No suggestions yet.</p>
            ) : (
              suggestions.map((suggestion) => (
                <div key={suggestion.id} className="px-4 py-3">
                  <div className="flex items-start gap-2">
                    <Lightbulb className="mt-0.5 h-4 w-4 flex-shrink-0 text-yellow-500" />
                    <div className="flex-1 min-w-0">
                      <div className="flex items-center gap-1.5 flex-wrap">
                        <p className="text-sm text-gray-800">{suggestion.description}</p>
                        {suggestion.ai_generated && (
                          <span title="AI generated">
                            <Sparkles className="h-3 w-3 text-credit-purple" />
                          </span>
                        )}
                        {suggestion.requires_approval && (
                          <span className="rounded-full bg-amber-100 px-1.5 py-0.5 text-xs text-amber-700">
                            Needs approval
                          </span>
                        )}
                      </div>
                      {suggestion.rationale && (
                        <p className="mt-0.5 text-xs text-gray-400 italic">{suggestion.rationale}</p>
                      )}
                      <p className="mt-1 text-xs text-gray-500">Status: {suggestion.status}</p>
                      <div className="mt-2 flex gap-2">
                        <button
                          onClick={() => approve.mutate({ suggestionId: suggestion.id })}
                          disabled={approve.isPending}
                          className="rounded bg-green-50 px-2 py-1 text-xs font-medium text-ledger-green hover:bg-green-100 disabled:opacity-50"
                        >
                          Approve
                        </button>
                        <button
                          onClick={() => reject.mutate({ suggestionId: suggestion.id })}
                          disabled={reject.isPending}
                          className="rounded bg-red-50 px-2 py-1 text-xs font-medium text-ledger-red hover:bg-red-100 disabled:opacity-50"
                        >
                          Reject
                        </button>
                      </div>
                    </div>
                  </div>
                </div>
              ))
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
