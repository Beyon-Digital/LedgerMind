// The durable Copilot client now lives in @finops/api-client (shared with
// apps/mobile). This module re-exports it so existing web imports keep working.
import "./accounting-api"; // ensures the web ClientEnvironment is configured
export {
  ApiError,
  copilotApi,
  FEEDBACK_COMMENT_MAX,
  INSUFFICIENT_CREDITS,
  TERMINAL_RUN_EVENTS,
  isInsufficientCredits,
  isTerminalRunEvent,
} from "@finops/api-client";
export type {
  AiCreditEntry,
  AiCreditKind,
  AiCredits,
  FeedbackRating,
  MessageFeedback,
  MessageFeedbackResult,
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
