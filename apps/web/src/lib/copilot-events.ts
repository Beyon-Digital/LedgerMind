// The SSE frame parser + durable run-event subscription now live in
// @finops/api-client (shared with apps/mobile).
import "./accounting-api"; // ensures the web ClientEnvironment is configured
export { SseFrameParser, subscribeRunEvents } from "@finops/api-client";
export type { RunEventHandlers } from "@finops/api-client";
