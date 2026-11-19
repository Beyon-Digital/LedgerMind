# AI operator design

## Approaches considered (2a)

1. **Generalise `act_gate` into the single gate over the existing policy engine (chosen).** The engine already evaluates channel, amount and payload facts, records decisions, keeps unknowns from granting, and has DENY > REQUIRE_APPROVAL > ALLOW precedence. The gate adds fact collection, two code-level floors and the verdict-to-approval mapping.
2. An autonomy-level flag checked inside the copilot. Rejected: duplicates the engine and leaves REST and MCP open.
3. Always propose, never auto-execute. Rejected: an assistant with a long queue, not the service asked for.

## Gate chain (`finance/copilot/act_gate.rs`, name kept to limit churn)

```
submit(registry, ctx, WriteRequest{ tool, payload, execution_id, channel, human_decision })
  lane probe -> resolve_mcp                          (unchanged)
  refuse_excluded(operation)                         (1.7, before evaluation)
  intent = grounding::*_intent_for(...)              (validated before any staging)
  facts  = collect_facts(intent, ctx, channel)       (1.8)
  (decision, verdict) = policy::evaluate_and_record_defaulting(...)
  verdict = apply_floor(verdict, operation)          (1.6: ALLOW -> REQUIRE_APPROVAL for floor ops)
  match verdict:
    DENY             -> Denied{rule_keys}
    REQUIRE_APPROVAL -> request approval (verdict's spec) + work item
                        if human_decision holds the capability -> decide (existing SoD + waiver) -> execute
                        else Held{approval_id}
    ALLOW            -> request approval (kind "policy") -> approval::decide_by_policy -> execute
```

`WriteRequest` carries an enum of write kinds. Today only the journal kinds exist; 2b adds kinds by registering them, so the chain is written once. `ActVerdict` gains `Held`, which surfaces as pending with an approval id (never as failure). `EffectOutcome` maps it to the existing pending vocabulary.

### Policy decider (1.2)

`approval::decide_by_policy(tx, ctx, approval_id, decision_row)` writes the approval step with `actor = {kind:"POLICY", decision_id, policy_revision}` and `actor_membership_id` = a UUIDv5 of the decision id (the column has no foreign key), so the unique (approval, actor) key and the quorum count work unchanged. It can only be called from the gate with an ALLOW decision row recorded in the same transaction, and it checks the decision's payload digest equals the approval's bound digest. The approval's binding, expiry and single-use consumption are untouched, so authority is still re-checked at the execution fence.

### Facts and conditions (1.8, 1.9)

`collect_facts` is the only place facts are built. `amount`/`currency` come from the intent (journal: total debit); `party_known` from a lookup of the intent's party id; `period_open` from the period of the value date; `extraction_confidence` from the trigger that carries it. New condition ops `fact_gte`, `fact_lte` (decimal) and `fact_in` follow the existing three-valued contract: unparseable or absent is UNKNOWN, and unknown on a safety rule caps the outcome at REQUIRE_APPROVAL. Currency mismatch on amount caps stays UNKNOWN (ADR open item resolved for now: caps apply per base currency only; multi-currency conversion is deferred).

### Presets (1.10)

`finance/workflow/presets.rs` defines two policy sets as data, applied through the existing `upsert_set` and `activate`:

* `review_everything`: default effect REQUIRE_APPROVAL, no rules (what the Phase 1 seed creates).
* `routine_on_its_own`: ALLOW for a short allowlist of operations when `amount_lte` the cap, `fact_eq party_known true`, `fact_eq period_open true` and (for triggers) `fact_gte extraction_confidence 0.95`; DENY for any write into a closed period; everything else falls to REQUIRE_APPROVAL. The cap is a parameter chosen by the owner at activation, stored in the rule.

Activation needs `policy:manage` and a human principal (1.7 covers the AI).

### Excluded operations (1.7)

