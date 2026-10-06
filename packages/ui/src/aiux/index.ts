/**
 * Vendored AIUX conversation surface (Beyon-Digital/AIUX `renderers/web`).
 * The LedgerMind copilot is not an AIUX-protocol server — hosts adapt their
 * conversation state into an `AiuxSnapshot` and hand it to `AIConversation`
 * via `snapshot`/`session` + `onAction`. Component semantics, DOM structure,
 * ARIA contract, and class names are verbatim AIUX.
 */
export {
  AIConversation,
  type AIConversationMode,
  type AIConversationProps,
} from "./AIConversation";
export { AIComposer } from "./AIComposer";
export { AIContextBar } from "./AIContextBar";
export { AIMessage } from "./AIMessage";
export { AIToolStatus } from "./AIToolStatus";
export { AIApproval } from "./AIApproval";
export { AIArtifactPreview } from "./AIArtifactPreview";
export { AISurface } from "./AISurface";
export { AiuxSessionProvider, useAiuxSession } from "./session";
export { AiuxRenderContext, type AiuxActionHandler } from "./context";
export { EmitterSession } from "./emitter-session";
export { useSessionSnapshot, type PickedFile } from "./hooks";
export { resolveTheme, themeCssVars, type AiuxTheme } from "./theme";
export { AIUX_ACTIONS } from "./types";
export type {
  AiuxAction,
  AiuxPart,
  AiuxSessionLike,
  AiuxSnapshot,
  Approval,
  ApprovalDecision,
  Artifact,
  Attachment,
  Capability,
  Citation,
  ContextEntity,
  Message,
  Run,
  Tool,
} from "./types";
