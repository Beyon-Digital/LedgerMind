import { X } from "@finops/ui/icons";
import { Button } from "@finops/ui/primitives";

import { recordKindWords, type RecordRef } from "../../app/copilot-record";

/**
 * The record Copilot is looking at, in the composer (requirement 7.3): its kind
 * in words, its name, and a control to send the message without it. The kind is
 * text, so the chip never relies on colour or an icon.
 */
export function ContextChip({
  record,
  disabled = false,
  onRemove,
}: {
  record: RecordRef;
  disabled?: boolean;
  onRemove: () => void;
}): React.JSX.Element {
  return (
    <div
      role="group"
      aria-label="Record in context"
      data-testid="context-chip"
      className="flex max-w-full items-center gap-2 self-start rounded-control border border-border bg-surface-2 pl-3 text-sm text-text"
    >
      <span className="shrink-0 text-text-2">{recordKindWords(record.kind)}</span>
      <span className="min-w-0 truncate font-medium" title={record.label}>
        {record.label}
      </span>
      <Button
        variant="ghost"
        size="compact"
        aria-label={`Remove ${record.label} from this message`}
        disabled={disabled}
        onClick={onRemove}
      >
        <X />
      </Button>
    </div>
  );
}
