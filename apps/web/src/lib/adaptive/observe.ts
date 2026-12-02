//! Learning from the query cache: every successful read teaches its counts, and
//! signing out forgets them.

import type { QueryClient } from "@tanstack/react-query";

import { onWorkspaceChange } from "../active-workspace";
import { factsFrom } from "./facts";
import { forgetEverything, recordFacts } from "./store";

export function bindAdaptiveLearning(client: QueryClient): () => void {
  const offQueries = client.getQueryCache().subscribe((event) => {
    if (event.type !== "updated" || event.action.type !== "success") return;
    const [root, tenant, ...path] = event.query.queryKey;
    if (root !== "lm" || typeof tenant !== "string") return;
    const facts = factsFrom(path, event.query.state.data);
    if (facts) recordFacts(tenant, facts);
  });
  const offWorkspace = onWorkspaceChange(({ sessionEnded }) => {
    if (sessionEnded) forgetEverything();
  });
  return () => {
    offQueries();
    offWorkspace();
  };
}
