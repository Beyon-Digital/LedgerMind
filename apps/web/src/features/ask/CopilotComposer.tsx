import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { ArrowUpRight, FilePlus, Paperclip, Plus } from "lucide-react";
import { Icon, IconButton } from "@finops/ui";
import {
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@finops/ui/primitives";
import { useAddMenuRequest } from "../../app/copilot-context";
import type { RecordRef } from "../../app/copilot-record";
import type { CopilotModel, RunMode } from "../../lib/copilot-api";
import { acceptFor, formatBytes } from "./attachmentRules";
import { ReferencePicker } from "./ReferencePicker";
import { navigate } from "../../lib/router";
import { ContextChip } from "./ContextChip";

export interface CopilotComposerProps {
  text: string;
  onTextChange: (text: string) => void;
  inputRef: RefObject<HTMLTextAreaElement>;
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
  act: "Prepare a change for you to review and approve.",
};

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
  const canSubmit = !locked && !sendDisabled && !running && !uploading && !!text.trim();
  return (
    <form
      className="lm-composer"
      aria-label="Copilot composer"
      onSubmit={(event) => {
        event.preventDefault();
        if (canSubmit) onSubmit();
      }}
    >
      <div className="lm-composer-heading">
        <span>
          <Icon name={mode === "act" ? "shield" : mode === "analyze" ? "chart" : "ask"} size={15} />
          {mode === "act"
            ? "Prepare for your review"
            : mode === "analyze"
              ? "Explore your records"
              : "Ask your books"}
        </span>
        <span className="lm-composer-keys" aria-hidden="true">
          Enter to send <span>·</span> Shift + Enter for a new line
        </span>
      </div>
      {context ? <ContextChip record={context} disabled={busy} onRemove={onRemoveContext} /> : null}
      {references.length > 0 ? (
        <div className="lm-composer-references" aria-label="Referenced records">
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
        <div className="lm-composer-attachments" aria-label="Attached files">
          {attachments.map((file) => (
            <span key={file.id} className="lm-attachment-chip">
              <Icon name="document" size={15} />
              <span title={file.name}>{file.name}</span>
              {file.sizeBytes ? (
                <span className="lm-attachment-size">{formatBytes(file.sizeBytes)}</span>
              ) : null}
              <IconButton
                icon="close"
                variant="ghost"
                size="sm"
                aria-label={`Remove ${file.name}`}
                disabled={busy}
                onClick={() => onRemoveAttachment(file.id)}
              />
            </span>
          ))}
        </div>
      ) : null}
      <label htmlFor="copilot-message" className="lm-sr-only">
        Message Copilot
      </label>
      <textarea
        id="copilot-message"
        ref={inputRef}
        className="lm-composer-input"
        placeholder={
          mode === "act"
            ? "Describe the change you want to prepare…"
            : mode === "analyze"
              ? "What would you like to understand in your records?"
              : "Ask about your money, or add a document for context…"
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
      <div className="lm-composer-toolbar">
        <p id="copilot-mode-hint" className="lm-sr-only">
          {MODE_HINTS[mode]} Enter, Command+Enter or Control+Enter sends. Shift+Enter adds a new
          line. You can also drop files into the conversation.
        </p>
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
        <label className="lm-composer-select" title={MODE_HINTS[mode]}>
          <span className="lm-sr-only">Copilot mode</span>
          <select
            aria-label="Copilot mode"
            value={mode}
            disabled={locked || running}
            onChange={(event) => onModeChange(event.target.value as RunMode)}
          >
            <option value="ask">Ask</option>
            <option value="analyze">Analyze</option>
            <option value="act">Prepare action</option>
          </select>
          <Icon name="down" size={12} />
        </label>
        {models.length > 0 ? (
          <label className="lm-composer-select lm-composer-model">
            <span className="lm-sr-only">AI model</span>
            <select
              aria-label="AI model"
              value={modelId}
              disabled={locked || running}
              onChange={(event) => onModelChange(event.target.value)}
            >
              <option value="">Workspace default</option>
              {models.map((model) => (
                <option key={`${model.provider_id}:${model.model_id}`} value={model.model_id}>
                  {model.model_id}
                </option>
              ))}
            </select>
            <Icon name="down" size={12} />
          </label>
        ) : null}
        <span className="lm-composer-spacer" />
        {running ? (
          <button
            type="button"
            className="lm-send-button"
            aria-label="Stop response"
            onClick={onStop}
            disabled={stopPending}
          >
            <span className="lm-stop-glyph" />
          </button>
        ) : (
          <button
            type="submit"
            className="lm-send-button"
            aria-label="Send message"
            title="Send message (Enter or ⌘/Ctrl+Enter)"
            aria-describedby={sendDisabled ? sendDisabledReasonId : undefined}
            disabled={!canSubmit}
          >
            {busy ? (
              <span className="lm-composer-working" />
            ) : (
              <Icon name="arrow" size={18} style={{ transform: "rotate(-45deg)" }} />
            )}
          </button>
        )}
      </div>
    </form>
  );
}
