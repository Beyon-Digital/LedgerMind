import { useState } from "react";
import { Bot, Lightbulb, ArrowRight } from "lucide-react";
import type { CopilotSuggestion } from "@/types";

const quickActions = [
  "Categorise my recent transactions",
  "Show me this month's expenses",
  "Create an invoice",
  "Check my tax deadlines",
];

export function AIAssistant() {
  const [suggestions] = useState<CopilotSuggestion[]>([
    { id: "1", type: "categorise", description: "12 uncategorised transactions from ANZ", payload: {}, status: "pending" },
    { id: "2", type: "invoice", description: "Recurring invoice due for Client ABC", payload: {}, status: "pending" },
  ]);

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
              className="rounded-full border border-gray-200 px-3 py-1 text-xs text-gray-700 hover:bg-gray-50 hover:border-credit-purple hover:text-credit-purple transition-colors"
            >
              {action}
            </button>
          ))}
        </div>
      </div>

      {/* Suggestions */}
      <div className="px-4 py-3">
        <p className="mb-2 text-xs font-medium text-gray-500 uppercase">Suggestions</p>
        <div className="space-y-2">
          {suggestions.map((s) => (
            <div key={s.id} className="flex items-center justify-between rounded-lg bg-gray-50 px-3 py-2">
              <div className="flex items-center gap-2">
                <Lightbulb className="h-4 w-4 text-yellow-500" />
                <span className="text-sm text-gray-700">{s.description}</span>
              </div>
              <button className="flex items-center gap-1 text-xs font-medium text-credit-purple hover:underline">
                Review <ArrowRight className="h-3 w-3" />
              </button>
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}
