// The task so far, drawn with the AI Elements: the person's message with the
// folders it was sent with, the reply as prose, and each tool call as a card.

import { useState } from "react";
import {
  Attachment,
  AttachmentGroup,
  AttachmentMedia,
  AttachmentTitle,
  Bubble,
  BubbleContent,
  Markdown,
  Marker,
  MarkerContent,
  MarkerIcon,
  Message,
  MessageContent,
  MessageFooter,
  MessageScroller,
  MessageScrollerButton,
  MessageScrollerContent,
  MessageScrollerItem,
  MessageScrollerProvider,
  MessageScrollerViewport,
  Tool,
  ToolContent,
  ToolHeader,
  ToolSection,
  ToolText,
  type TraceStatus,
} from "@finops/ui/ai-elements";
import { Check, CircleAlert, Copy, Files, Info, LoaderCircle } from "@finops/ui/icons";
import { Button } from "@finops/ui/primitives";
import type { Item, StepStatus } from "../../../packages/agent-host/src/host.ts";
import { folderName, ToolTile } from "./tools";

type Step = Extract<Item, { kind: "step" }>;

/** Status is a shape and words, never a colour alone. */
const STATUS: Record<StepStatus, [TraceStatus, string]> = {
  running: ["running", "Working"],
  waiting: ["waiting", "Waiting"],
  done: ["done", "Done"],
  failed: ["error", "Failed"],
  denied: ["denied", "Not done"],
};

function StepCard({ step }: { step: Step }): React.JSX.Element {
  const [status, words] = STATUS[step.status];
  const failed = step.status === "failed";
  return (
    // Why something failed, and a picture of what happened, are shown unasked.
    <Tool defaultOpen={failed || Boolean(step.image)}>
      <ToolHeader
        icon={<ToolTile tool={step.tool} />}
        title={step.title}
        description={step.detail}
        status={status}
        statusWords={words}
      />
      <ToolContent>
        {step.detail ? (
          <ToolSection label="Input">
            <ToolText className="font-mono">{step.detail}</ToolText>
          </ToolSection>
        ) : null}
        {step.output ? (
          <ToolSection label={failed ? "Error" : "Result"}>
            <ToolText className={failed ? "font-mono text-danger" : "font-mono"}>
              {step.output}
            </ToolText>
          </ToolSection>
        ) : null}
        {step.image ? (
          <ToolSection label="Picture">
            <img
              className="w-full rounded-lg border border-border"
              src={step.image}
              alt={`Picture after: ${step.title}`}
            />
          </ToolSection>
        ) : null}
      </ToolContent>
    </Tool>
  );
}

function CopyReply({ text }: { text: string }): React.JSX.Element {
  const [copied, setCopied] = useState(false);
  return (
    <Button
      variant="ghost"
      size="icon"
      aria-label={copied ? "Copied" : "Copy reply"}
      title={copied ? "Copied" : "Copy reply"}
      onClick={() => {
        void navigator.clipboard.writeText(text).then(() => {
          setCopied(true);
          setTimeout(() => setCopied(false), 1500);
        });
      }}
    >
      {copied ? <Check aria-hidden="true" /> : <Copy aria-hidden="true" />}
    </Button>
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
                    <div className="flex min-w-0 flex-col gap-2">
                      {entry.steps.map((step) => (
                        <StepCard key={step.id} step={step} />
                      ))}
                    </div>
                  ) : entry.kind === "you" ? (
                    <Message align="end">
                      <MessageContent>
                        <Bubble>
                          <BubbleContent className="whitespace-pre-wrap">
                            {entry.text}
                          </BubbleContent>
                        </Bubble>
                        {entry.context?.length ? (
                          <AttachmentGroup aria-label="Sent with" className="justify-end">
                            {entry.context.map((path) => (
                              <Attachment key={path} className="min-h-8 rounded-full pr-3">
                                <AttachmentMedia>
                                  <Files />
                                </AttachmentMedia>
                                <AttachmentTitle title={path}>{folderName(path)}</AttachmentTitle>
                              </Attachment>
                            ))}
                          </AttachmentGroup>
                        ) : null}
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
                        {entry.id === streaming ? null : (
                          <MessageFooter>
                            <CopyReply text={entry.text} />
                          </MessageFooter>
                        )}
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
