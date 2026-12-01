// The durable Copilot client now lives in @finops/api-client (shared with
// apps/mobile). This module re-exports it so existing web imports keep working.
import "./accounting-api"; // ensures the web ClientEnvironment is configured
export { ApiError, copilotApi, TERMINAL_RUN_EVENTS, isTerminalRunEvent } from "@finops/api-client";
export type {
  RunStatus,
  RunMode,
  CopilotConversation,
  CopilotMessage,
  CopilotRun,
  CopilotRunEvent,
  CopilotProposal,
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
