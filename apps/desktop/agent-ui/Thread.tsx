// The task so far, drawn with the same AI Elements as the web app's Copilot: the
// person's message in a block, the reply as prose, tool calls as closed one-line
// steps.

import {
  Bubble,
  BubbleContent,
  Markdown,
  Marker,
  MarkerContent,
  MarkerIcon,
  Message,
  MessageContent,
  MessageScroller,
  MessageScrollerButton,
  MessageScrollerContent,
  MessageScrollerItem,
  MessageScrollerProvider,
  MessageScrollerViewport,
  Trace,
  TraceCollapsible,
  TraceCollapsibleContent,
  TraceCollapsibleTrigger,
  TraceDescription,
  TraceIcon,
  TraceTitle,
  type TraceStatus,
} from "@finops/ui/ai-elements";
import { CircleAlert, Info, LoaderCircle } from "@finops/ui/icons";
import type { Item, StepStatus } from "../../../packages/agent-host/src/host.ts";

type Step = Extract<Item, { kind: "step" }>;

/** Status is a shape and words, never a colour alone. */
const STATUS: Record<StepStatus, [TraceStatus, string]> = {
  running: ["running", "Working"],
  waiting: ["waiting", "Waiting for you"],
  done: ["done", "Done"],
  failed: ["error", "Failed"],
  denied: ["denied", "Not done"],
};

function StepRow({ step }: { step: Step }): React.JSX.Element {
  const [status, words] = STATUS[step.status];
  return (
    <TraceCollapsible defaultOpen={Boolean(step.image)}>
      <TraceCollapsibleTrigger>
        <TraceIcon status={status} />
        <TraceTitle>{step.title}</TraceTitle>
        <TraceDescription>{words}</TraceDescription>
      </TraceCollapsibleTrigger>
      <TraceCollapsibleContent>
        {step.detail ? <span className="break-all font-mono text-xs">{step.detail}</span> : null}
        {step.output ? (
          <pre className="max-h-list overflow-auto rounded-md bg-surface-2 p-3 font-mono text-xs break-all whitespace-pre-wrap">
            {step.output}
          </pre>
        ) : null}
        {step.image ? (
          <img
            className="w-full rounded-md border border-border"
            src={step.image}
            alt={`Picture after: ${step.title}`}
          />
        ) : null}
      </TraceCollapsibleContent>
    </TraceCollapsible>
  );
}

/** Steps that follow each other read as one list. */
function grouped(items: Item[]): (Exclude<Item, Step> | { id: string; steps: Step[] })[] {
  const out: (Exclude<Item, Step> | { id: string; steps: Step[] })[] = [];
  for (const item of items) {
    if (item.kind !== "step") {
      out.push(item);
      continue;
    }
    const last = out[out.length - 1];
    if (last && "steps" in last) last.steps.push(item);
    else out.push({ id: item.id, steps: [item] });
  }
  return out;
}

export function Thread({
  items,
  working,
  waiting,
}: {
  items: Item[];
  working: boolean;
  /** A card below is waiting for the person. */
  waiting: boolean;
}): React.JSX.Element {
  const last = items[items.length - 1];
  const streaming = working && !waiting && last?.kind === "copilot" ? last.id : null;
  return (
    <MessageScrollerProvider autoScroll defaultScrollPosition="end">
      <MessageScroller>
        <MessageScrollerViewport>
          <MessageScrollerContent
            role="log"
            aria-label="What Copilot is doing"
            aria-busy={working}
            className="gap-4 px-4 py-4"
          >
            {grouped(items).map((entry) => (
              <MessageScrollerItem key={entry.id} messageId={entry.id}>
                <div data-slot="entry">
                  {"steps" in entry ? (
                    <Trace>
                      {entry.steps.map((step) => (
                        <StepRow key={step.id} step={step} />
                      ))}
                    </Trace>
                  ) : entry.kind === "you" ? (
                    <Message align="end">
                      <MessageContent>
                        <Bubble>
                          <BubbleContent className="whitespace-pre-wrap">
                            {entry.text}
                          </BubbleContent>
                        </Bubble>
                      </MessageContent>
                    </Message>
                  ) : entry.kind === "copilot" ? (
                    <Message>
                      <MessageContent>
                        <Bubble variant="ghost">
                          <BubbleContent>
                            <Markdown>{entry.text}</Markdown>
                            {entry.id === streaming ? (
                              <span data-slot="stream-caret" aria-hidden="true" />
                            ) : null}
                          </BubbleContent>
                        </Bubble>
                      </MessageContent>
                    </Message>
                  ) : (
                    <Marker
                      className={
                        entry.tone === "danger" ? "items-start text-danger" : "items-start"
                      }
                    >
                      <MarkerIcon className="mt-px">
                        {entry.tone === "danger" ? <CircleAlert /> : <Info />}
                      </MarkerIcon>
                      <MarkerContent>{entry.text}</MarkerContent>
                    </Marker>
                  )}
                </div>
              </MessageScrollerItem>
            ))}
            {working && !waiting && !streaming ? (
              <MessageScrollerItem messageId="progress">
                <Marker>
                  <MarkerIcon>
                    <LoaderCircle className="motion-spin" />
                  </MarkerIcon>
                  <MarkerContent>Working</MarkerContent>
                </Marker>
              </MessageScrollerItem>
            ) : null}
          </MessageScrollerContent>
        </MessageScrollerViewport>
        <MessageScrollerButton />
      </MessageScroller>
    </MessageScrollerProvider>
  );
}
