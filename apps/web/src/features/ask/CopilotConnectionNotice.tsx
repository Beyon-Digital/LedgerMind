import { Button, InlineError } from "@finops/ui/primitives";
import type { CopilotModels } from "../../lib/copilot-api";

/** Id the composer points `aria-describedby` at while sending is blocked. */
export const CONNECTION_NOTICE_ID = "copilot-connection-notice";

export type CopilotConnection =
  /** The models request has not answered yet. */
  | "checking"
  /** The request answered with no usable language model. Runs would fail. */
  | "none"
  /** Only the scripted test provider is configured. */
  | "demo"
  /** The request itself failed, so connection state is unknown. */
  | "unknown"
  | "ready";

export const NO_MODEL_MESSAGE =
  "Copilot isn't connected to a language model yet. A platform administrator connects one in the admin console.";
export const DEMO_MODE_MESSAGE =
  "Copilot is in demo mode with scripted replies, so real questions won't be answered. A platform administrator can connect a real model.";
export const CHECK_FAILED_MESSAGE = "Couldn't check whether Copilot is connected.";

/** Classify the models query. Only models the server marks available can run. */
export function copilotConnection(query: {
  isPending: boolean;
  isError: boolean;
  data?: CopilotModels;
}): CopilotConnection {
  if (query.isError) return "unknown";
  if (query.isPending || !query.data) return "checking";
  const usable = query.data.models.filter((model) => model.available);
  if (usable.length === 0) return "none";
  if (usable.every((model) => model.provider_id === "mock")) return "demo";
  return "ready";
}

/** Sending is blocked while checking and when no model exists; a failed check never blocks it. */
export function sendBlockedByConnection(connection: CopilotConnection): boolean {
  return connection === "none" || connection === "checking";
}

/** Inline notice above the composer. Never a full-page banner. */
export function CopilotConnectionNotice({
  connection,
  onRetry,
  retrying = false,
}: {
  connection: CopilotConnection;
  onRetry: () => void;
  retrying?: boolean;
}): React.JSX.Element | null {
  if (connection === "ready") return null;
  if (connection === "checking")
    return (
      <p id={CONNECTION_NOTICE_ID} role="status" className="px-1 text-sm text-text-2">
        Checking whether Copilot is connected.
      </p>
    );
  if (connection === "unknown")
    return (
      <InlineError
        message={CHECK_FAILED_MESSAGE}
        action={
          <Button size="compact" disabled={retrying} onClick={onRetry}>
            Try again
          </Button>
        }
        className="px-1"
      />
    );
  return (
    <p
      id={CONNECTION_NOTICE_ID}
      role="status"
      className="rounded-md border border-border bg-surface px-4 py-3 text-sm text-text-2"
    >
      {connection === "none" ? NO_MODEL_MESSAGE : DEMO_MODE_MESSAGE}
    </p>
  );
}
