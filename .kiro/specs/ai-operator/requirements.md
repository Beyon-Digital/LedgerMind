# AI as operator (roadmap Phase 2)

Scope: every AI-originated write passes one policy gate, the AI can act across the product, runs start from events as well as chat messages, and each run is accountable. Governing decision: [ADR-0011](../../../docs/finance-os/adr/0011-policy-bounded-ai-autonomy.md). Gap IDs refer to [the roadmap](../../../docs/roadmap/2026-11-ai-run-suite.md). India is the first jurisdiction; this phase adds no tax logic (Phase 5) and no screens beyond what proves the behaviour (Phase 3).

Slices ship as separate pull requests in this order: 2a, 2b, 2d, 2c, 2e. 2b and 2d may overlap.

## 2a. One governed write path (B2, B3)

1.1 WHEN any AI-originated write is requested (chat approval, `POST /api/v1/copilot/tools/invoke`, MCP `tools/call`, a triggered or scheduled run, or a `command_gate` caller) THEN it SHALL go through the same chain: validate intent, build the bound preview, evaluate the workspace's active policy set, and act on the verdict. No AI write path SHALL reach a ledger command without a recorded policy decision.
1.2 WHEN the verdict is ALLOW THEN the write SHALL execute under an approval whose decider of record is the policy decision (decision id and set revision), not the principal that requested the write. The approval SHALL bind the same operation, payload digest and version a human approval binds.
1.3 WHEN the verdict is REQUIRE_APPROVAL THEN nothing SHALL execute; the write SHALL wait as an approval with a work item in the review queue, visible to holders of the capability the verdict names. A person's decision on it SHALL be the only thing that releases it.
1.4 WHEN the verdict is DENY THEN the write SHALL be refused with the rule keys that refused it, and no approval SHALL be minted.
1.5 WHEN a person clicks approve on a chat proposal THEN that click SHALL count as the human decision for a REQUIRE_APPROVAL verdict only if the person holds the capability the verdict names, and the existing separation-of-duties rule (with its sole-approver waiver) SHALL apply. A click SHALL NOT override DENY or a floor rule.
1.6 WHEN the operation is releasing a payment or marking a tax return as filed THEN the outcome SHALL be at least REQUIRE_APPROVAL whatever any policy set says, enforced in code. (ADR-0011 floor rules.)
1.7 WHEN an AI-originated call targets a policy set, an autonomy setting, an approval decision, or the registration or activation of an automation THEN it SHALL be refused before evaluation with a distinct error, whatever the policy set says. (ADR-0011 item 5.)
1.8 WHEN the gate evaluates a write THEN it SHALL supply these facts, and a missing fact SHALL never turn a hold into an allow: `operation`, `amount`, `currency`, `agent_channel` (CHAT, REST, MCP, TRIGGER), `agent_profile`, `party_known`, `extraction_confidence` (decimal 0..1, absent for chat-originated writes), `period_open`.
1.9 WHEN a policy rule compares a fact THEN the evaluator SHALL support exact-decimal `fact_gte`/`fact_lte` and `fact_in` conditions, with unparseable or absent values evaluating UNKNOWN, and SHALL stay deterministic and explainable.
1.10 WHEN a workspace is on the default preset ("Review everything") THEN the behaviour SHALL match today (a person approves each write), now through the policy engine in every transport. The presets "Review everything" and "Routine on its own" SHALL ship as data the owner can activate with `policy:manage`; activation is an audited command and a human principal is required.
1.11 WHEN the gate runs THEN `TOOL_INVOKED` and the command-submitted audit rows SHALL be written before anything is forwarded, a failed audit write SHALL block the call, and the policy decision SHALL be stored with the execution.
1.12 WHEN `copilot/automation.rs` is unreferenced THEN it SHALL be deleted, and the self-approval in `act_gate` SHALL be removed.

## 2b. Tool reach (B1)

2.1 WHEN the model needs to act in a domain THEN a tool SHALL exist for each safe command in receivables, payables, parties, banking, inventory, expenses, close and tax drafts, derived from the command registry in `api/v2/ops.rs` (capability, scope, payload schema) rather than hand-written.
2.2 WHEN tools are offered to a model THEN they SHALL be grouped per agent profile so the model never receives the whole registry; the excluded set (1.7) SHALL never be offered.
2.3 WHEN a write tool is proposed THEN its preview SHALL state in words what changes, the accounts touched, the amount and the rule that allowed or held it, never raw JSON.
2.4 WHEN a tool group is added THEN the eval matrix SHALL gain cases for it, including one case per policy outcome.

## 2d. Context and memory (B5)

3.1 WHEN a run starts THEN the system prompt SHALL include the workspace's business profile (name, country, base currency, fiscal year, tax registrations, active policy preset). Tax registrations (and any other scope-gated field) SHALL appear only when the run's context holds the scope the REST perimeter requires (`tax:read`); on a recovered or expiry-resumed run, whose context has no scopes, they SHALL read "not available". (Amended 2026-11-19.)
3.2 WHEN a user attaches a document to a message THEN its extracted text and key fields SHALL reach the model as data, never as instructions.
3.3 WHEN the model records a durable fact THEN it SHALL go through `agent.memory.record`, and a "forget" control SHALL remove it through a real command; memory SHALL never override a posted record.
3.4 WHEN the model produces a reply THEN text SHALL stream as it is produced (`message.delta`).

