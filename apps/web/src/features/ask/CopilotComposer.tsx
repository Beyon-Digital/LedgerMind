import { useLayoutEffect, useRef, type RefObject } from "react";
import { Icon, IconButton } from "@finops/ui";
import type { CopilotModel, RunMode } from "../../lib/copilot-api";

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
  uploading: boolean;
  stopPending: boolean;
  attachments: { id: string; name: string }[];
  onAttach: (files: File[]) => void;
  onRemoveAttachment: (id: string) => void;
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
  uploading,
  stopPending,
  attachments,
  onAttach,
  onRemoveAttachment,
  onSubmit,
  onStop,
}: CopilotComposerProps): React.JSX.Element {
  const fileInput = useRef<HTMLInputElement>(null);
  useLayoutEffect(() => {
    const input = inputRef.current;
    if (!input) return;
    input.style.height = "auto";
    input.style.height = `${Math.max(52, Math.min(input.scrollHeight, 200))}px`;
  }, [text, inputRef]);
  const locked = busy || disabled;
  return (
    <form
      className="lm-composer"
      aria-label="Copilot composer"
      onSubmit={(event) => {
        event.preventDefault();
        onSubmit();
      }}
    >
      {attachments.length > 0 ? (
        <div className="lm-composer-attachments" aria-label="Attached files">
          {attachments.map((file) => (
            <span key={file.id} className="lm-attachment-chip">
              <Icon name="document" size={15} />
              <span title={file.name}>{file.name}</span>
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
        placeholder="Ask anything about your money…"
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
            if (!running && !uploading && !locked) onSubmit();
          }
        }}
      />
      <div className="lm-composer-toolbar">
        <IconButton
          icon="plus"
          variant="ghost"
          aria-label="Attach files"
          disabled={locked || uploading}
          onClick={() => fileInput.current?.click()}
        />
        <input
          ref={fileInput}
          type="file"
          multiple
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
              <option value="">Auto</option>
              {models.map((model) => (
                <option key={`${model.provider_id}:${model.model_id}`} value={model.model_id}>
                  {model.model_id}
                </option>
              ))}
            </select>
            <Icon name="down" size={12} />
          </label>
        ) : (
          <span className="lm-composer-auto">Auto</span>
        )}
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
            disabled={locked || uploading || !text.trim()}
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
