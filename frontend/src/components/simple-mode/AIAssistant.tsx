import { useState } from "react";
import { ArrowRight, Bot, Lightbulb, Loader2 } from "lucide-react";
import { useAuthStore } from "@/lib/stores/auth-store";
import { useCopilotChat, useCopilotSuggestions } from "@/lib/hooks/useApi";
import { UpgradePrompt } from "@/components/shared/UpgradePrompt";
import type { CopilotSuggestion } from "@/types";

const quickActions = [
  "Categorise my recent transactions",
  "Show me this month's expenses",
  "Create an invoice",
  "Check my tax deadlines",
];

export function AIAssistant() {
  const activeEntity = useAuthStore((state) => state.activeEntity);
  const hasFeature = useAuthStore((s) => s.hasFeature);
  const { data: suggestions = [], isLoading } = useCopilotSuggestions(activeEntity?.id);
  const chat = useCopilotChat();
  const [lastAction, setLastAction] = useState<string | null>(null);

  async function handleQuickAction(action: string) {
    if (!activeEntity) return;
    setLastAction(action);
    try {
      await chat.mutateAsync({ entity_id: activeEntity.id, message: action });
    } finally {
      setLastAction(null);
    }
  }

  if (!hasFeature("copilot_chat")) {
    return (
      <div className="rounded-xl border border-gray-200 bg-white shadow-sm p-4">
        <UpgradePrompt feature="copilot_chat" requiredTier="Starter" compact={false} />
      </div>
    );
  }

  return (
    <div className="rounded-xl border border-gray-200 bg-white shadow-sm">
      <div className="flex items-center gap-2 border-b border-gray-200 px-4 py-3">
        <Bot className="h-5 w-5 text-credit-purple" />
        <h3 className="text-sm font-semibold text-gray-900">AI Assistant</h3>
      </div>

      {/* Quick actions */}
      <div className="border-b border-gray-100 px-4 py-3">
        <p className="mb-2 text-xs font-medium text-gray-500 uppercase">Quick Actions</p>
        <div className="flex flex-wrap gap-2">
          {quickActions.map((action) => (
            <button
              key={action}
              onClick={() => handleQuickAction(action)}
              disabled={chat.isPending}
              className="flex items-center gap-1 rounded-full border border-gray-200 px-3 py-1 text-xs text-gray-700 hover:bg-gray-50 hover:border-credit-purple hover:text-credit-purple transition-colors disabled:opacity-50"
            >
              {chat.isPending && lastAction === action && <Loader2 className="h-3 w-3 animate-spin" />}
              {action}
            </button>
          ))}
        </div>
      </div>

      {/* Suggestions */}
      <div className="px-4 py-3">
        <p className="mb-2 text-xs font-medium text-gray-500 uppercase">Suggestions</p>
        {isLoading ? (
          <div className="space-y-2">
            {[1, 2].map((i) => (
              <div key={i} className="h-10 rounded-lg bg-gray-100 animate-pulse" />
            ))}
          </div>
        ) : suggestions.length === 0 ? (
          <p className="text-sm text-gray-400 py-2">No suggestions yet. Try a quick action above.</p>
        ) : (
          <div className="space-y-2">
            {suggestions.slice(0, 3).map((s: CopilotSuggestion) => (
              <div key={s.id} className="flex items-center justify-between rounded-lg bg-gray-50 px-3 py-2">
                <div className="flex items-center gap-2 flex-1 min-w-0">
                  <Lightbulb className="h-4 w-4 flex-shrink-0 text-yellow-500" />
                  <span className="text-sm text-gray-700 truncate">{s.description}</span>
                  {s.requires_approval && (
                    <span className="flex-shrink-0 rounded-full bg-amber-100 px-1.5 py-0.5 text-xs text-amber-700">Review</span>
                  )}
                </div>
                <button className="flex-shrink-0 flex items-center gap-1 text-xs font-medium text-credit-purple hover:underline ml-2">
                  Review <ArrowRight className="h-3 w-3" />
                </button>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
}
