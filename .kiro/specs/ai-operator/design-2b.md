# Phase 2b design (tool reach), as revised after adversarial review

Produced 2026-11-18 by a read-only design workflow: 357 commands classified across six domain groups, three independent designs judged on safety, delivery and model usability, then attacked by three adversarial lenses (34 objections, 4 blockers, all resolved below or recorded as owner decisions). Builder notes: every claim here was re-read against the code when written; items marked UNVERIFIED must be checked before relying on them.

**Deviation from requirement 2.1 (owner decision 7).** 2.1 says tools are *derived* from the command registry. No generator source or schema artifact for `api/v2/ops.rs` exists in the repo, so tools are hand-written in a typed table that is *checked against* the registry (coverage, authority snapshot and schema-decoder agreement tests fail when the registry changes without a tool decision). Amend 2.1 to "registry-checked" unless a generator is supplied.

## Chosen approach

Design 2 revised (v2): a hand-written, typed tool-reach table in finance/copilot/reach that lives in its OWN registry, deliberately kept out of tool_specs(), so REST, MCP, GET /copilot/tools and the generic tools::invoke cannot see or call a reach tool at all. Reach tools are reachable only from a chat run that carries a server-side ReachBinding (profile id + mode, persisted on the run). Writes go through a sealed StagedWrite (only reach::stage can build one) into a new act_gate::submit_command that is receipt-first, default-deny for anything not offered, and executes under a fail-closed uow ActGrant that wraps the domain handler. The park, approve and execute steps are bound to the staged normalised payload, digest and facts hash, so a click authorises what the person saw or nothing. Slice 1 is chat-only (drafts and one dispute), changes no preset, and is split into PRs so the draft tools land last. The Design 1 governance tests (coverage, authority snapshot, golden catalog, schema-decoder agreement) are kept. Generation is not available (no generator source or schema artifact found in the repo), so requirement 2.1 is amended from derived to registry-checked, with the drift guards named.


## Design

# Phase 2b design v2: AI tool reach (revised after review)

Paths are relative to apps/core/src unless stated. Every cite below was re-read in this pass unless marked UNVERIFIED. The earlier design referred to "six classification reports"; those are workflow outputs, not repo files, so the DECISIONS seed is the lists carried in this output (excluded_ops, floor_ops, review_only_ops) and the builder must paste and review them.

## 0. Objection resolution (verified against code)

| # | Objection | Verdict | Resolution |
|---|---|---|---|
| 1 | Profile and mode never reach invoke, REST, MCP, approve or submit_command; agent_profile fact hard-coded | CONFIRMED. tools::invoke and invoke_with_origin take no profile or mode (copilot/tools.rs:635-683); REST invoke passes none (api/mod.rs:685-692); MCP tools/list uses the union over modes and tools/call passes none (mcp.rs:139,164-172); base_facts hard-codes "copilot" (finance/copilot/act_gate.rs:539). My claim that check_invoke is re-applied was WRONG: it needs an sme ToolContract and check_principal admits service principals only (enterprise/gate.rs:35-49,68). | Section 1 and 2: reach rows are not in tool_specs(), so required_scope(name) is None and invoke returns Unknown for them on REST, MCP and manual invoke (tools.rs:636-638). Chat gets a ReachBinding derived from the run row, never from the proposal payload. A reach-specific gate replaces check_invoke. agent_profile fact comes from the binding. The slice-1 ALLOW tests call stage then submit_command in Rust, not through a public surface. |
| 2 and 14 | Click not bound to the previewed payload or facts; approval binds payload but not the facts seen | CONFIRMED. Runner parks raw arguments with target {effect} only and 24h expiry (copilot/conversations/runner.rs:686-693); approve and crash-retry re-invoke with that payload (runner.rs:911-919, 1544-1550); verify_binding only compares digests derived in one call and observed facts default empty (workflow/approval.rs:1037-1117; bridge.rs:435). | Section 4: park the NORMALISED payload plus staged digest, facts hash and preview; at approve refuse with preview_stale if digest or facts differ; set NewApproval.source_kind/id/version and pass ObservedFacts through the grant (NewApproval has those fields, workflow/types.rs:493-525). |
| 3 and 15 (fail-open grant) | ActGrant skipped when operation differs; early return leaves receipt unfinalised | CONFIRMED as a design flaw. Handler is a FnOnce called after claim_receipt (uow.rs:354-365) with finalisation at step 10 (uow.rs:366-398). | Section 6: the grant WRAPS the handler (denial returns uow::recorded(Denied) from the wrapper, so it finalises normally, as bridge.rs:440-458 does). Any uow::execute under a grant whose command_type differs is a recorded Denied. Post-dispatch tripwire if Committed and grant not consumed. |
| 4 | WriteIntent pub with caller-supplied pins, amount, facts | CONFIRMED. | Section 3: sealed StagedWrite; op, caps, review class and pins re-derived from the tool by NAME; amount computed inside stage; base facts win and reach facts limited to a declared allowlist. |
| 5 | Prompt-injected free text steers fields the preview may not show; rule text leaks thresholds | CONFIRMED. DraftSpec exposes many account-affecting fields (documents/types.rs:500-545). | Section 7: narrow model schema (account_id, dimension_set_id, series_id, payment_terms_id, tax_mode, original_header_id, independent_credit_reason, doc discounts and source_line_ref not exposed in slice 1), preview is a total function over exposed fields, refuse inline if it does not fit 16 KiB, model sees outcome class only, never thresholds or rule keys. |
| 6 | close.period.request_reopen as a direct tool mints an approval outside the gate | CONFIRMED (authority.rs:152-156 maps it to period:reopen with APPROVAL effect). | EXCLUDED. No direct tools exist anywhere in this design. |
| 7 | Retry and split loops unbounded | PARTLY. Moot for REST/MCP in slice 1 because they cannot reach reach tools; InvokeBody has no key (api/mod.rs:667-672). Chat anchor is the durable execution id. Policy decisions dedupe on input hash (workflow/policy.rs:930-951), so probing does not multiply rows. | Aggregate facts (writes_this_run, amount_today) and a client_ref are HARD PREREQUISITES for the REST/MCP and inline-ALLOW slices, not slice 1. Tool-call budget stays 8 (runner.rs:209). |
| 8 | Held REST/MCP writes have no executor; release design under-specified; approval rows are not provenance | CONFIRMED (approval::request accepts any 64-char digest, workflow/approval.rs:241-246). | Slice 1 creates no Held writes (chat has a human decision; REST/MCP cannot reach). The release executor spec is in section 9: persisted intent row written atomically with the approval, full chain re-run at release, never keyed off an approval id. |
| 9 and 18b | Slice-1 ALLOW and closed-period DENY tests cannot pass on shipped presets | CONFIRMED. The only ALLOW rule is command_in [journal.post] with period_open (finance/copilot/presets.rs:86-96); a missing fact is UNKNOWN (workflow/policy.rs:629-633). | Section 10: no preset change. ALLOW and DENY tests install a bespoke set (install_policy, tests-container/tests/finance_copilot_act_gate.rs:728). Closed-period DENY is dropped for non-posting ops. Dispute gets an amount fact (open-item residual). |
| 10 | Two decode paths (Tool.decode vs dispatcher arm) | CONFIRMED. | Dispatcher (api/v2/suite/dispatch.rs) is dropped. Tool owns exec(S): the same decoded S feeds facts, preview and the service call. A source-scan parity test compares each tool's decoder and service fn with the generated closure text. |
| 11 and 18c | Draft amount cannot come from drafts::preview (takes a header_id) | CONFIRMED (documents/drafts.rs:222-232). | Pure stage-time gross from calc::calculate over specs (calc.rs:202), tax codes via documents::tax::load_tax_code (tax.rs:18) in a read tx. Equality test against drafts::preview on the created draft. |
| 12 and 18d | Money and quantity at 4dp is wrong | CONFIRMED. calc bounds: money 4, quantity 8, unit price 8, percent 6 (calc.rs:47-49,217-221,292,303); decoder keeps these as plain strings (specs.rs:1502-1504,1578-1579); handler parses with plain Decimal::parse (corrections.rs:290-304). | Section 5: per-field scale types, never round, reject excess scale, validate by running calculate at stage time. Revoke the approval on deterministic execute failure and use a 900s TTL. |
| 13 | Created draft returns no business ids; retries duplicate | CONFIRMED (ActGateResult has no business ids, act_gate.rs:192-212; committed_version reads a key domain receipts lack, act_gate.rs:817-824). | ActGateResult gains business_ids and a per-tool result summary. Chat retry reuses the execution id so the header id (derived from entity, kind, idempotency key, drafts.rs:64-68) replays. A near-duplicate warning is in the preview. Undo for drafts is a person (discard is review-only, slice 3), stated in the preview. |
| 16 | command_gate path wrong; forward() falls through to ledger::commit | CONFIRMED. File is copilot/command_gate.rs; forward maps two journal names then marker_command_type to ledger::commit (command_gate.rs:288-345). | forward() is NOT touched. A separate command_gate::submit_reach does scope check, COMMAND_SUBMITTED audit, then act_gate::submit_command. No fall-through exists on that function. |
| 17 | Requirement 2.1 deviation unrecorded | CONFIRMED (requirements 2.1; design.md Later slices; ops.rs and the TS client are generator output but I found no generator source and no OpenAPI or JSON-schema artifact in git ls-files). | Section 11 amendment text. |
| 18 | Default-deny excluded_reason breaks the journal path | CONFIRMED. act_gate tests assert excluded_reason("journal.post").is_none() and ("workflow.approval.request").is_none() (act_gate.rs:890-891). | excluded_reason is UNCHANGED. A new offered_reason(op) is used only by submit_command. journal.post is a GateNative row that submit_command refuses. Regression test: 2a journal chain unchanged. |
| 19 | Slice 1 unusable from REST/MCP; chat ALLOW gives no autonomy | CONFIRMED. | Slice 1 is chat-only and says so. ALLOW has no user-visible effect until inline-ALLOW (owner decision, open decision 1). |
| 20 | A chat write parks the run, so budget change is irrelevant | CONFIRMED (runner.rs:625-675 parks and skips the rest of the turn). | Budget change dropped. One write per turn is an accepted limit; multi-proposal staging is a later item. |
| 21 | Classification contradictions (tax.profile.save, unapplied.apply) | CONFIRMED (tax.* need entity:manage, authority.rs:890-891). | Section 8 lints: Policy-class ops hold no entity:manage or policy:manage and have an offered inverse, are creation-only, or declare a person undo (flagged). tax.profile.save EXCLUDED; tax.gst.draft.save, payments.unapplied.apply, corrections.credit.apply moved to review-only. |
| 22 | Collides with existing profiles and sme.preview_* | CONFIRMED (profiles.rs:136-196; sme/contract.rs:180-207; sme/previews.rs:1-12). | Reuse agent.ar_specialist and agent.ap_specialist; new field on AgentProfile, EffectClass untouched. One write path per op: the four ops covered by sme.preview_* (payments.payment.record, payments.receipt.record, recon.match.confirm, commercial.document.correct) are not offered via reach. |
| 23 | Run needs a migration | CONFIRMED (ai_runs columns, m20260929_000111_ai_run_tables.rs:55-76). Additive ALTER precedent: m20260929_000113. Latest is m20261118_000156, so next is 000157. | Section 2. |
| 24 | Visibility gate | APPLIES TO THE OLD DESIGN ONLY. With a separate registry nothing is added to capabilities() (capabilities.rs:173). | Tested instead as: advertised == permitted per profile and mode. |
| 25 | Preview for no-account ops; stale previews | CONFIRMED. | Preview states explicitly that no ledger account is touched for non-posting ops; version stamps bound in the approval. |
| 26 | Slice 0+1 too large | CONFIRMED (305 OPS + 24 INTERNAL, plus suite::OPS and tax::OPS of 2). | Section 12 PR split. |
| 27 | Eval cost, context size | CONFIRMED. | Table-driven policy matrix plus one DB smoke per group; own schema builder emits schema, generator and validator; measured size caps. |