A single constant list in `act_gate.rs` (`workflow.policy.*`, `workflow.approval.decide`, `automation.*` register/activate, autonomy settings, `agent.memory.forget` on others' scope). `refuse_excluded` runs first and returns a distinct `AI_FORBIDDEN_OPERATION` error. 2b's tool generator imports the same list so these are never offered.

### Side doors (1.1)

`tools::invoke` and the MCP binary call `act_gate::submit` with `channel = REST | MCP` and no human decision. On the default preset a manual invoke therefore returns Held with an approval id; a person releases it from the review queue, then the existing bound execution runs it. The golden fixtures and evals that assert an immediate post are updated deliberately, and each change is called out in the pull request.

## Deleted

`copilot/automation.rs` (unreferenced), the `sod:"none"` self-decision block in `act_gate.rs`, and the "advisory-only" line in `AGENTS.md`, replaced by the ADR-0011 invariant.

## Testing (2a)

* Property tests (one per numbered property, 100+ cases): evaluator precedence with the new ops; unknown never grants; floor rules cannot be relaxed by any generated rule set; `collect_facts` is total.
* Container tests: ALLOW executes with a POLICY actor step and the decision id on the receipt; REQUIRE_APPROVAL holds, then a person's decision releases exactly once; DENY mints no approval; a same-digest replay is idempotent; the excluded operations are refused on every channel; `tools/invoke` and MCP cannot bypass the gate (assert no `journal.post` receipt without a policy decision); tenant isolation; a failed audit write blocks the call.
* Copilot eval matrix gains a case per outcome.

### Properties (2e)

Numbered from 8 (Properties 1-7 are recorded in `act_gate.rs`, `reach/tools/common.rs` and `reach/tools/mod.rs`).

* P8 capability availability rule (5.4): an operation is available exactly when it is not internal, nothing is missing, and (for the bank-detail store only) the vault is ready; the reason is present exactly when unavailable and follows the precedence internal, capability, scope, vault. Implemented in `api/v2/meta.rs`.
* P12 usage fold (5.1): folding `UsageDelta::from_lm` over any provider usages equals the saturating per-call sums (a missing total charged as prompt plus completion); running totals are non-negative and monotone. Implemented in `copilot/conversations/store.rs`.
* P13 effective record and selector independence (5.1): provider and model labels are total and bounded (63 and 127 characters, a prefix of the source); the first-writer record keeps the first non-null value per column under any interleaving; model selection depends only on the run's selector and the current settings, never on the accounting provider code. Implemented in `copilot/lm.rs`.
* P14 rollup merge (5.1): merging per-workspace usage (chat rows keyed by provider and model, eval rows keyed the same way) gives exactly the per-key sums of the parts; the result does not depend on the order of workspaces or rows or on how rows are split between workspaces; every key appears once; the back-compatible `by_model` totals equal the `by_provider_model` totals; the top-workspaces ranking does not depend on the sampling order. Implemented in `admin/metrics.rs`.
* P15 sliced eval equivalence under caps, charges, breaker and cancel (5.2): for any caps within `MAX_EVAL_*`, any per-case answers, timeouts and errors with charges, any slice windows (including slices with no time for a case) and an optional cancel between slices, working a run in slices gives the same state, counters and verdicts as one pass unless it was cancelled (then it is a prefix) or ran out of progress; `cases_scored <= max_cases`; no case is scored once a cap is reached; counters never decrease; three consecutive provider failures always end FAILED; three idle slices always end FAILED. Implemented in `finance/copilot/eval_properties.rs` over the fold in `finance/copilot/enterprise/evals.rs`.
* P16 live gate refusal (5.2); P17 no-provider classifier (5.3). Recorded when their slices land.

The 2e numbers after P8 are shifted up by 3 (design-2cde.md's P9 to P14 are P12 to P17 here): 2d recorded Properties 9 and 11 in `conversations/context.rs` and Property 10 in `conversations/runner.rs` first.

(Memory and attachment properties added in 2d are numbered in `design-2cde.md` and in the code that tests them; if their numbers collide with these, shift 2e up by the same offset.)

## 2d. Streaming call (3.4, PR-10)

`LM::stream_with_tool_loop_mode(chat, tools, CallerManaged, tx)` in the vendored dsir (`vendor/dsir/src/core/lm/mod.rs`, every change marked `LEDGERMIND PATCH`):

* The first completion request of a call is built by one private fn shared by the streaming and non-streaming paths, so they cannot drift.
* `CompletionProvider::stream_completion` forwards assistant text to `tx` with `send().await` (backpressure, never dropped). The Chat Completions and Responses models stream through rig and take usage from the provider's final chunk. Every other client falls back to `completion` and sends its text as one chunk. Tool-call deltas and reasoning are not forwarded: tool calls return whole in the response.
* The sender is consumed, so the channel closes when the call returns and a consumer can wait for its end. A consumer that hangs up stops the forwarding, not the call, so the provider's usage is still accounted for.
* `classify_choice` joins every `Text` item in order with no separator, on both paths, so streamed chunks and the final text agree. This changes non-streaming output for providers that return several `Text` blocks (upstream kept only the last).
* `TestCompletionModel` keeps one queue of scripted turns (content, usage and an optional chunk script). `push_stream(chunks, delay, usage)` waits `delay` before each chunk; a non-streaming call returns the chunks joined. `push_response` streams as one chunk.
* Azure OpenAI streaming (an OpenAI-compatible endpoint on the same models) is covered by the fake-server tests only; verify it by hand on staging before enabling PR-11.

Property 3.4a (`copilot/lm.rs`): for any split of any unicode string into non-empty SSE chunks, the forwarded chunks concatenate to the original and the final text equals it, on both wires, and equals the non-streaming result. The runner side is below.

## 2d. Streaming runner (3.4, PR-11)

The runner calls `stream_with_tool_loop_mode` for every model turn and writes the text as durable `message.delta` events (`{"delta", "turn"}`, `turn` is the run's `steps_used` for that model call). Durable because the SSE clients drop frames without a numeric id and resume by `after_sequence`.

* `copilot/conversations/stream.rs`: `DeltaCoalescer` (pure; the caller supplies a monotonic offset) batches text: the first text is written at once, then at most every 150 ms, or as soon as 512 bytes are buffered, cut on a character boundary (each flush is non-empty and at most 512 bytes). `pump` is the async driver the runner spawns beside each provider call. It reads a bounded channel (64 chunks; a full channel parks the provider, nothing is dropped) to its end, even after the sink stops, so the provider never blocks on a consumer that gave up.
* `store::append_run_event_if_running` is `append_run_event` whose sequence bump also requires `status = 'running'`; it returns `None` and writes nothing otherwise (queued, parked, executing, terminal, missing or foreign). A `None` or an error stops that turn's deltas: skipping one would leave a gap in the text a client joins. The durable assistant message still carries the whole answer.
* Per-turn drain: after every provider call returns (or fails, or is dropped on the deadline) the sender is gone, the runner awaits the consumer's final flush, and only then persists anything else for the turn. Every delta of turn N therefore sorts below that turn's `tool.started`, proposal, `message.completed` and terminal events. During a model call the run is `running` and only the runner moves it to `awaiting_approval` or `executing`, after the drain. A consumer panic fails the run `provider_unavailable`. The existing post-call status re-read still decides a cancelled run: `is_terminal()` (completed, failed, cancelled) only.
* A turn that ends in a tool call may stream narration that is never persisted; clients show only the deltas of the highest `turn` seen (a missing turn counts as 0): web `streamedText` in `features/ask/aiux.ts`, mobile `streamedText` in `screens/copilot/stream-text.ts`.
* Each delta bumps `ai_runs.updated_at`, which also keeps a streaming run clear of the stale-`running` sweep.
* `TestCompletionModel::push_stream_then_tool_call(chunks, delay, call, usage)` (a fourth LEDGERMIND PATCH) scripts a turn that narrates and then calls a tool.

Property 3.4b (`stream.rs`): for any chunk sequence and any non-decreasing clock, the flushes concatenate to the input; each is non-empty, at most 512 bytes and a whole number of characters; after `stop()` nothing more is flushed; `finish()` returns all remaining text exactly once.

Cost: about 7 UPDATE+INSERT pairs per second per streaming run, brief row-lock contention with `cancel_run`, up to one 150 ms interval of added latency per turn on the final flush. The in-process fanout stays single-instance until 2c. The dsir default `max_tokens` of 512 still caps answers. Azure streaming and the provider's `include_usage` support must be checked on staging before this is enabled (a stream with no final usage fails closed).

## 2c. Run origin and origin-aware dispatch (4.4, 2c-2)

A run records where it came from (`ai_runs.origin`, `chat` or `trigger`, with the authorising automation, trigger kind, entity and pinned subject for a trigger run; migration 000162). Origin decides who continues a run after it parks or is interrupted.

* `copilot/conversations/dispatch.rs` owns the decision. `route(origin, event)` answers `Spawn` (chat: the API process that handled the click runs the next turn), `Enqueued` (trigger: an `agent.run` job was committed with the state change and the worker lane runs it) or nothing (boot recovery of a trigger run belongs to its job lease; a chat run found `running` at boot is failed).
* `store::resume_run_with_tool_result` and `sweep_expired_proposals` commit the continuation job in the same transaction as the resume, so a resumed trigger run cannot exist without the job that will run it. The deadline is not touched there.
* `store::create_trigger_run` is the only way to create a trigger run; it is idempotent on the job's dedupe key and applies the kind's fixed shape (mode, profile, budgets 8/6/60,000, 300 s).
* `act_gate::Origin::TriggerApproved` is the person's click on a staged trigger write: a human decision on the TRIGGER channel. `Origin::Trigger` is stage-time evaluation only (no person decided).
* What bounds a trigger run is `trigger_tool_filter` (read-only specs plus the kind's one reach group) and the profile's grant, not its scopes: `ledger:write` maps to payment release and journal posting. The same predicate gates staging and the approved execution.

Properties (`dispatch.rs`): 4.4a routing never spawns a trigger run and never queues a chat run; 4.4b the human-decision and TRIGGER-channel facts are exact over the five origins; 4.4c a trigger run is offered only read-only specs and payables reach tools whose capabilities are `bill:draft` alone, whatever the run-as person holds.

## 2c. Triggers as automation rows (4.1 to 4.3 configuration, 2c-3)

A trigger is an `agent_automations` row whose action is `AGENT_RUN`, not a new table: the row already has the human activate step, a mandatory run budget, the compare-and-set and frozen-field guard, due dispatch, the authority rows and a web page (migration 000163).

* Kinds. `schedule_kind` gains `EVENT` (`{}`, no due time, so `dispatch_due` never selects it; started by `agent_triggers::admit_event` when its event happens) and `DAILY` (`{"hour_utc": 0..=23}`, `next_due_at` is the next such moment, never a catch-up). `action_kind` gains `AGENT_RUN` with the payload `{trigger: DOCUMENT_REGISTERED | BANK_IMPORT_COMMITTED | DAILY_SWEEP, daily_cap: 1..=200, document_types?: subset of [SUPPLIER_BILL, RECEIPT]}` (documents only). Unknown keys are refused, so a payload cannot carry an assist flag, a scope or an identity. A table CHECK pairs `AGENT_RUN` with `EVENT` or `DAILY` and with nothing else; a unique index allows one trigger of each kind per entity that can still run (NEEDS_REVIEW, ACTIVE or SUSPENDED). A trigger that is EXHAUSTED, CANCELLED or DISABLED can never run again, so it frees the slot and is replaced, never revived: a new trigger needs a new name, because the old row keeps its name and registering that name again is refused (`automation_name_retired:<name>`).
* Who it acts as. `worker_principal_id` is empty for these rows (the API cannot name a worker principal; registering one is refused). Activation requires a person (a service principal is refused) holding `policy:manage`, plus `bill:draft` for the document trigger (registering needs the same). The activating CAS update sets `run_as_user_id` to the caller; nothing in the payload or the stored row can name anyone else. A different person turning a paused trigger back on becomes the person it acts as. The existing `agent.automation.*` prefix exclusion keeps every AI path away from register, activate, suspend, disable and cancel. Turning a trigger off is suspend: DISABLED cannot be re-activated, so the web never offers disable or cancel for these rows.
* Profile. `agent.ap_specialist` for the document trigger, `agent.controller_reviewer` for the other two (recorded; an Analyze run binds no profile). `validate_action` requires the schedule, the trigger and the profile to agree.
* Budgets, spent when a run is queued, under the automation row lock (`FOR UPDATE`) so concurrent events serialise: the lifetime `max_runs` (the row becomes EXHAUSTED in the same update as the last run; terminal) and the per-UTC-day `daily_cap` (`runs_day`, `runs_today`). `Budget::judge` is the pure rule: a duplicate (a job with the event's dedupe key already exists) is answered first, before either budget, so a replay spends nothing and cannot hit `IDEMPOTENCY_CONFLICT`; then exhausted; then over the day's cap, which writes one `command_audit_events` row per trigger per day (operation `agent.run.admit`, outcome DENIED, channel TRIGGER). A document trigger limited to some kinds answers `Filtered` for the others, before the budget.
* Dispatch. `AutomationRunHandler` skips an `AGENT_RUN` row (`action_agent_run`). `dispatch_due` emits `agent.run` for a due DAILY row, keyed `agent.run:daily:{automation_id}:{due day}` with input `{automation_id, kind: "DAILY_SWEEP", date}`; an emission that deduplicates (the same due day) spends nothing. `agent.run` has no consumer until the worker lane (2c-4).
* Web. `TriggersPanel` on the automations page, "Work the AI starts by itself": for each trigger a text status (On, Paused, Not set up, Run limit reached), who it acts as ("You" or "Another team member": the API has no directory of names), today's count against the cap, "Drafts wait for your approval", and Turn on (registers when needed, then activates) or Pause (suspend), each sending `expect_version` and retried once on a fresh read when it lost a race.

Properties (`finance/copilot/trigger_properties.rs`): 4.1a activation succeeds only for a person holding `policy:manage` (and `bill:draft` for documents), acts as exactly the caller, and a payload naming anyone is refused; 4.1b over any sequence of events across days, caps and lifetime budgets a day never queues more than its cap, a replay never spends budget, the lifetime count never passes `max_runs`, and the trigger is spent exactly at `max_runs`; 4.1c the daily schedule is always strictly in the future, within a day, on its hour.

## 2c. Daily sweep (4.3, 2c-7)

The sweep is the DAILY `AGENT_RUN` trigger. There is no new lane: the due-dispatch lane that already runs `dispatch_due` selects only ACTIVE rows with `next_due_at <= NOW()` (through the due index), so a daily row queues one `agent.run` job per UTC day at its hour and no pass at another time reads any open item. A late resume lands on the next hour, never a catch-up.

* The job is a pure function of the automation and the UTC day (`DailySubject`: key `agent.run:daily:{automation_id}:{date}`, input `{automation_id, kind, date}`); a second emission for the same day deduplicates and spends nothing.
* Precheck, in the `agent.run` lane on the first claim of a `DAILY_SWEEP` job and before any run exists (`conversations/sweep.rs`). Under the run-as person's resolved context (`ledger:read`, the same context the model's reads use) it counts, per side, the open items past their due date at the job's date and sums what is owed per currency (`reporting::sme::overdue_summary`, the aging reports' own residual fold in overdue-only mode, one grouped statement per side). Nothing overdue: the job completes `{nothing_due: true, date}`; no run, conversation, work item or model turn exist, and the completed job is the day's marker. That day's lifetime run and daily cap were already spent when the due-dispatch lane queued the job (the budget counts sweeps queued, not briefings produced, and is not refunded: a refund would have to be atomic with the job's completion and would reopen an exhausted trigger; the screen sets the budget to its maximum). A person who may not read the figures, or who has left, ends the run `trigger_owner_unauthorized` instead.
* Otherwise the lane creates the run (idempotent on the job key) and raises ONE review work item through `workflow.workitem.create` under the worker's own context (a system write, not an AI write; the model has no tool that reaches it): item type `ai.daily_sweep`, queue `review`, title key `ai.sweep.ready`, no actions, not required, due at the end of the UTC day, dedupe and idempotency key `ai-sweep:{automation_id}:{date}`. `safe_parameters` is exactly `{date, overdue_receivables: {count, totals}, overdue_payables: {count, totals}, conversation_id}`: counts are integers, totals are exact four-digit strings per currency, and no model text enters it. A retried or reclaimed job finds the item it already made; if the item cannot be raised and the job's retries are spent, the run is ended `internal` rather than left queued.
* The run is an Analyze run with no profile and `ledger:read`, so it is offered read-only tools only. Its instruction (fixed text plus the platform's own briefing date, rendered from a parsed date) asks for `sme.ar_aging` then `sme.ap_aging` as of that date, overdue items first, then those due within 7 days, every figure quoted as returned, and writes nothing. The briefing is a read, so the run parks nothing and completes with a message.

Properties: 4.3a (`finance/copilot/trigger_properties.rs`) the daily job depends only on the automation and the UTC day; 4.3b (`conversations/sweep.rs`) the review item has exactly the fixed field set and carries exactly the past-due figures, with exact four-digit totals per currency.

### 2c-8: surfacing trigger runs (requirement 4.7)

* `GET /api/v1/copilot/trigger-runs?status=awaiting_approval|failed|completed&proposal_status=&since=&limit=` (`api/mod.rs`, `store::list_trigger_runs`) lists the caller's own trigger-origin runs, newest first (limit 1 to 100, default 50). It is owner-scoped in SQL like every conversation read (`ai_conversations.owner_user_id`), trigger-only (`origin = 'trigger'`, so a chat run never appears) and membership-gated like the other conversation reads. Each row is `{run_id, conversation_id, kind, subject, status, created_at, updated_at, error_code, proposal}`: `subject` is what the trigger pinned (ids and the date, never model output); `error_code` is a failed run's `error.code` and never its message; `proposal` is the run's NEWEST proposal `{id, status, headline, expires_at}` read in one lateral join (so the statement count is fixed), with `headline` taken from the tool's own preview and capped at 200 characters. `status` accepts only the three review states (anything else is a 400 naming the field); `proposal_status` narrows to runs whose newest proposal is in that state; `since` keeps runs that last changed at or after it (`ai_runs.updated_at`).
* A person-facing "needs you" run is classified once, in `@finops/api-client` (`triggerRunAttention`): `awaiting_approval` with a pending proposal is a draft to review; `failed` is a failed task; `completed` with an `expired` newest proposal is a draft that expired unreviewed; every other run is not a task. `copilotApi.triggerRunsNeedingAttention` asks the three narrow questions (waiting; failed within seven days; completed with an expired proposal within seven days), so a long history of finished daily reviews never crowds a page. The words (titles, the kind words, the failure words for each error code with a general fallback that makes no claim about the books, because a run can fail on a later turn after an approved change was applied) live in the same package, so web and mobile say the same thing.
* Web: Tasks gains a third source (`useDecisions`, tenant-scoped key `copilotTriggerRuns`) mapped by `triggerRunDecision`; the row opens the conversation (`/app/ask?conversation=`), where the existing approval card decides the draft; a failed or lapsed row can be set aside for the session like a suggestion. Deciding a proposal invalidates the list. The conversation view renders a `{type: "trigger"}` message as a system status line, "Started automatically: ...", and the "retry" action never loads the run's fixed instruction into the composer. Mobile: Tasks gains the same source and rows (a draft opens `/ask/proposal?run=`, the rest `/ask?conversation=`), and the Ask screen opens the conversation named in the link and renders the trigger message as the same line.

### 2c-9: email-in as a document source (requirement 4.5, second half)

Ingress is a worker IMAP pull (owner decision, default taken: `GET /health` stays the only unauthenticated route). The connector is off unless `INBOUND_EMAIL_IMAP_HOST` is set; once it is, the rest of the `INBOUND_EMAIL_*` block must be valid or `core-worker` refuses to start, and it refuses a tenant allowlist (one shared mailbox needs a fleet that serves every tenant).

* Addresses and senders (migration 000165, tenant schema): `inbound_email_routes` (one ACTIVE route per entity, a 32-hex token from a v4 UUID, RETIRED on rotation) and `inbound_email_senders` (unique per entity and normalised address, ACTIVE or REMOVED, never deleted). A workspace's address is `<mailbox local>+<token>@<mailbox domain>` from `INBOUND_EMAIL_ADDRESS`. Human-only commands `evidence.inbound.sender.add|remove` and `evidence.inbound.route.rotate` need `evidence:manage` and a person (a service principal is refused `person_required`); they are EXCLUDE in the decision table and refused by `act_gate::excluded_reason` (prefix `evidence.inbound.`). The read `evidence/inbound_email` (needs `evidence:manage`) returns `{enabled, route: {route_id, created_at, address}, senders}`; the token never enters a receipt.
* Verification is an admin-attested sender list plus the receiving provider's verdict: only the topmost `Authentication-Results` header, only when its authserv-id is `INBOUND_EMAIL_AUTHSERV_ID`, and only a `dkim=pass` (`header.d`, else `header.i`'s domain) or `spf=pass` (`smtp.mailfrom`'s domain) for a domain equal to, or a parent of, the From domain (two labels at least). Comments and quoted strings never count. A resinfo is tokenised outside quoted strings (a backslash inside one escapes the next character), and a property value carrying a quote or a backslash is ignored, so `smtp.mailfrom="a@vendor.com x"@attacker.com` never vouches for vendor.com; the vouched-for domain must be a well-formed domain name.
* The pass source (`jobs::host::PassSource`, run once per pass before the tenants; `evidence/inbound_email/connector.rs`): fetch up to 20 unread messages (BODY.PEEK, so nothing is marked), read each with `mail-parser` (Message-ID digest, one From, route tokens from Delivered-To, X-Original-To, To and Cc on the configured mailbox, the authentication verdict, attachments), look the batch's tokens up in every served tenant, then per routed entity, under that entity's freshly resolved worker authority: answer a replay from the transactional inbox (`email.imap`, the Message-ID digest qualified by the entity, so two entities of one workspace addressed by one message each settle their own row); read the route and sender state; `decide`. A refusal writes one `command_audit_events` row (operation `evidence.inbound.receive`, channel EMAIL, outcome DENIED, the reason code) and settles the inbox row REJECTED in one transaction. An acceptance stores each attachment through the media backend under a key derived from the message and its content, runs `evidence.register` (SUPPLIER_BILL, origin EMAIL, retention ACCOUNTING) and `evidence.extract` with `assist_with_ai=false` as the worker principal (idempotency keys derived from entity, message and attachment), then settles the inbox row PROCESSED, with one audit row for any refused attachment. A message is marked read only when every workspace it reached was settled; a transient failure leaves it unread for the next pull, where the inbox and the command keys make the redo a replay. Only unavailability is transient (DEPENDENCY_UNAVAILABLE, RETRYABLE_CONFLICT, WRITE_IN_PROGRESS, OUTCOME_UNKNOWN, VERSION_CONFLICT, UNAUTHENTICATED); any other refusal of one attachment by the commands (a duplicate of a redacted document, say) would refuse the same way on every pull, so that attachment is listed as `not_registered` with its error code, and the message settles PROCESSED with the ATTACHMENT_REFUSED audit row. A message that still fails three pulls in a row is parked: left unread, skipped by the fetch for 30 minutes and then tried again (in memory, so a restart retries it at once), so no message can hold a batch slot on every pull. Refused attachments are named in the inbox row, receipt and audit row only up to 20 (with `refused_count` beside them), which keeps every message inside the inbox's 32 KiB bound however many parts a sender adds. Memory per pull is bounded: the fetch stops taking whole messages at 64 MiB held (the first is always taken), routing reads headers only, and each message's attachments are decoded, delivered and dropped before the next is read.
* Attachments: a PDF however it is attached; images, text, CSV, DOCX and XLSX only with `Content-Disposition: attachment` (a signature logo is never a bill); empty, over `min(MEDIA_MAX_UPLOAD_BYTES, 25 MiB)`, of another kind, or past ten per message are refused by name. A message over 40 MiB is read headers-only and refused. The body text is never kept and never reaches a model; the extracted attachment text reaches one only through the 2c-5 document trigger's quoted block, and every write that run proposes parks for a person.
* Web: Settings gains "Email-in": the address with Copy and Replace (confirmed in a dialog), or Create address when there is none; the verified senders with Add and Remove; a plain sentence when the server has no mailbox or the person lacks the capability. Each click carries a fresh attempt id in its idempotency key, so adding a sender again after removing it is a new change.

Property 4.5a (`evidence/inbound_email/decide.rs`): over random routes across two workspaces, sender lists, recipients, From addresses and authentication verdicts, a document is accepted for entity E iff the message was addressed to E's ACTIVE token, From is an ACTIVE verified sender of E, authentication passed aligned and a usable attachment exists; no entity the message was not addressed to is ever decided. The connector runs the same `candidates` and per-route `verdict` the property drives; what it feeds `verdict` (that entity's route and sender rows) is proven against Postgres with a sender verified only by another entity of the same workspace.

## Later slices (summary)

* 2b: a generator over `api/v2/ops.rs` emits tool contracts (name, scope, payload schema, preview template); groups live in `copilot/capabilities.rs`; profiles in `finance/copilot/enterprise/` take groups.
* 2d: business profile builder feeds the system prompt; attachment text is wrapped as data; `agent.memory.record` and a forget command; the `message.delta` event is emitted from the streaming LM call (done: PR-10 and PR-11).
* 2c: a model-backed `agent.run` job in `finance/jobs/compose.rs`, enqueued by document registration, bank-import commit and a schedule; fanout moves to Redis; OCR on in the hosted image; email-in as a document source.
* 2e: provider, model and token columns on runs; per-workspace rollup read for the admin console; live eval adapter bound.
