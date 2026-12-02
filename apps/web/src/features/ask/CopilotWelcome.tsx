//! The empty thread: a greeting and a few places to start. Choosing one fills the
//! composer; it never sends.

import { useMemo, useSyncExternalStore } from "react";
import { Button } from "@finops/ui/primitives";

import { readMemory, recordVisit, subscribeMemory } from "../../lib/adaptive/store";
import type { RunMode } from "../../lib/copilot-api";
import { useActiveTenant } from "../../lib/ui-hooks";
import { promptTarget, rankPrompts } from "./prompts";

export function CopilotGreeting({ docked }: { docked: boolean }): React.JSX.Element {
  // The page's own title is in the app header; this is the thread's greeting.
  return (
    <h2 className={`text-center font-semibold text-text ${docked ? "text-xl" : "text-3xl"}`}>
      What can I help with?
    </h2>
  );
}

export function CopilotSuggestions({
  docked,
  onChoose,
}: {
  docked: boolean;
  onChoose: (prompt: string, mode: RunMode) => void;
}): React.JSX.Element | null {
  const tenant = useActiveTenant();
  const facts = useSyncExternalStore(subscribeMemory, () => readMemory(tenant).facts);
  // Choices are read when the thread opens, so a tap does not reshuffle them.
  const visits = useMemo(() => readMemory(tenant).visits, [tenant]);
  const prompts = useMemo(() => rankPrompts(facts, visits, Date.now()), [facts, visits]);
  if (prompts.length === 0) return null;
  return (
    <div
      role="group"
      aria-label="Suggested prompts"
      className={docked ? "grid gap-2" : "grid gap-2 sm:grid-cols-2"}
    >
      {prompts.map((prompt) => (
        <Button
          key={prompt.id}
          className="h-auto justify-start gap-3 whitespace-normal border-border px-4 py-3 text-left pointer-coarse:h-auto"
          onClick={() => {
            recordVisit(tenant, promptTarget(prompt.id), "/app/ask");
            onChoose(prompt.prompt, prompt.mode);
          }}
        >
          <prompt.icon aria-hidden="true" className="text-accent" />
          {prompt.title}
        </Button>
      ))}
    </div>
  );
}