## 1. Architecture and module layout

- finance/copilot/reach/{mod,tool,decision,decisions,schema,normalize,facts,preview,gate,groups/*}.rs. All hand written. No generated file edited.
- A reach tool is NOT in copilot::tools::tool_specs() (tools.rs:399-432 pattern is not followed). Consequences: required_scope(name) is None (tools.rs:437), so tools::invoke_with_origin returns Unknown before audit or dispatch (tools.rs:636-638); MCP list and call, GET /copilot/tools and manual invoke see nothing; the global tool_specs() needs no filtering change.
- The runner merges `reach::specs_for(binding, fctx)` into the model's tool list beside capabilities::tools_for (runner.rs:335). Specs carry effect Mutation so the existing park branch (runner.rs:632) triggers; the pre-park stage (section 4) runs first.
- New entry `tools::invoke_reach(registry, ctx, name, args_or_staged, binding, execution_id)` is the only caller of command_gate::submit_reach. It factors the existing TOOL_INVOKED audit (tools.rs:658-672) into a shared helper so audit-before-dispatch holds identically.
- effect_kind_of (store.rs:2066-2080) returns 'internal' for unknown names. Add reach names as 'gate' in the same PR that lands receipt-first replay (section 6); the container test for that PR proves replay is idempotent.
- api/v2 coverage test lives in a test-only module under api/v2/suite (it needs the private ops module); there is no dispatch.rs.

## 2. Profile binding, mode and ceiling

```
ReachBinding { profile_id: &'static str, mode: RunMode }   // server-derived, never client or payload supplied
```
- ai_runs gains `profile VARCHAR(63) NULL` (migration m20261118_000157, additive ALTER like m20260929_000113; register in the tenant_template migrator). Run, StartRunRequest and store.create_run_and_message carry it; the resume and approve paths load it from the run row. StartRunRequest validation: profile must exist, have a reach grant, its principal class must match (User for chat), mode must be in the profile's modes; otherwise 400. No profile means zero reach tools.
- AgentProfile (profiles.rs:85-115) gains `reach: Option<ReachGrant { groups, principal_kinds, writes: bool }>`. EffectClass (sme/types.rs:33-36) is NOT changed, so effect_rank and sme contracts are untouched. Existing `principal_kinds` stays service-only for sme; the reach grant declares PrincipalClass::User (profiles.rs:44-47) for chat.
- Reuse existing ids: agent.ar_specialist (ar desk) and agent.ap_specialist (ap desk). Ceiling check: ar_specialist already lists invoice:draft, bill:draft, payment:record, party:read (profiles.rs:160-170); ap_specialist lists only party:read and payment:record (profiles.rs:148-152), so ap.draft_bill needs bill:draft ADDED to the ap ceiling (a one-line, owner-visible change). Later groups with no existing profile (banking_recon, stock, expenses, tax drafts) add new agent.* ids in their slices.
- reach::gate::check(binding, tool, fctx) is the ONE predicate used by listing, by pre-park stage, by approve, and by submit_command: tool in the profile's group tool names; mode in profile.modes and, for writes, mode == Act; tool.effect within the grant (writes: true); every capability the tool needs (policy_for(op) any-of from authority.rs plus tool.caps_all ALL-of) inside the profile ceiling; principal class matches; scope present (ledger:write for slice 1: invoice:draft, bill:draft and payment:record all map to ledger:write, finance/authorization/roles.rs:145-155). The profile can only subtract; the user's own capabilities still gate inside the domain (documents/service.rs:36-70, receivables/service.rs:511).
- agent_profile policy fact = binding.profile_id. Journal tools keep "copilot".
- Invariant test (capabilities.rs:6-10 posture): for every profile x mode x principal fixture, names listed == names for which gate::check is Ok, and invoke_reach on any unlisted name returns a refusal with no audit and no dispatch. A second test: tool_specs() contains no reach name and tools::invoke on one returns Unknown.

## 3. Tool contract and sealed writes

```rust
pub struct Tool<S: 'static> {
  name, op, groups, description(<=240), schema: fn()->Schema,        // Schema is our builder type
  review: Review, undo: Undo,                                         // Undo::Offered(tool)|CreationOnly|Person(text)
  caps_all: &'static [&'static str],                                  // ALL-of, stricter than the boundary any-of
  pins: &'static [Pin],                                               // Absent(path) | Fixed(path,value) | System(kind)
  fact_keys: &'static [&'static str],                                 // only keys the tool may add to policy facts
  decode: fn(&Value)->Result<S,ApiErr>,                               // = specs::decode_*_v
  facts: for<'a> fn(&'a FactCx,&'a S)->BoxFuture<'a,Result<Facts,ReachErr>>,
  preview: fn(&S,&Facts,&VerdictView)->ReadablePreview,               // exhaustive destructure, no ..
  exec: for<'a> fn(&'a DbRegistry,&'a ResolvedExecutionContext,&'a str,S)->BoxFuture<'a,Result<Execution,ReachErr>>,
  parity: Parity { decoder, service_fn, generated_file, generated_op },
  evals: &'static [EvalSpec],
}
```
- `StagedWrite` has private fields and is built only by `reach::stage(registry, ctx, binding, tool_name, raw_args)`. submit_command takes `&StagedWrite`, then RE-DERIVES from the tool registry by name: op, contract_version (authority::policy_for), caps, review class, pins (normalise is idempotent; the payload must equal normalise(payload)), digest, amount and currency (recomputed from the payload, never caller supplied). A hand-built intent cannot exist outside the reach module; a test asserts that a payload with kind CREDIT_NOTE under ar.draft_invoice fails normalise and that a forged fact key is rejected.
- Policy facts: reach facts may add only keys in tool.fact_keys (slice 1: party_known, similar_open_drafts, open_item_residual); base keys (operation, agent_channel, agent_profile, amount, currency) are inserted last and win. Policy rules read top-level facts (workflow/policy.rs:622-634).
- DECISIONS stays keyed by op (one row for every op in ops::OPS, ops::INTERNAL, suite::OPS, tax::OPS; 305 + 24 + suite + 2) and answers Offer/Exclude/Floor/NotForModel/GateNative. Everything tool-specific (pins, caps_all, review class) is keyed by tool NAME, so two tools over commercial.document.draft cannot inherit each other's pins. `journal.post` is GateNative and submit_command refuses it.

## 4. Stage, park, approve, execute (digest and facts bound end to end)

1. Model calls a reach write tool. Runner (before the Mutation branch parks, runner.rs:632) calls `reach::stage`: gate::check, reject unknown keys, floats, and model-supplied pinned or system keys; normalise (section 5); decode (decode_*_v); run `facts` read-only in one snapshot (party, tax codes, open item row, gross via calculate); build ReadablePreview; compute bound_digest and facts_hash; call `act_gate::evaluate_intent` (records the policy decision, mints no approval, executes nothing).
2. A validation failure, an over-size preview, or a DENY returns an inline tool result and does NOT park or spend an approval. The model sees a reason CLASS only ("invalid field X: expected ...", "refused by workspace policy"), never a threshold, cap or rule key.
3. Otherwise park with payload = NORMALISED payload (not raw arguments) and target = { effect, tool, op, bound_digest, facts_hash, preview, staged_at, source:{kind,id,version} }. ai_write_proposals.target is already nullable JSONB (m20260929_000111). Expiry stays 24h but see step 5.
4. tool.approval_required carries the preview (store.rs:2841-2845). The web card renders it (section 7).
5. On approve, runner resolves the binding from the RUN ROW and calls invoke_reach with the parked payload and staged refs. submit_command: refuses with preview_stale if (a) the digest re-derived from the parked payload differs from the staged digest, or (b) re-read facts hash differs (stage at 23:50, tax rate changed, open item moved), or (c) the approval's source_version differs from the row version observed inside the grant (section 6). A preview_stale result settles the execution as failed with a message telling the model to re-propose. The click therefore authorises exactly the payload and facts the person saw. Nothing is filled at execute: all system values (book_id, source_channel, any future dates) are resolved at stage and live in the digested payload.
6. Chat always needs the click even on ALLOW (Origin::Human decides the minted approval, act_gate.rs:602-687). The card says "policy would allow; confirmation still required".

## 5. Normalisation and per-field scales

normalize(args)->Value: reject unknown keys, floats, and model-supplied pinned or system keys; apply pins; canonicalise by declared field type: Money4, Qty8, Price8, Pct6, Date (ISO), Uuid (lowercase hyphenated), Text(max_len, control chars stripped), Enum. Decimals are canonicalised with Decimal::normalize (value-preserving, so "10", "10.0", "10.0000" digest equally), NEVER rounded; excess scale is rejected, matching calc bounds (calc.rs:47-49) and the stricter-than decoder parse_decimal (wire.rs:417-423). Nulls dropped (digest::canonical_json drops null members, commands/digest.rs:128-175). Payload at most 64 KiB (envelope.rs:25). Idempotency keys never enter the payload.
Validation is by running the real code: stage runs calc::calculate over the parsed lines, so a malformed or over-scale value fails inline before any approval, never after a click (handler parse errors surface only inside the tx, corrections.rs:290-304). The schema builder emits JSON Schema, a proptest strategy and a validator from one definition, so no new dependency is needed.

## 6. submit_command and the fail-closed grant

submit_command chain (finance/copilot/act_gate.rs, beside submit_journal at :450):
0. Receipt-first: `uow::peek_receipt(registry, ctx, op, "copilot-act:{anchor}:post")` (new pub(crate), NO audit write, unlike resolve_outcome which appends a RECOVERY row every call, uow.rs:431-465). If a receipt exists, return its recorded outcome (Succeeded as deduplicated Committed with business ids; Denied or Failed as recorded) WITHOUT re-evaluating facts or policy. This fixes crash-retry judged against a changed world (runner.rs:1441-1446, 1540-1552) and the same latent defect in submit_journal (act_gate.rs:511-579), which gets the same step.
1. offered_reason(op): only DECISIONS Offer passes; legacy excluded_reason also applied (unchanged, act_gate.rs:98-109).
2. reach::gate::check again (execute-time re-check), plus principal capability.
3. Facts: base facts with binding.profile_id, tool facts, amount from the tool. A missing amount fact on an amount-bearing tool HOLDS (requirement 1.8; amount ops return UNKNOWN when absent, policy.rs:584-590).
4. evaluate_agent_write (workflow/service.rs:373) records the decision with command_type == op and payload_digest == bound_digest.
5. apply_floor (:124) then apply_review_floor (Review::Always upgrades ALLOW to REQUIRE_APPROVAL; needs the ADR-0011 amendment before any Always tool is offered, slice 3).
6. DENY: recorded, no approval. REQUIRE_APPROVAL without a human decision: Held (slice 1 never reaches this). ALLOW or human click: propose through grounding with NewApproval.source_kind/id/version, amount, currency, impact_preview = readable (<=16 KiB), ttl_secs = 900 (the approval is created and decided in the same call, so a short TTL costs nothing and limits stranded approvals), request_nonce = positive i64 hashed from anchor (replaces the hard-coded 1 at act_gate.rs:623; an identical approval already terminal maps to a Denied approval_terminal via refusal(), since request returns idempotency_conflict, workflow/approval.rs:259-265).
7. execute_bound_write under `uow::with_grant`.

drive() (act_gate.rs:592) is generalised over `Bound::{Journal(BridgedIntent), Command(&StagedWrite)}`; submit_journal becomes a thin wrapper and keeps its own chain (journal.post stays on grounding::propose/execute, bridge.rs:372-375).

**ActGrant (finance/commands/uow.rs):** a task-local beside AMBIENT (uow.rs:136-161) holding { operation, approval_id, bound_digest, observe: Option<fn>, state: Arc<AtomicU8> }. uow::execute reads it in the OUTER frame (same task as the caller; nothing relies on propagation into the tx) and, when present, wraps the handler:
- First uow::execute under the grant whose command_type != grant.operation, or any second execute under the same grant: the wrapper returns uow::recorded(Denied, FORBIDDEN, grant_operation_mismatch). It returns from inside the handler, so claim_receipt is finalised through step 10 like bridge.rs:440-458; no receipt is left claimed.
- Matching op: wrapper runs verify_binding(tx, ctx, inv, approval_id, grant.bound_digest, ObservedFacts{source_version from grant.observe, read under the same locks}); denial codes (APPROVAL_REQUIRED, APPROVAL_STALE, FORBIDDEN, RESOURCE_NOT_FOUND) become recorded Denied; success runs consume_binding then the domain handler. Replay returns before the handler (uow.rs:316-324), so replay never consumes. A handler Err rolls consumption back.
- After the dispatch future resolves, with_grant asserts: Committed implies state == Consumed; Replay or Denied is fine; anything else returns an error and logs an alert. This is a tripwire for task-local loss (a spawned task), not the guard; the guard is the wrapper. A source-scan test forbids tokio::spawn in the service modules behind offered tools.
- verify against the GATE digest, not the domain envelope (domain envelopes carry echo payloads and verify_bound_approval is a no-op for non-approval_bound ops, authority.rs:1073-1075). authority::authorize still demands the principal's own capability (ALLOW never elevates anyone).
- Per-arm tests: arm op literal == the service OP const (documents/service.rs:25-26, receivables OP_DISPUTE) in a non-Docker test; container test proves the grant is consumed; deliberately mismatched arm and a double-executing service fn are denied.
- On VERSION_CONFLICT or any deterministic failure after approval, revoke the approval (workflow::service::revoke_approval, service.rs:607-634).

## 7. Readable previews and injection hardening

- Preview is a total function. Every exposed field is either rendered or on a documented immaterial list (test destructures the spec exhaustively). Free text (memo, line description) is rendered verbatim as a quoted, length-capped, control-stripped string labelled "from the assistant, unverified", as plain text nodes, never markdown or HTML.
- Model-facing schemas are narrow on purpose. Not exposed or pinned absent for ar.draft_invoice and ap.draft_bill: kind (pinned), book_id and source_channel (system), series_id, payment_terms_id, tax_mode, account_id, dimension_set_id, source_line_ref, original_header_id, independent_credit_reason, doc_discount_percent and doc_discount_amount. DraftSpec has no approval_id (specs.rs:1572-1590), so that pin applies only to later ops. Lines at most 50, memo at most 500 chars, description at most 200 chars, so the whole preview fits 16 KiB. If it does not fit, stage refuses inline with "N lines, total X"; it never elides.
- ReadablePreview { headline, outcome (WillRun|NeedsApproval|Denied|PersonOnly), rule {outcome, rule_name, why, floor_applied, review_only}, amount (render::format_money, 4dp), effects[], accounts: Touched::None{reason}|Accounts[...], warnings[], undo }. Non-posting ops say "No ledger entry; no account is touched until the document is issued" (requirement 2.3 "accounts touched" is answered explicitly). Party and account names fall back to "unknown party (ref)" plus a warning; a bare UUID is never the subject. Rule text (cap, rule name) is shown to PEOPLE on the approval card only; the model sees the outcome class.
- Warnings: near-duplicate open draft for the same party (similar_open_drafts fact), draft cannot be undone by the assistant, free-text provenance (run id and attached evidence ids when the run has them, UNVERIFIED how runner exposes context_refs).
- Web (apps/web/src/features/ask/AskProposalPages.tsx:82-89,215-235): card shows headline, effects, amount, rule and warnings; raw JSON only behind a disclosure. Follow /Users/jai/.agents/skills/frontend-design-spec/SKILL.md and /Users/jai/.agents/DESIGN.md (tabular numerals for money, status never by colour alone). Component test asserts headline and rule text.

## 8. Slice-1 tools in detail

| Tool | Op | Caps (caps_all) | Amount fact | Undo |
|---|---|---|---|---|
| ar.draft_invoice | commercial.document.draft, kind pinned INVOICE | invoice:draft (documents/service.rs:36-41) | gross from calculate over staged lines (not drafts::preview) | Person (discard is review-only, slice 3) |
| ap.draft_bill | same op, kind pinned BILL | bill:draft | same | Person |
| ar.dispute_item | receivables.open_item.dispute (receivables/service.rs:505-559) | payment:record | open item open_amount and currency, pre-read | Person (resolve_dispute is review-only, not offered) |

- party_known = party exists, active, role matches, and has prior issued history (table and getter names UNVERIFIED; builder to locate). Definition needs owner confirmation (open decision 4).
- Dispute stamps source = (AR_OPEN_ITEM, open_item_id, row_version) into the approval and the digest target; the grant's observe hook reads row_version under the lock so a moved item yields APPROVAL_STALE (approval.rs:1096-1108). DisputeSpec has no expected_version (receivables/types.rs:399-403), so this is how staleness is bound. The handler already refuses a non-open item (receivables/lifecycle.rs:346-351).
- Drafts bind no source version (creation); the residual race is a tax-code change between the facts re-read and the handler, bounded by non-posting and the handler's own calculation. Stated, not hidden.
- Stage-time gross equals drafts::preview(created draft) is a container test including inclusive tax, a document-level discount (via a direct spec, since the model schema hides it) and a midpoint rounding case. Per-line vs whole-document rounding is the main drift risk: create_draft calculates per line with no document discount (corrections.rs:305-323) while issue and preview calculate the whole document, so facts uses the whole-document form.

## 9. Classification and lints

Classes: Policy (non-posting, may be ALLOW under a bespoke policy), Always (ALLOW upgraded to REQUIRE_APPROVAL; needs ADR amendment), ProposeOnly (op verifies its own domain approval digest, so a gate approval cannot unlock it; tool only stages), Floor, Exclude, GateNative (journal.post).
Lints (default suite): a Policy op holds no entity:manage or policy:manage; has Undo::Offered, CreationOnly or Person (Person is flagged to the owner as an interpretation of ADR-0011 item 6); never posts; Offer ops sharing an engine with an Excluded op are at least Always. Name lint: any op ending .decide .decide_tolerance .approve .review .attest or containing .policy. .secret .store is never Offer. 55 ops map to an empty capability set (authority.rs, authorize skips at :1025-1026); an Offer op with an empty set must carry caps_all (test). Reads in banking, close, fx, treasury, posting and books do no capability check in the handlers (domains/close.rs:253-390, domains/treasury.rs:287-340), so the tool layer enforces the intended capability.
Later-slice Policy candidates, each subject to the lints: receivables promise and close; commercial.document.update; payables bill.register, submit, hold; procurement requisition and PO create and submit; recon.candidates.generate and recon.match.reject; inventory reserve, release, transfer dispatch and cancel; expenses claim register, submit, sync; close.readiness.evaluate; temporal.snapshot.capture; projects commitment, time and cost drafts; reads. Moved to Always: tax.gst.draft.save, payments.unapplied.apply, corrections.credit.apply. EXCLUDED: tax.profile.save, receivables.allocation.apply, both open_item.materialize ops, simulation.scenario.apply, assets approval-bound ops (digest fixed point not runtime-verified), close.period.request_reopen. Not offered through reach (covered by sme.preview_*): payments.payment.record, payments.receipt.record, recon.match.confirm, commercial.document.correct.

## 10. Policy data and the slice-1 test matrix

No preset changes. The routine preset ALLOWs only command_in [journal.post] with period_open (presets.rs:86-96), so drafts and disputes HOLD under both shipped presets; a test asserts exactly that ("no widening"). Matrix, per tool, as a table-driven property over the pure policy engine plus one DB smoke per group:
- REQUIRE_APPROVAL: default preset; bespoke set with amount over cap; party_known false.
- ALLOW: bespoke set `command_in [tool op] + amount_lte cap`, installed with install_policy; asserted in Rust via stage then submit_command(Origin::Rest) (no public surface reaches it; chat still clicks).
- DENY: bespoke deny rule on amount_gt hard cap. Closed-period DENY is dropped for drafts and disputes: they carry no accounting date, WriteIntent has none, and a missing period_open is UNKNOWN, which never denies (policy.rs:466-472,629-633). Inactive party is an inline stage error, not a policy DENY.
- FLOOR: payments.release and tax return filing stay held under an ALLOW-everything set (unit-level; those ops are not offered).
Eval file: tests-container/tests/finance_copilot_tool_groups.rs on the canonical lane (copilot_evals.rs is legacy-lane, asserts canonical tools absent, :1090), case! pattern copilot_evals.rs:258-268.

## 11. Spec amendments (for owner review, not applied here)

- requirements.md 2.1 and design.md "Later slices": change derived to registry-checked. Drift guards that stand in for derivation: coverage test over every op, authority snapshot per Offer and Floor row, golden catalog (tool, op, schema hash, caps, caps_all, pins, class), schema-decoder agreement property test (generated instance from our own schema builder must decode, a deleted required field must fail, unknown keys rejected), source-scan parity of decoder and service fn against the generated closure (precedent src/graphql/tests.rs:104 with include_str!). If a schema generator is later found outside the repo, it can emit Tool schemas behind the same shape.
- ADR-0011: add the review-only class (Always) and, if wanted, floor rows for psp.dispatch.submit, close.period.commit, close.signoff.record. Item 1 lists workflow.preview.create in the flow; 2a does not call it (impact_preview is empty, act_gate.rs propose). Reach stores the readable preview in NewApproval.impact_preview; whether to also write a P10 preview artifact is open decision 5.
- AGENTS.md Command_Gate wording: reach writes pass copilot::command_gate::submit_reach (scope check plus COMMAND_SUBMITTED audit before dispatch) then the policy gate; command_gate::forward is unchanged.

## 12. Slicing into PRs that each ship value

- PR-A (no behaviour change): DECISIONS table for every op, coverage, authority snapshot, golden catalog, lints. Seed from this output's lists.
- PR-B: uow ActGrant (wrapper, mismatch denial, tripwire), act_gate WriteIntent-free StagedWrite plumbing, submit_command, receipt-first for both paths, nonce fix, refusal mapping, peek_receipt; proven on commercial.document.draft with a test-only registration; journal regression suite unchanged.
- PR-C: migration 000157 and Run.profile; reach registry, ReachBinding, gate::check, specs_for; runner pre-park stage, normalised parked payload, staged digest and facts hash, preview_stale at approve; invoke_reach; effect_kind_of gate; profile reach grants and ceiling update for ap.
- PR-D: ReadablePreview renderer, approval impact_preview, tool.approval_required event, web card and test.
- PR-E: the three tools and finance_copilot_tool_groups.rs cases; golden schema byte sizes recorded. Caps are set from measurement (initial: at most 8 tools per profile, schema at most 4 KiB, description at most 240); review before slice 2.
- Slice 2: more AR/AP Policy tools; persisted intent table and release executor (spec below); REST/MCP only with explicit profile and client_ref, aggregate facts and rate limit on stage.
- Slice 3: Always class (after ADR amendment): write_off, discard, resolve_dispute, quote.convert, banking review ops; propose-only ops.
- Slice 4 stock and expenses; slice 5 close assistant and tax drafts (Always); slice 6 inline ALLOW from chat if the owner agrees.
Release executor spec (slice 2): ai_write_intents row (anchor, tool, op, normalised payload, digest, facts hash, readable, approval_id, binding) written in the SAME transaction as the approval request; a person's decision triggers a worker that re-runs the full chain (exclusion, floor, offered_reason, policy DENY, period, profile and capability, staleness) and executes under the grant; it never executes from an approval id alone.

## 13. Residual risks and unverified items

- No batch work: a chat write parks the run and skips the rest of the turn (runner.rs:625-675).
- Gross can drift between the facts re-read and the handler for drafts (see section 8).
- Whether the executing principal of a human-approved held proposal is the agent or the approver is unverified; close.signoff.record and fx.rates.manual stay Floor or Exclude until it is.
- Several getters (non-locking open-item read, party history, party name) are UNVERIFIED by name; builder to locate.
- Connectors are fakes in this binary; psp.* and document_delivery.* stay excluded.
- Container and Docker suites cannot run in the Claude sandbox; use usable_core_db.rs with LEDGERMIND_TEST_PG_HOST locally and scripts/run-suite-counted.py in CI.


## Generic gated submit
```rust

// finance/copilot/act_gate.rs, beside submit_journal. StagedWrite is sealed: private fields, constructed only by reach::stage.
pub async fn submit_command(registry: &DbRegistry, ctx: &TenantContext, staged: &StagedWrite, binding: &ReachBinding, execution_id: Option<Uuid>, origin: Origin) -> Result<ActGateResult, PersistenceError>
// reach::stage(registry: &DbRegistry, ctx: &TenantContext, binding: &ReachBinding, tool: &str, raw_args: &Value) -> Result<StagedWrite, StageError>   // normalise, decode, facts, preview, digest, facts_hash
// reach::ReachBinding { profile_id: &'static str, mode: RunMode }   // derived from the ai_runs row, never from client or payload
// StagedWrite exposes read-only accessors: tool, op, normalised payload, bound_digest, facts_hash, readable preview, source (kind,id,version). op, caps, review class, pins, amount and currency are RE-DERIVED inside submit_command from the tool registry by tool name.
// ActGateResult gains: business_ids: Vec<{kind,id}>, result_summary: Option<Value> (per-tool allowlist, e.g. header_id, temporary_ref, row_version, work_item_id)
// Internal chain: receipt-first via uow::peek_receipt(op, "copilot-act:{anchor}:post") -> offered_reason(op) + legacy excluded_reason -> reach::gate::check -> facts (base keys win, profile from binding) -> evaluate_agent_write -> apply_floor -> apply_review_floor -> DENY | Held | ALLOW-or-click -> propose (source_version, amount, impact_preview<=16KiB, ttl 900s, nonce hashed from anchor) -> execute_bound_write
// execute_bound_write(registry, fctx, approval_id, key="copilot-act:{anchor}:post", staged) -> Result<Execution, CommandError>: re-derives the digest from the parked payload, refuses preview_stale on digest or facts-hash drift, then uow::with_grant(ActGrant{operation, approval_id, bound_digest, observe}, tool.exec(registry, fctx, key, decode(payload)))
// command_gate::submit_reach(registry, ctx, staged, binding, execution_id, origin): scope check + COMMAND_SUBMITTED audit, then submit_command. command_gate::forward is unchanged.

```


## First slice

Chat-only, non-posting, no money movement, no preset change. Delivered as PRs A to E (design section 12): PR-A the DECISIONS table and tripwire tests with no behaviour change; PR-B uow ActGrant (handler wrapper, fail closed), submit_command, receipt-first replay for journals and commands, nonce fix, proven on a test-only registration of commercial.document.draft with the 2a journal regression suite unchanged; PR-C migration 000157 (ai_runs.profile), ReachBinding, reach registry kept out of tool_specs(), reach-specific gate, runner pre-park stage with parked normalised payload, staged digest and facts hash, preview_stale at approve; PR-D ReadablePreview, approval impact_preview, tool.approval_required event and the web card; PR-E the three tools (ar.draft_invoice, ap.draft_bill, ar.dispute_item) and finance_copilot_tool_groups.rs. REST, MCP, GET /copilot/tools and manual invoke cannot see or call reach tools. Under both shipped presets these tools HOLD for a click; ALLOW and DENY are proven with bespoke policy sets through stage then submit_command in tests, and have no user-visible effect until inline ALLOW is approved by the owner. Explicitly out: issue, void, correct, write_off, discard, anything posting, payments, bank, close, inventory, tax, REST/MCP reach, the Held-approval release executor, inline ALLOW from chat, any preset or policy-data change.


Ops:

- commercial.document.draft (tool ar.draft_invoice: kind pinned INVOICE, caps_all invoice:draft, Review::Policy, amount fact = gross computed at stage time from calc::calculate over the staged lines with tax codes loaded via documents::tax::load_tax_code; Undo::Person)
- commercial.document.draft (tool ap.draft_bill: kind pinned BILL, caps_all bill:draft, Review::Policy, same amount fact; requires bill:draft added to the agent.ap_specialist ceiling; Undo::Person)
- receivables.open_item.dispute (tool ar.dispute_item: caps_all payment:record, Review::Policy, amount fact = open item open_amount and currency pre-read, source stamp (AR_OPEN_ITEM, id, row_version) bound into approval and digest target; no posting; Undo::Person because resolve_dispute is review-only and not offered)

## Floor operations (8)

- payments.release
- tax.return.*.file
- tax.return.*.filed
- tax.return.*.mark_filed
- tax.return.*.submit
- psp.dispatch.submit (proposed addition; needs ADR-0011 amendment, otherwise Exclude)
- close.period.commit (proposed addition; needs ADR-0011 amendment, otherwise Exclude)
- close.signoff.record (proposed addition; needs ADR-0011 amendment, otherwise Exclude until the executing principal of a human-approved proposal is verified)

## Review-only operations (142)

- Class rule: Review::Always. apply_review_floor upgrades ALLOW to REQUIRE_APPROVAL. Nothing in this class is offered before slice 3 and the ADR-0011 amendment (or seeded policy data plus a no-preset-can-ALLOW test).
- MOVED here from policy-eligible after review: tax.gst.draft.save (needs entity:manage and tax:write), payments.unapplied.apply (posting scope, reaches the allocation engine, undo is review-only), corrections.credit.apply (no offered inverse)
- receivables.allocation.reverse
- receivables.open_item.resolve_dispute
- receivables.open_item.write_off
- receivables.quote.convert
- commercial.catalog.upsert
- commercial.document.discard
- commercial.document.fulfill
- commercial.party.create
- commercial.party.update
- commercial.terms.upsert
- revenue.billing.execute
- revenue.contract.activate
- revenue.contract.cancel
- revenue.contract.complete
- revenue.contract.create
- revenue.credit.issue
- revenue.recognition.execute
- corrections.credit.unwind
- corrections.payment.reverse
- corrections.refund.apply
- payments.allocation.reverse
- payments.chargeback.record
- payments.prepare
- payments.refund.record
- payables.bill.cancel
- payables.allocation.apply (debit_note variant only)
- payables.allocation.reverse
- payables.open_item.write_off
- payables.open_item.release_hold
- payables.open_item.close
- procurement.requisition.cancel
- procurement.requisition.convert
- procurement.po.cancel
- procurement.receipt.record
- procurement.match.apply
- procurement.match.receive
- expenses.claim.cancel
- expenses.card.clear
- banking.account.open
- banking.account.update
- banking.import.stage
- recon.session.open
- recon.match.commit
- recon.match.reverse
- recon.line.ignore
- recon.line.park
- recon.session.close
- treasury.cash_accounts.declare
- treasury.assumptions.register
- treasury.assumptions.withdraw
- treasury.suggestions.propose
- treasury.suggestions.apply
- fx.rates.manual
- fx.receipt.record
- fx.payment.record
- fx.unapplied.apply
- fx.allocation.reverse
- fx.revaluation.run
- fx.revaluation.reverse
- inventory.item.create
- inventory.item.update
- inventory.warehouse.create
- inventory.location.create
- inventory.source_document.register
- inventory.receipt
- inventory.issue
- inventory.adjust
- inventory.transfer.receive
- projects.cost_center.create
- projects.project.create
- projects.project.transition
- projects.milestone.create
- projects.milestone.transition
- projects.budget.create
- projects.budget.close
- projects.commitment.commit
- projects.commitment.consume
- projects.commitment.release
- projects.time.transition
- projects.time.price
- projects.cost.transition
- projects.rate_profile.create
- projects.rate_profile.retire
- projects.rate_version.create
- projects.recurring.create
- projects.recurring.add_version
- projects.recurring.transition
- projects.recurring.cancel
- projects.recurring.renew
- projects.recurring.generate
- projects.recurring.repair
- projects.recurring.usage
- projects.driver.create
- projects.driver.retire
- projects.allocation.run
- assets.asset.register
- assets.asset.capitalize
- assets.occurrence.post
- assets.occurrence.post_due
- assets.deferral.register
- assets.lease.register
- assets.lease.activate
- core.accounts.upsert
- books.adjustment.post
- books.batch.post
- books.secondary.create
- books.map.create
- books.map.activate
- close.definition.create
- close.definition.revise
- close.definition.activate
- close.definition.retire
- close.run.open
- close.evidence.attach (check_key required)
- close.fiscal_year.open
- controls.alerts.acknowledge
- extensions.packs.suspend
- evidence.append_version
- evidence.link
- evidence.register
- evidence.set_hold
- extraction.record
- document_delivery.dispatch
- document_delivery.requeue
- psp.dispatch.reconcile
- psp.settlement.land
- intercompany.operation.prepare
- intercompany.operation.commit
- intercompany.operation.compensate
- intercompany.operation.compensation_required
- intercompany.operation.reconcile
- consolidation.elimination_rule.create
- consolidation.elimination_rule.retire
- consolidation.group.activate
- consolidation.group.create
- consolidation.mapping.put
- consolidation.mapping.retire
- consolidation.member.remove
- consolidation.member.update
- PROPOSE-ONLY subset (own domain approval digest, so a gate approval cannot unlock it; the tool only stages through submit_command as Review::Always and a person runs the domain step; there are no direct tools): commercial.document.issue, commercial.document.void, commercial.document.cancel_replace, payables.bill.post, expenses.claim.post, expenses.claim.void, corrections.payment.correct, recon.adjustment.record, projects.wip.recognize, intercompany.operation.*

Update, 8 December 2026 (ADR-0011, fourth batch): seven everyday operations from the lists above are now offered as `Review::Always` chat tools. For two the "propose-only" classification was narrower than it read: `commercial.document.issue` verifies a domain approval only when the numbering series has `requires_approval`, and `payables.bill.post` verifies the approval a person already decided on the bill, not one the caller supplies. Both therefore execute under the gate's grant in those cases, with no domain check changed.

## Excluded operations (112)

- workflow.approval.decide
- workflow.approval.request
- workflow.approval.revoke
- workflow.approvals.expire_overdue
- workflow.dead_letter.resolve
- workflow.execute
- workflow.policy.activate
- workflow.policy.evaluate
- workflow.policy.upsert_set
- workflow.preview.create
- workflow.previews.expire_overdue
- workflow.workitem.claim
- workflow.workitem.claim_next
- workflow.workitem.create
- workflow.workitem.transition
- workflow.workitems.sync_dead_letters
- agent.automation.activate
- agent.automation.cancel
- agent.automation.disable
- agent.automation.import
- agent.automation.register
- agent.automation.suspend
- agent.eval.dataset.register
- agent.eval.run.queue
- controls.definitions.register
- controls.seed
- extensions.config.append
- extensions.config.review
- extensions.packs.activate
- extensions.packs.register
- payments.approve
- payables.bill.decide
- payables.bill.resolve_duplicate
- procurement.requisition.decide
- procurement.po.decide
- procurement.receipt.decide_tolerance
- procurement.match.decide
- procurement.match.policy.set
- procurement.po.mark_billed
- procurement.po.mark_paid
- procurement.budget.create
- procurement.budget.close
- expenses.claim.decide
- expenses.claim.resolve_duplicate
- expenses.policy.upsert
- expenses.policy.activate
- receivables.allocation.apply
- receivables.open_item.materialize
- payables.open_item.materialize
- commercial.account_role.map
- commercial.bank_detail.store
- commercial.beneficiary.register
- commercial.beneficiary.revise
- commercial.contact.map
- commercial.contacts.import
- commercial.document_series.upsert
- revenue.contract.modify
- revenue.schedule.scan
- banking.import.parse
- banking.import.commit
- fx.rates.publish
- inventory.costing_policy.set
- projects.entry.mark_billed
- projects.rate_version.transition
- projects.recurring.scan
- projects.wip_policy.create
- projects.wip_policy.retire
- projects.pnl.worker
- assets.asset.impair
- assets.asset.dispose
- assets.deferral.settle
- assets.schedule.revise
- assets.lease.profile.create
- assets.lease.profile.enable
- books.initialize
- close.period.reopen
- close.period.request_reopen (NEW: mints an approval and work item outside the gate; no direct tool exists in this design)
- evidence.redact
- evidence.verify_link
- extraction.review
- psp.connection.activate
- psp.connection.open
- psp.connection.request_activation
- psp.dispatch.attest
- psp.webhook.receive
- intercompany.counterpart.accept
- intercompany.counterpart.reject
- consolidation.elimination_rule.review
- consolidation.group.archive
- consolidation.member.add
- migration.activate
- migration.approve
- migration.backup
- migration.expand
- migration.external_scan
- migration.open
- migration.postcheck
- migration.preflight
- migration.quiesce
- migration.rehearse_restore
- migration.resume
- migration.rollback
- migration.verify
- simulation.scenario.apply
- tax.profile.save (NEW: entity:manage configuration feeding later computation)
- payments.payment.record (NEW: covered by sme.preview_record_payment, one write path per op)
- payments.receipt.record (NEW: covered by sme.preview_record_receipt)
- recon.match.confirm (NEW: covered by sme.preview_confirm_match)
- commercial.document.correct (NEW for direct reach: covered by sme.preview_correct_document)
- GateNative, refused by submit_command: journal.post (handled only by submit_journal; excluded_reason(journal.post) stays None, act_gate.rs:890)
- INTERNAL (never offered, asserted by test): banking.import.process, bank.statement_line, books.leg.secondary, procurement.match_tolerance, projects.recurring.draft, projects.recurring.issue, agent.ap_specialist, agent.ar_specialist, agent.automation.run, agent.close_assistant, agent.controller_reviewer, agent.eval.run, document_delivery.deliver, document_delivery.delivered, ic.committed.v1, ic.compensated.v1, ic.intent.v1, ic.reconciled.v1, ic.rejected.v1, migration.backfill.batch, psp.webhook, app.simulation_run
- Any op not explicitly seeded Offer defaults to Exclude (offered_reason default-deny applies only to submit_command; legacy excluded_reason is unchanged); the GET-mounted mutating route jobs/report_ambiguous (domains/jobs.rs:35-52) is never offered

## Task list

- T1 PR-A DECISIONS: reach/decision.rs and reach/decisions.rs with one row per op in ops::OPS (305), ops::INTERNAL (24), suite::OPS and tax::OPS (2), seeded from the lists in this output (Offer only for the three slice ops; everything else Exclude, Floor, NotForModel or GateNative with a one-line reason); the six classification reports are NOT repo files
- T2 PR-A tripwire tests (default suite, no behaviour change): coverage over the union via a test-only module under api/v2/suite (ops module is private), no stale rows, sorted unique, INTERNAL never Offer, mutating GET route never Offer, authority snapshot (caps, approval_bound, contract_version) per Offer and Floor row, empty-capability Offer needs caps_all, name-pattern lint, Policy-class lints (no entity:manage or policy:manage, declared undo), golden catalog file outside tests/golden
- T3 PR-B uow ActGrant: task-local beside AMBIENT (uow.rs:136-161) read in the outer frame of uow::execute; handler WRAPPER that records Denied (uow::recorded) on operation mismatch, second execute, or binding refusal; verify_binding with observe hook then consume_binding then domain handler; with_grant tripwire (Committed implies consumed); revoke approval on deterministic failure; add pub(crate) uow::peek_receipt with no audit write; proptests that ungranted calls, replay, denial receipts and rollback are unchanged; mismatched-arm and double-execute tests; source-scan forbidding tokio::spawn in service modules behind offered tools
- T4 PR-B act_gate: StagedWrite-based submit_command, Bound enum refactor of drive() with submit_journal as a thin wrapper that keeps its own chain; receipt-first step for BOTH paths; offered_reason (new) used only by submit_command while excluded_reason stays unchanged (journal regression: act_gate.rs:890-891 assertions still pass); agent_profile fact from ReachBinding; positive request_nonce hashed from anchor; approval_terminal refusal mapping for IDEMPOTENCY_CONFLICT; ttl 900s; NewApproval source_kind/id/version and ObservedFacts; ActGateResult business_ids and result_summary; base facts win over tool facts; tests that a hand-built payload with kind CREDIT_NOTE and a forged fact are rejected
- T5 PR-B container proofs (usable_core_db.rs with LEDGERMIND_TEST_PG_HOST locally; scripts/run-suite-counted.py in CI): ALLOW executes once with consumption in the same tx; replay does not consume; handler Err rolls back consumption; approval reuse under a new key refused; digest or source-version drift gives recorded DENIED or preview_stale; commit then close period or change policy then re-dispatch same execution id returns deduplicated Committed; second identical dispatch under a new execution id not collapsed; missing capability refused even on ALLOW; cross-tenant approval refused; 2a journal chain unchanged
- T6 PR-C migration m20261118_000157 adding ai_runs.profile (additive ALTER, precedent m20260929_000113), registered in the tenant_template migrator; Run, StartRunRequest (conversations/types.rs, runner.rs:1799-1820), store.create_run_and_message carry profile; StartRunRequest validation (profile exists, has reach grant, principal class matches, mode allowed); resume and approve paths read profile from the run row; resume test shows a parked run keeps its tool set
- T7 PR-C reach core: Tool<S>, ErasedTool, schema builder emitting JSON Schema plus proptest strategy plus validator from one definition, normalize.rs (unknown keys, floats, pinned and system keys rejected; per-field Money4, Qty8, Price8, Pct6, Date, Uuid, Text; never round; reject excess scale; drop nulls), actionable decode-error wrapping, ReachBinding, reach::gate::check (profile membership, mode, effect, capability ceiling, principal, scope), reach::specs_for; reach rows kept OUT of tool_specs(); tools::invoke_reach plus shared TOOL_INVOKED audit helper; command_gate::submit_reach (forward() untouched; test that no reach name resolves through required_scope(action.name) or marker_command_type); effect_kind_of returns gate for reach names
- T8 PR-C profiles: AgentProfile gains reach: Option<ReachGrant> (groups, User principal class, writes); EffectClass unchanged; add bill:draft to agent.ap_specialist ceiling; extend validate_profiles to resolve reach tools by name and prove ceiling subset; invariant test that listed == gate-permitted per profile x mode x principal and unlisted invoke_reach has no audit and no dispatch; tool_specs() contains no reach name; REST/MCP/manual invoke of a reach name returns Unknown
- T9 PR-C runner pre-park stage: normalise, decode, facts, build StagedWrite, act_gate::evaluate_intent (records the decision, no approval, no execution); validation failure, over-16 KiB preview or DENY returns an inline reason-class result without parking; otherwise park the NORMALISED payload with target {effect, tool, op, bound_digest, facts_hash, preview, staged_at, source}; approve and crash-retry call invoke_reach with the parked payload and staged refs; preview_stale when digest, facts hash or observed version differ; test with the clock advanced a day and a tax rate changed between stage and approve; model never sees thresholds or rule keys
- T10 PR-D ReadablePreview: pure renderer (headline, outcome, rule text from recorded PolicyDecisionRow matched_rules, explanation, unknowns; 4dp amount via render::format_money; Touched::None{reason} for non-posting ops; warnings including near-duplicate draft and no-assistant-undo); total-function test via exhaustive destructure plus a documented immaterial list; property test that output is never JSON and never a bare-UUID subject; free text quoted, capped and labelled unverified
- T11 PR-D delivery: NewApproval.impact_preview (<=16 KiB), StageProposal.target.preview, tool.approval_required event (store.rs:2841-2845), AskProposalPages.tsx card (:82-89, :215-235) following /Users/jai/.agents/skills/frontend-design-spec/SKILL.md and /Users/jai/.agents/DESIGN.md (tabular numerals, status not by colour alone, raw JSON behind a disclosure); component test for headline, rule text and warnings
- T12 PR-E tool definitions: ar.draft_invoice, ap.draft_bill (groups/receivables.rs, groups/payables.rs) and ar.dispute_item; narrow schemas per design section 7; pins; facts (draft gross via calc::calculate with load_tax_code, party_known, similar_open_drafts, open_item_residual and row_version); exec owned by the Tool; parity metadata; EvalSpecs; test that stage-time gross equals drafts::preview on the created draft (inclusive tax, doc discount via direct spec, midpoint rounding)
- T13 PR-E tests: schema-decoder agreement property test (>=100 iterations, deadline-free, docstring Property N ... Validates: Requirements 2.x) using the builder-generated instances; deleting a required field fails; unknown key rejected; normalise idempotent and key-order independent; 10, 10.0, 10.0000 digest equally; 8dp unit prices accepted; excess scale rejected; source-scan parity of decoder and service fn with the generated closure (precedent src/graphql/tests.rs:104); arm op literal equals service OP const; golden catalog and recorded schema byte sizes
- T14 PR-E eval and container cases: new tests-container/tests/finance_copilot_tool_groups.rs on the canonical lane (finance_copilot_support.rs, finance_agent_sme_support.rs; case! pattern copilot_evals.rs:258-268): advertised set per profile and mode; Ask and Analyze never stage; malformed or float arg returns inline error without parking; proposal staged with prose preview; approve executes once and returns business ids; HOLD under both shipped presets; table-driven policy matrix (REQUIRE_APPROVAL default and over-cap and unknown party; ALLOW and DENY with bespoke sets via install_policy at finance_copilot_act_gate.rs:728); hand-crafted excluded op denied; ALLOW-everything set cannot execute an unoffered op such as commercial.document.issue; missing capability denied; MCP tools/list and REST list contain no reach tool
- T15 Docs and ledger: record Properties N and dated progress in .kiro/specs/ai-operator/tasks.md (tasks 10 to 14); draft the requirement 2.1 and design.md amendment and the ADR-0011 amendment text (review-only class, optional floor rows, preview artifact question, undo interpretation) for owner review; update AGENTS.md Command_Gate wording to cover command_gate::submit_reach; none applied without owner sign-off
- T16 Slice 2: remaining AR/AP Policy tools (promise, close, document.update, bill.register, bill.submit, open_item.hold, procurement drafts); persisted ai_write_intents table written atomically with the approval and a release executor that re-runs the full chain and never executes from an approval id alone; REST/MCP reach only after explicit profile parameter, client_ref idempotency key, aggregate facts (writes_this_run, amount_today) and rate-limited staging exist
- T17 Slice 3 after the ADR-0011 amendment lands: Always class via apply_review_floor with the property test that no preset can ALLOW Always or floor ops; write_off, discard (needs same-run fact extractor), resolve_dispute, quote.convert, banking review ops; propose-only ops staged through submit_command with previews that say a person must run the domain step
- T18 Later slices: stock, expenses, close assistant, tax drafts (Always), parties; new agent.* profile ids for groups with no existing profile; thin read tools with tool-layer capability enforcement; optional inline ALLOW from chat and multi-proposal staging if the owner approves; optional schema generator if a source is found

## Open decisions for the owner

- 1. Inline ALLOW from chat: should a policy ALLOW run without a click? Slice 1 always requires the click, so ALLOW has no user-visible effect until you decide (slice 6). Also decide whether a non-chat ALLOW surface (Trigger/automation) comes first.
- 2. Shipped autonomy presets stay unchanged, so drafts and disputes HOLD under both presets. Do you want a new preset or policy-data change that can ALLOW drafts or disputes? That widens AI autonomy and needs your sign-off.
- 3. ADR-0011 amendment: add the review-only class (Review::Always), and decide whether psp.dispatch.submit, close.period.commit and close.signoff.record become floor rows. Until then no Always tool is offered.
- 4. Define party_known: proposal is party exists, active, role matches and has prior issued history. Confirm or change.
- 5. ADR-0011 item 1 lists workflow.preview.create in the flow but 2a does not call it. Is a readable preview in NewApproval.impact_preview sufficient, or should the gate also write the P10 preview artifact?
- 6. ADR-0011 item 6 asks for a correct or undo action on every autonomous action. Slice-1 tools declare a person-run undo (discard and resolve_dispute are review-only, slice 3). Accept this interpretation, or hold ALLOW-ability until the assistant has an offered inverse?
- 7. Amend requirement 2.1 and design.md from derived to registry-checked (no generator source or schema artifact found in the repo). Or point me at the generator or contract source so schemas can be derived.
- 8. Add bill:draft to the agent.ap_specialist capability ceiling (profiles.rs:148-152); it can only subtract authority but it changes a declared profile.
- 9. One write per chat turn is an accepted limit (the run parks and skips the rest, runner.rs:625-675). Fund multi-proposal staging as a later slice, or accept it?
- 10. REST/MCP reach tools stay unreachable until a Held-approval release executor, an explicit profile parameter, a client_ref idempotency key, aggregate facts (writes_this_run, amount_today) and rate-limited staging exist. Confirm that ordering.
- 11. Provenance of free text on customer-facing documents: show run id and attached evidence ids on the approval card? (how the runner exposes context_refs is unverified).
