import { CopilotPanel } from "./CopilotPanel";
import { navigate, useSearch } from "../../lib/router";
import { useActiveTenant } from "../../lib/ui-hooks";

/** A URL identifies the real thread. Remount on scope changes so drafts and run events cannot cross workspaces. */
export function AskPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const search = useSearch();
  const params = new URLSearchParams(search);
  const conversationId = params.get("conversation");
  const prompt = params.get("prompt") ?? "";
  return (
    <CopilotPanel
      key={`${tenant}:${conversationId ?? "new"}:${prompt}`}
      tenant={tenant}
      conversationId={conversationId}
      initialPrompt={prompt}
      variant="page"
      onConversationStarted={(id) => navigate(`/app/ask?conversation=${encodeURIComponent(id)}`)}
    />
  );
}
