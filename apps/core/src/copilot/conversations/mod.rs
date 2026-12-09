//! Durable streamed Copilot conversations (Task 7A).
//!
//! `store` owns every SQL statement against the `ai_conversations` /
//! `ai_messages` / `ai_runs` / `ai_run_events` / `ai_tool_calls` /
//! `ai_write_proposals` tables; `types` is the shared row vocabulary;
//! `runner` is the provider-neutral run loop (model → tools → proposals →
//! resume); `stream` coalesces streamed model text into durable
//! `message.delta` events; `fanout` is the in-process event fanout the SSE endpoint
//! subscribes to after replaying durable events from SQL; `dispatch` decides,
//! by run origin, whether a continuation is spawned by the API (chat) or
//! enqueued for the worker (trigger); `lane` is that worker lane, which claims
//! `agent.run` jobs and runs every model turn of a trigger run;
//! `trigger_context` shows a document trigger run the one document it was
//! started for, as quoted data; `record_context` validates the records a person
//! had open when they wrote and shows them to the model as quoted data; `sweep` is the daily sweep's deterministic
//! precheck and its review work item.

pub mod attachments;
pub mod context;
pub mod dispatch;
pub mod fanout;
pub mod feedback;
pub mod lane;
pub mod prompt;
pub mod record_context;
pub mod runner;
pub mod store;
pub mod stream;
pub mod sweep;
pub mod transcript;
pub mod trigger_context;
pub mod types;
