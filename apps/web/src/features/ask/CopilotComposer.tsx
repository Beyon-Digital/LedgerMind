import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import {
  ArrowUp,
  ArrowUpRight,
  Bot,
  ChartColumn,
  FilePlus,
  FileText,
  LoaderCircle,
  MessageCircle,
  Paperclip,
  Plus,
  Square,
} from "@finops/ui/icons";
import {
  Attachment,
  AttachmentDescription,
  AttachmentGroup,
  AttachmentMedia,
  AttachmentRemove,
  AttachmentTitle,
  PromptInput,
  PromptInputFooter,
  PromptInputHeader,
  PromptInputTextarea,
} from "@finops/ui/ai-elements";
import {
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  Select,
} from "@finops/ui/primitives";
import { useAddMenuRequest } from "../../app/copilot-context";
import type { RecordRef } from "../../app/copilot-record";
import type { CopilotModel, RunMode } from "../../lib/copilot-api";
import { acceptFor, formatBytes } from "./attachmentRules";
import { ReferencePicker } from "./ReferencePicker";
import { navigate } from "../../lib/router";
import { ContextChip } from "./ContextChip";
import { modelOptionLabel } from "./creditWords";

export interface CopilotComposerProps {
  text: string;
  onTextChange: (text: string) => void;
  inputRef: RefObject<HTMLTextAreaElement | null>;
  mode: RunMode;
  onModeChange: (mode: RunMode) => void;
  modelId: string;
  onModelChange: (modelId: string) => void;
  models: CopilotModel[];
  busy: boolean;
  running: boolean;
  disabled?: boolean;
  /** Keep drafting available while a model connection is being repaired. */
  sendDisabled?: boolean;
  /** A document waits to be read: Send works without any text of the person's own. */
  documentReady?: boolean;
  /** Id of the element that says why sending is blocked; wired to aria-describedby. */
  sendDisabledReasonId?: string;
  uploading: boolean;
  stopPending: boolean;
  attachments: { id: string; name: string; sizeBytes?: number }[];
  onAttach: (files: File[]) => void;
  /** A document chosen from the add menu: stored and registered as the manual
   * upload does, then attached for Copilot. */
  onAddDocument: (files: File[]) => void;
  onRemoveAttachment: (id: string) => void;
  /** The record the person has open, sent with the message as context. */
  context?: RecordRef | null;
  onRemoveContext?: () => void;
  /** Records the person chose to reference, sent with the message as context. */
  references?: RecordRef[];
  onAddReference?: (record: RecordRef) => void;
  onRemoveReference?: (record: RecordRef) => void;
  onSubmit: () => void;
  onStop: () => void;
}

const MODE_HINTS: Record<RunMode, string> = {
  ask: "Answers and explanations from your records.",
  analyze: "A closer look at your money and source records.",
  act: "Looks things up, reads the web and prepares changes for you to review and approve.",
};

const MODE_OPTIONS = [
  { value: "ask", label: "Ask", icon: <MessageCircle /> },
  { value: "analyze", label: "Analyze", icon: <ChartColumn /> },
  { value: "act", label: "Agent", icon: <Bot /> },
];

/** A select item cannot carry an empty value; this stands for "send no model". */
const WORKSPACE_DEFAULT = "workspace-default";

/** Quiet selects inside the composer: no box until hovered. */
const SELECT_CLASS =
  "h-8 w-auto gap-1 border-transparent bg-transparent px-2 text-sm text-text-2 hover:bg-surface-2 pointer-coarse:h-11 [&>span:first-child]:truncate";

