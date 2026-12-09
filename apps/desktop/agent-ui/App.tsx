// Copilot on this computer: the window someone supervises it from. It is laid
// out like the web app's Copilot: the thread, then the composer, with a greeting
// and places to start while the thread is empty. What needs a decision sits just
// above the composer, where it cannot scroll away.

import { useState, type MouseEvent } from "react";
import { PromptInput, PromptInputFooter, PromptInputTextarea } from "@finops/ui/ai-elements";
import {
  ArrowLeft,
  ArrowUp,
  Calendar,
  Files,
  Plus,
  ShieldCheck,
  Square,
  SquarePen,
  Users,
} from "@finops/ui/icons";
import {
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "@finops/ui/primitives";
import type { Snapshot } from "../../../packages/agent-host/src/host.ts";
import { Access } from "./Access";
import { Approval, ImportCard } from "./Decisions";
import { Thread } from "./Thread";

export { ARM_MS } from "./Decisions";

export interface Actions {
  /** A request to the agent host. */
  request: (method: string, params?: Record<string, unknown>) => Promise<unknown>;
  /** A command the shell runs itself, such as a file picker. */
  native: (command: string, args?: Record<string, unknown>) => Promise<unknown>;
}

const SUGGESTIONS = [
  { icon: Files, text: "List the files in my picked folder" },
  { icon: Users, text: "Preview importing the contacts export in my folder" },
  { icon: Calendar, text: "Every weekday morning, check my export folder for new files" },
];

/** A reply's links are shown, never followed: this window can drive the agent. */
function stayHere(event: MouseEvent): void {
  if ((event.target as Element).closest("a")) event.preventDefault();
}

export function App({ state, actions }: { state: Snapshot; actions: Actions }): React.JSX.Element {
  const [screen, setScreen] = useState<"task" | "access">("task");
  const [draft, setDraft] = useState("");
  const [failure, setFailure] = useState<string | null>(null);

  const attempt = async (work: () => Promise<unknown>): Promise<boolean> => {
    setFailure(null);
    try {
      await work();
      return true;
    } catch (error) {
      setFailure(String(error));
      return false;
    }
  };
  const request = (method: string, params?: Record<string, unknown>) =>
    attempt(() => (params ? actions.request(method, params) : actions.request(method)));
  const native = (command: string, args?: Record<string, unknown>) =>
    attempt(() => (args ? actions.native(command, args) : actions.native(command)));
  const pickFolder = () => void native("agent_pick_folder");

  const access = screen === "access";
  const empty = state.items.length === 0 && !state.working;
  const canSend = state.ready && !state.working && draft.trim().length > 0;
  const send = () => {
    if (!canSend) return;
    const text = draft.trim();
    setDraft("");
    void request("send", { text });
  };
  const error = failure ?? state.error;

  const composer = (
    <div className="px-3 pb-3">
      <PromptInput
        aria-label="Copilot composer"
        onSubmit={(event) => {
          event.preventDefault();
          send();
        }}
      >
        <PromptInputTextarea
          aria-label="Task for Copilot"
          placeholder="Ask Copilot to do something…"
          rows={2}
          value={draft}
          onChange={(event) => setDraft(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
              event.preventDefault();
              send();
            }
          }}
        />
        <PromptInputFooter className="justify-between">
          {state.folders.length === 0 ? (
            // Nothing can be done without a folder, so this one says what it is.
            <Button type="button" variant="ghost" onClick={pickFolder}>
              <Plus aria-hidden="true" />
              Pick a folder
            </Button>
          ) : (
            <DropdownMenu>
              <DropdownMenuTrigger asChild>
                <Button type="button" variant="ghost" size="icon" aria-label="Add" title="Add">
                  <Plus aria-hidden="true" />
                </Button>
              </DropdownMenuTrigger>
              <DropdownMenuContent aria-label="Add">
                <DropdownMenuItem icon={<Files />} onSelect={pickFolder}>
                  Pick a folder
                </DropdownMenuItem>
                <DropdownMenuItem icon={<Users />} onSelect={() => setScreen("access")}>
                  Bring contacts over
                </DropdownMenuItem>
              </DropdownMenuContent>
            </DropdownMenu>
          )}
          {state.working ? (
            <Button
              type="button"
              size="icon"
              aria-label="Stop"
              title="Stop"
              onClick={() => void request("stop")}
            >
              <Square aria-hidden="true" />
            </Button>
          ) : (
            <Button
              type="submit"
              variant="primary"
              size="icon"
              aria-label="Send"
              title="Send (Enter)"
              disabled={!canSend}
            >
              <ArrowUp aria-hidden="true" />
            </Button>
          )}
        </PromptInputFooter>
      </PromptInput>
    </div>
  );

  return (
    <div className="flex h-full flex-col" onClickCapture={stayHere} onAuxClickCapture={stayHere}>
      <header className="flex items-center gap-1 border-b border-border py-2 pr-2 pl-4">
        {access ? (
          <Button
            variant="ghost"
            size="icon"
            className="-ml-3"
            aria-label="Back"
            title="Back"
            onClick={() => setScreen("task")}
          >
            <ArrowLeft aria-hidden="true" />
          </Button>
        ) : null}
        <div className="min-w-0 flex-1">
          <h1 className="text-base font-semibold">{access ? "Access" : "Copilot"}</h1>
          <p role="status" className="text-xs text-text-2">
            {!state.ready
              ? "Starting"
              : state.approval
                ? "Waiting for you"
                : state.working
                  ? "Working"
                  : "Ready"}
          </p>
        </div>
        {!access && !state.working && state.items.length > 0 ? (
          <Button
            variant="ghost"
            size="icon"
            aria-label="New task"
            title="New task"
            onClick={() => void request("newTask")}
          >
            <SquarePen aria-hidden="true" />
          </Button>
        ) : null}
        {access ? null : (
          <Button
            variant="ghost"
            size="icon"
            aria-label="Access"
            title="Access"
            onClick={() => setScreen("access")}
          >
            <ShieldCheck aria-hidden="true" />
          </Button>
        )}
      </header>

      {error ? (
        <p role="alert" className="border-b border-border bg-surface-2 px-4 py-2 text-danger">
          {error}
        </p>
      ) : null}

      {access ? (
        <Access
          state={state}
          request={request}
          onPickFolder={pickFolder}
          onPickImport={(source, role) => {
            void native("agent_pick_import", { source, role }).then(() => setScreen("task"));
          }}
        />
      ) : (
        <main className="flex min-h-0 flex-1 flex-col">
          <div className={empty ? "flex min-h-0 flex-1 flex-col justify-end" : "min-h-16 flex-1"}>
            {empty ? (
              <h2 className="px-4 pb-6 text-center text-xl font-semibold">What can I help with?</h2>
            ) : (
              <Thread
                items={state.items}
                working={state.working}
                waiting={state.approval !== null}
              />
            )}
          </div>
          {state.importOffer || state.approval ? (
            <div aria-live="assertive" className="flex max-h-3/4 min-h-0 flex-col gap-2 px-3 pb-2">
              {state.importOffer ? (
                <ImportCard
                  key={state.importOffer.id}
                  offer={state.importOffer}
                  onImport={() => void request("commitImport", { id: state.importOffer!.id })}
                  onClose={() => void request("dismissImport")}
                />
              ) : null}
              {state.approval ? (
                <Approval
                  key={state.approval.callId}
                  card={state.approval}
                  onDecide={(method) => request(method, { callId: state.approval!.callId })}
                />
              ) : null}
            </div>
          ) : null}
          {composer}
          {empty ? (
            <div className="min-h-0 flex-1 overflow-y-auto px-3 pb-3">
              {state.folders.length === 0 ? null : (
                <div role="group" aria-label="Suggested prompts" className="grid gap-2">
                  {SUGGESTIONS.map((suggestion) => (
                    <Button
                      key={suggestion.text}
                      className="h-auto justify-start gap-3 border-border px-4 py-3 text-left whitespace-normal"
                      onClick={() => setDraft(suggestion.text)}
                    >
                      <suggestion.icon aria-hidden="true" className="text-accent" />
                      {suggestion.text}
                    </Button>
                  ))}
                </div>
              )}
            </div>
          ) : null}
        </main>
      )}
    </div>
  );
}
