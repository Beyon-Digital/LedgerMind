import { useState } from "react";

import { contextSearch, recordFromSearch } from "../../app/copilot-record";
import { CopilotPanel } from "./CopilotPanel";
import { navigate, useSearch } from "../../lib/router";
import { useActiveTenant } from "../../lib/ui-hooks";

/** A URL identifies the real thread. Remount on scope changes so drafts and run events cannot cross workspaces.
 * Below 1280px a record screen opens Copilot here with the record in the address
 * (`?context=kind:id&label=...`), which becomes the composer's chip (requirement 7.3). */
export function AskPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const search = useSearch();
  const params = new URLSearchParams(search);
  const conversationId = params.get("conversation");
  const prompt = params.get("prompt") ?? "";
  const record = recordFromSearch(search);
  // Removing the chip sticks for this page and is carried into the thread's address.
  const [removed, setRemoved] = useState(false);
  const context = removed ? null : record;
  return (
    <CopilotPanel
      key={`${tenant}:${conversationId ?? "new"}:${prompt}`}
      tenant={tenant}
      conversationId={conversationId}
      initialPrompt={prompt}
      variant="page"
      context={context}
      onRemoveContext={() => setRemoved(true)}
      onConversationStarted={(id) =>
        navigate(
          `/app/ask?conversation=${encodeURIComponent(id)}${context ? `&${contextSearch(context)}` : ""}`,
        )
      }
    />
  );
}
