// Re-export shim — mirrors apps/web/src/lib/copilot-api.ts so feature code
// stays platform-parallel. Importing "./api" configures the environment.
import "./api";
export {
  ApiError,
  copilotApi,
  TERMINAL_RUN_EVENTS,
  isTerminalRunEvent,
} from "@finops/api-client";
export type {
  RunStatus,
  RunMode,
  CopilotConversation,
  CopilotMessage,
  CopilotRun,
  CopilotRunEvent,
  CopilotWriteProposal,
  CopilotModel,
  CopilotModels,
  CopilotCapabilities,
  ConversationCursor,
  ConversationsPage,
  ConversationDetail,
  ContextRef,
  StartRunBody,
  CancelRunResult,
} from "@finops/api-client";
