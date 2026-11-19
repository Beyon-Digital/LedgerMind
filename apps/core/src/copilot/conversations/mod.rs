//! Durable streamed Copilot conversations (Task 7A).
//!
//! `store` owns every SQL statement against the `ai_conversations` /
//! `ai_messages` / `ai_runs` / `ai_run_events` / `ai_tool_calls` /
//! `ai_write_proposals` tables; `types` is the shared row vocabulary;
//! `runner` is the provider-neutral run loop (model → tools → proposals →
//! resume); `stream` coalesces streamed model text into durable
//! `message.delta` events; `fanout` is the in-process event fanout the SSE endpoint
//! subscribes to after replaying durable events from SQL.

pub mod attachments;
pub mod context;
pub mod fanout;
pub mod prompt;
pub mod runner;
pub mod store;
pub mod stream;
pub mod types;