/** One composer owns keyboard input. The host retains drafts until a run is accepted. */
export function CopilotComposer({
  text,
  onTextChange,
  inputRef,
  mode,
  onModeChange,
  modelId,
  onModelChange,
  models,
  busy,
  running,
  disabled = false,
  sendDisabled = false,
  documentReady = false,
  sendDisabledReasonId,
  uploading,
  stopPending,
  attachments,
  onAttach,
  onAddDocument,
  onRemoveAttachment,
  context = null,
  onRemoveContext = () => undefined,
  references = [],
  onAddReference,
  onRemoveReference = () => undefined,
  onSubmit,
  onStop,
}: CopilotComposerProps): React.JSX.Element {
  const fileInput = useRef<HTMLInputElement>(null);
  const documentInput = useRef<HTMLInputElement>(null);
  useLayoutEffect(() => {
    const input = inputRef.current;
    if (!input) return;
    input.style.height = "auto";
    input.style.height = `${Math.max(52, Math.min(input.scrollHeight, 200))}px`;
  }, [text, inputRef]);
  const locked = busy || disabled;
  // A page's empty state can hand a document to Copilot: it opens the shell's
  // composer with this menu open, as soon as the composer can take it.
  const { pending: menuRequested, consume: consumeMenuRequest } = useAddMenuRequest();
  const [menuOpen, setMenuOpen] = useState(false);
  useEffect(() => {
    if (!menuRequested || locked || uploading) return;
    setMenuOpen(true);
    consumeMenuRequest();
  }, [menuRequested, consumeMenuRequest, locked, uploading]);
  const activeModel =
    models.find((model) => model.model_id === modelId) ??
    models.find((model) => model.auto_default) ??
    models[0] ??
    null;
  const accept = acceptFor(activeModel);
  const canSubmit =
    !locked && !sendDisabled && !running && !uploading && (!!text.trim() || documentReady);
  const hasHeader = !!context || references.length > 0 || attachments.length > 0;
  return (
    <PromptInput
      aria-label="Copilot composer"
      onSubmit={(event) => {
        event.preventDefault();
        if (canSubmit) onSubmit();
      }}
    >
      {hasHeader ? (
        <PromptInputHeader>
          {context ? (
            <ContextChip record={context} disabled={busy} onRemove={onRemoveContext} />
          ) : null}
          {references.length > 0 ? (
            <div className="flex flex-wrap gap-2" aria-label="Referenced records">
              {references.map((record) => (
                <ContextChip
                  key={`${record.kind}:${record.id}`}
                  record={record}
                  disabled={busy}
                  onRemove={() => onRemoveReference(record)}
                />
              ))}
            </div>
          ) : null}
          {attachments.length > 0 ? (
            <AttachmentGroup aria-label="Attached files">
              {attachments.map((file) => (
                <Attachment key={file.id}>
                  <AttachmentMedia>
                    <FileText />
                  </AttachmentMedia>
                  <AttachmentTitle title={file.name}>{file.name}</AttachmentTitle>
                  {file.sizeBytes ? (
                    <AttachmentDescription>{formatBytes(file.sizeBytes)}</AttachmentDescription>
                  ) : null}
                  <AttachmentRemove
                    label={`Remove ${file.name}`}
                    disabled={busy}
                    onClick={() => onRemoveAttachment(file.id)}
                  />
                </Attachment>
              ))}
            </AttachmentGroup>
          ) : null}
        </PromptInputHeader>
      ) : null}
      <label htmlFor="copilot-message" className="lm-sr-only">
        Message Copilot
      </label>
      <PromptInputTextarea
        id="copilot-message"
        ref={inputRef}
        placeholder={
          mode === "act"
            ? "Ask, or tell me what to do…"
            : mode === "analyze"
              ? "What should I analyze?"
              : "Ask about your books…"
        }
        aria-describedby={
          sendDisabled && sendDisabledReasonId
            ? `copilot-mode-hint ${sendDisabledReasonId}`
            : "copilot-mode-hint"
        }
        aria-keyshortcuts="Enter Control+Enter Meta+Enter"
        rows={2}
        value={text}
        disabled={locked}
        onChange={(event) => onTextChange(event.target.value)}
        onKeyDown={(event) => {
          if (
            event.key === "Enter" &&
            !event.shiftKey &&
            !event.nativeEvent.isComposing &&
            event.nativeEvent.keyCode !== 229
          ) {
            event.preventDefault();
            if (canSubmit) onSubmit();
          }
        }}
      />
      <p id="copilot-mode-hint" className="lm-sr-only">
        {MODE_HINTS[mode]} Enter, Command+Enter or Control+Enter sends. Shift+Enter adds a new line.
        You can also drop files into the conversation.
      </p>
      <PromptInputFooter className="flex-nowrap gap-1">
        <DropdownMenu open={menuOpen} onOpenChange={setMenuOpen}>
          <DropdownMenuTrigger asChild>
            <Button
              variant="ghost"
              size="icon"
              aria-label="Add to message"
              disabled={locked || uploading}
            >
              <Plus />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent aria-label="Add to message">
            <DropdownMenuItem icon={<FilePlus />} onSelect={() => documentInput.current?.click()}>
              Add a document
            </DropdownMenuItem>
            <DropdownMenuItem icon={<Paperclip />} onSelect={() => fileInput.current?.click()}>
              Attach a file
            </DropdownMenuItem>
            <DropdownMenuSeparator />
            <DropdownMenuItem
              icon={<ArrowUpRight />}
              onSelect={() => navigate("/app/money/documents/new")}
            >
              Review it myself
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
        {onAddReference ? (
          <ReferencePicker
            chosen={references}
            disabled={locked || uploading}
            onAdd={onAddReference}
          />
        ) : null}
        <input
          ref={documentInput}
          type="file"
          aria-label="Choose a document to add"
          accept={accept}
          className="lm-sr-only"
          tabIndex={-1}
          aria-hidden
          onChange={(event) => {
            const files = Array.from(event.target.files ?? []);
            event.target.value = "";
            if (files.length) onAddDocument(files);
          }}
        />
        <input
          ref={fileInput}
          type="file"
          multiple
          accept={accept}
          aria-label="Choose files to attach"
          className="lm-sr-only"
          tabIndex={-1}
          aria-hidden
          onChange={(event) => {
            const files = Array.from(event.target.files ?? []);
            event.target.value = "";
            if (files.length) onAttach(files);
          }}
        />
        <Select
          aria-label="Copilot mode"
          value={mode}
          disabled={locked || running}
          options={MODE_OPTIONS}
          onValueChange={(value) => onModeChange(value as RunMode)}
          className={SELECT_CLASS}
        />
        <div className="flex min-w-0 flex-1 items-center justify-end gap-1">
          {models.length > 0 ? (
            <Select
              aria-label="AI model"
              value={modelId || WORKSPACE_DEFAULT}
              disabled={locked || running}
              options={[
                { value: WORKSPACE_DEFAULT, label: "Default" },
                ...models.map((model) => ({
                  value: model.model_id,
                  label: modelOptionLabel(model),
                })),
              ]}
              onValueChange={(value) => onModelChange(value === WORKSPACE_DEFAULT ? "" : value)}
              // A long model name gives way before the send button does.
              className={`${SELECT_CLASS} min-w-0`}
            />
          ) : null}
          {running ? (
            <Button size="icon" aria-label="Stop response" onClick={onStop} disabled={stopPending}>
              <Square aria-hidden="true" />
            </Button>
          ) : (
            <Button
              type="submit"
              variant="primary"
              size="icon"
              aria-label="Send message"
              title="Send message (Enter or ⌘/Ctrl+Enter)"
              aria-describedby={sendDisabled ? sendDisabledReasonId : undefined}
              disabled={!canSubmit}
            >
              {busy ? (
                <LoaderCircle aria-hidden="true" className="motion-spin" />
              ) : (
                <ArrowUp aria-hidden="true" />
              )}
            </Button>
          )}
        </div>
      </PromptInputFooter>
    </PromptInput>
  );
}