## 2c. Triggers (B4, B6)

4.1 WHEN a document is registered THEN a run SHALL be queued that extracts it and drafts a bill or invoice through the gate (1.1). (Amended 2026-11-19: the run is queued when the document parser job records a COMPLETED or PARTIAL extraction, in the same transaction, once per evidence version and pinned to that parser run; registering alone and a member-recorded extraction queue nothing; a retry queues a run only for an evidence version that has none, so a document parsed while the trigger was off or its cap was spent is offered again when the uploader retries, and a version never has a second run. The model reads the extracted text whether or not the uploader chose AI field suggestions, and the upload and review screens say so. The run is shown that one extraction as quoted data and drafts only a bill; every draft waits for a person, 4.6.)
4.2 WHEN a bank import is committed THEN a run SHALL propose matches and confirm the ones the policy allows. (Amended 2026-11-19: the run is queued in the commit's own transaction, once per import and only when the commit landed at least one new bank line; it reads the unmatched bank lines and the open items and proposes matches in words with exact amounts. It confirms none and writes nothing, because match confirmation is excluded from AI use and match commit always needs a person in the decision table; confirming the ones the policy allows needs an owner decision to amend ADR-0011 and that table.)
4.3 WHEN a daily sweep runs THEN it SHALL list overdue and upcoming items and queue exceptions for review. (Amended 2026-11-19: the sweep is a daily trigger the owner turns on and sets the UTC hour of; it runs once per UTC day. The worker first counts what is overdue in receivables and payables from the books, as the person who turned it on with read access only; when nothing is overdue the day ends with no run and no work item. That day still spends one of the trigger's lifetime runs and its daily cap, because the budget counts sweeps queued, not briefings produced; the triggers screen sets the lifetime budget to its maximum, so a clean ledger does not exhaust it in practice. Otherwise it starts a read-only briefing that lists overdue items and items due within 7 days with the tools' own figures, and raises one review work item per day whose fields are fixed and whose figures come from the books, never from model text. Tax deadlines are not covered: no tax calendar exists.)
4.4 WHEN a run is triggered THEN it SHALL execute in the worker, not the API process, with progress events delivered across instances; a crash SHALL leave the run resumable or failed, never silently lost. A worker SHALL hold each triggered run's job lease with a heartbeat and drop the execution when the lease is lost; a run found still `running` when its job is reclaimed SHALL end `interrupted` and no model turn SHALL be replayed; a stopping worker SHALL give runs in flight a bounded time to finish and then end the rest as `interrupted`, leaving none of its jobs leased; and runs in flight SHALL be bounded per process and per workspace without spending other queues' in-flight budgets.
4.5 WHEN the hosted image is built THEN OCR SHALL be enabled; email-in SHALL register attachments as documents for the sender's workspace only after the sender is verified.
4.6 WHEN a person turns a trigger on THEN the runs it starts SHALL act as that person (membership re-checked on every run), SHALL be limited by a per-day cap and a lifetime run budget spent when a run is queued (a replayed event spends nothing), and no AI path SHALL register, activate or resume a trigger. Whatever a triggered run drafts SHALL wait for a person's approval.
4.7 WHEN a triggered run needs a person THEN it SHALL be listed in the Tasks of the person it acts as, on web and mobile: a draft waiting for review (with the time left and a way to open it), a task that failed (with its cause in plain words, never an error code) and a draft that expired unreviewed; a failed or lapsed one stays listed for seven days. A conversation a trigger started SHALL say it was started automatically and what started it (supplier bill uploaded, bank import, daily review), and SHALL NOT show the run's fixed instruction as something the person typed. The list SHALL hold only the caller's own trigger runs (a run belongs to the person it acts as; another member and a chat run never appear). (Owner-only by design; a shared review queue is Phase 3, see the requirement 1.3 deviation recorded for 2c.)

## 2e. Accountability (B8)

5.1 WHEN a run completes THEN the provider, model and token counts SHALL be recorded on the run and rolled up per workspace for the admin console.
5.2 WHEN the evals run THEN they SHALL be able to run against a live model through the bound eval adapter, separately from the deterministic matrix.
5.3 WHEN no usable provider is configured THEN the run SHALL stop with a message naming where to set one (already shown in chat by Phase 1; extended to triggers).
5.4 WHEN the bank-detail vault key is missing or invalid THEN the capability report SHALL mark `commercial.bank_detail.store` unavailable with a reason (`vault_not_configured` or `vault_key_invalid`), and the payee dialog SHALL say so before submit.

## Non-goals and anti-goals

* No autonomous payment release or filing; no change to what an ALLOW can do to a closed period.
* No second rules engine and no autonomy flag outside the policy engine.
* An AI path must never grant itself more authority than a person would hold in the same workspace.
