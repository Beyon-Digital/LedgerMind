# India tax depth design (roadmap Phase 5d)

Builds on the runtime pack store (`apps/core/src/tax/store.rs`), the pack model and resolver (`tax/pack.rs`, `tax/provider.rs`), registrations (`tax/registrations.rs`), the one document calculator and issue kernel (`finance/commercial/documents/{calc,issue,posting}.rs`), the AP/AR open-item lanes (`finance/payables`, `finance/receivables`), the money-event lane (`finance/settlements/payments.rs`), the item master (`finance/commercial/master_data/catalog.rs`) and the reach layer (`finance/copilot/reach/`). Eight new tenant-template migrations (slices S2, S4, S5, S6, S7, S8, S9, S10), all additive; nothing issued or posted is rewritten.

## Review resolutions

Every objection from the adversarial review was checked against the code. All were confirmed except where noted.

| # | Objection | Verdict | Resolution |
|---|---|---|---|
| R1 | New RCM, RCM-OUT and BOS0 templates match every line under "known facts only narrow"; nothing supplies the `reverse_charge` fact; conflicts with 5c `outside_scope` | Confirmed (`provider.rs:117-121`; 5c design `outside_scope`) | §1: the reverse-charge fact is computed for every India line by a new pure `tax::rcm::reverse_charge` over pack `rcm-rule:*` data plus a person's draft override, so it is always known when the item category is known. In the depth version every supplier-charged template carries `reverse_charge: false` and the RCM input templates carry `item_category` slabs, so exactly one template survives. 5c's `outside_scope` is changed so an unregistered-supplier input line with the fact `true` is not outside scope. `COMP-IN0` is dropped (§6). Requirement 4.7 defines RCM determination. |
| R2 | `home_scheme: [regular]` on direction-free codes leaves a composition workspace unable to tax a purchase | Confirmed (`in-gst.json:19-92` have only `supply`) | §1: `home_scheme` describes the workspace as supplier, so determination passes it on OUTPUT lines only. On INPUT lines it is unknown and removes nothing, so `GST18` still resolves on a composition taxpayer's bill and §5 makes it `INELIGIBLE`. Property 2 covers both directions. |
| R3 | Withholding and TCS legs cannot carry `tax` metadata without a `code`; with one, the GST report counts them | Confirmed (`posting/plan.rs:252-266`; `tax/service.rs:637-650`) | §8, §11: the withholding and collection legs carry no `tax` object. A journal line has only account, sides, currency, dimension and `tax` (`plan.rs:198-283`). The link is the frozen withholding row's `journal_id` plus the journal description, and the section accounts are dedicated role accounts. |
| R4 | Bill void touches no AP open item; no "existing void absorb" runs in the void path | Confirmed (`corrections.rs:126-136`; `payables/lifecycle.rs:459-560`) | §8: `void_document` gains a payable-side hook, `payables::withholding::on_document_voided`, which reverses the WITHHOLDING allocation and mirrors the withholding journal in the same transaction. The residual absorb stays the existing separate `payables.open_item.close`. Property 15 is restated to match, and S9's file list names the hook. |
| R5 | Threshold, catch-up and YTD cannot be computed when below-threshold bills leave no row | Confirmed | §8: a withholding row is written for every issued bill that names a section, with `amount >= 0`. A zero row has no journal and no allocation. Issued bills of the party that named no section are read from issued headers and listed as "not assessed". |
| R6 | S6 (composition) depends on the GST facts table that arrives in S11 | Confirmed | Slices reordered: GST facts and seller details is now S6, composition is S7, and the later slices shift by one. The dependency list is restated. |
| R7 | Draft `detail.tax_inputs` has no write path | Confirmed (`types.rs:500-565`; `rows.rs:351-391`) | §4a: a new plumbing section in S4 adds `DraftSpec.tax_inputs` and `UpdateDraftSpec.tax_inputs`, writes them in `insert_draft_header` (`$20`) and `update_draft_header` (merged key-wise with 5c's `place_of_supply`), and adds them to the decoders in `api/v2/specs.rs`, `draft_payload` and the api-client types. The per-line ITC override uses `DraftLineSpec.itc_override`, stored in the line's existing `detail` (`rows.rs:659`). |
| R8 | Vendor-advance TDS cannot be reached from PreparePage; release rebuilds RecordSpec without withholding | Confirmed (`intents.rs:67-68`, `:678-697`) | §10, §15: a new person-only page, "Record vendor advance" (`features/money-out/VendorAdvancePage.tsx`), calls `payments.payment.record` with no targets plus the withholding input. Payment intents for on-account advances are deferred (Owner decision 21). PreparePage only shows the bill's net outstanding. |
| R9 | The fixture finding is wrong | Confirmed (`fixtures.rs:158-170` provisions the full template) | Finding and the `pub const` rule removed. |
| R10 | Reversing or correcting a payment with withholding is not covered | Confirmed (`engine.rs:1072-1188`; `payments.rs:1143`) | §10: payment reversal appends a `REVERSED` withholding event and reverses the AR WITHHOLDING allocation in the same transaction. It is refused while an advance withholding is consumed. Correction carries the withholding forward unless restated. Property 18 covers it. |
| R11 | No way to map an existing unit to a UQC | Confirmed (`catalog.rs:119-143` insert-if-absent) | §6: new command `commercial.uom.set_gst_uqc` under `units_of_measure.row_version` (`m20261002_000122...sql:287-299`). The UQC is frozen per line in the facts row, so exports stay deterministic. |
| R12 | `ItcEligibility` vocabulary differs | Confirmed (`tax/gst/review.rs:32-38`) | §5: frozen outcome is now `ELIGIBLE` / `INELIGIBLE` / `UNREVIEWED`, exactly the existing enum, plus `itc_blocked` (a section 17(5) block, maps to `ItcConditions.not_blocked`). |
| R13 | Depth features only in the new pack version; registrations stay pinned | Confirmed | §6 and §7: `set_scheme` to COMPOSITION is refused unless the pinned version declares `BOS0` and the category's rate (`scheme_requires_pack_upgrade`). §5: a pinned version without ITC rules leaves the eligibility columns NULL and posts as 5c does, and the UI says "Credit eligibility not checked". |
| R14 | Catch-up can exceed the bill's open item | Confirmed (`m20261002_000128...sql:188-191`) | §8: refused at preview and issue with `withholding_exceeds_document` when the amount is greater than `gross_total`. |
| R15 | Moving RCM tax out of gross breaks inclusive pricing | Confirmed (`calc.rs:23-26`; `types.rs:511-512`) | §1: pack validation refuses `inclusive: true` on a `reverse_charge: true` template. §4: a line `tax_mode: INCLUSIVE` on a reverse-charge code is refused (`reverse_charge_inclusive`). |
| R16 | Debit-note ITC re-evaluates instead of mirroring; TDS reversal on a debit note has no row shape | Confirmed | §5: a debit-note line with `source_line_ref` (set by `create_correction_draft`, `corrections.rs:266`) copies the original line's frozen eligibility. Debit-note withholding reversal is deferred (Owner decision 22), so a debit note never changes withholding in this phase. |
| R17 | Property 10 contradicts S9's `withholding_section` | Confirmed | Property 10 is restated as a closed allow-list: the only `tax_inputs` key a draft tool can emit is `withholding.section`. |
| R18 | Property 6 is false for DENY | Confirmed (`act_gate.rs:1016-1029`; ADR-0011 amendment) | Property 6 is restated: no catalog change under any policy set, and a held approval exactly when the outcome is not DENY. |
| R19 | Migration count wrong | Confirmed | Corrected to eight, in S2, S4, S5, S6, S7, S8, S9 and S10. |
| R20 | Generic reverse commands can undo WITHHOLDING allocations | Confirmed (`payables/allocations.rs:583-624`, `receivables/allocations.rs:545-546`) | §8, §10: `payables::allocations::reverse` and `receivables::allocations::reverse` refuse `SettlementKind::Withholding` (`withholding_irreversible`), like VOID_ABSORB. `payments.allocation.reverse` delegates to them. The only undo is void, cancel-and-replace or payment reversal. Property 15 covers the generic path. |
| R21 | Monotonic `consumed_amount` is never released and is a mutable column on a financial row | Confirmed | §10: `payment_withholdings` is insert-only. Consumption is an insert-only `payment_withholding_events` table (`CONSUMED`, `RELEASED`, `REVERSED`). Bill void releases what the bill consumed. Requirement 9.2 now states the oldest-first rule. |
| R22 | `commercial.catalog.upsert` changes HSN and category without a history row | Confirmed (`catalog.rs:190-210`) | §2: upsert locks the item, compares, and appends the same history row when either field changes (origin from the grant accessor). Property 5 covers both writers. |
| R23 | Two posting choices corrupt the tax report | Confirmed | (a) as R3. (b) §5: non-creditable components keep their `tax` object with an added `itc_eligibility` key. The report's `paid` sum counts only components whose key is absent or `ELIGIBLE`, and a new additive `input_not_creditable` field carries the rest. |
| R24 | P10 safety argument broken by S9 | Confirmed | As R17. |
| R25 | Provenance has no grounded mechanism | Confirmed (`uow.rs:175-180`, `:243-245`, `:403`) | §2: new `uow::current_grant() -> Option<GrantView {operation, approval_id}>`. The classify input has no `origin`: it is `MODEL` exactly when a grant is present. The approver and `policy_decision_id` are read from the approval and its preview row (`workflow/preview.rs:46-72`) inside the transaction. |
| R26 | P6 false for DENY | Confirmed | As R18. |
| R27 | The scheme back-dating guard can be raced, and unstamped documents are not checked | Confirmed (`issue.rs:357-368`; locks only at `registrations.rs:766`, `:869`) | §7: `set_scheme` takes `FOR UPDATE` on the registration row, and India-registered issue takes `FOR SHARE` on it. The back-dating check also covers the entity's issued documents that have no registration stamp. Property 11 has a concurrent case. |
| R28 | Unevaluable blocking rule claims credit | Confirmed (ADR-0011 line 50) | §5: the outcome is `UNREVIEWED` and the component posts to cost. A person can claim it on the draft with a reasoned override. Owner decision 11 is changed. |
| R29 | Split properties; P24 late; P26 has no generator | Confirmed (no `fast-check` in `apps/web/package.json`) | Each property now has exactly one test in exactly one slice. P20 covers facts only, P27 covers e-invoice determinism, and e-way determinism is folded into P23. P24 is one test created in S2 whose case table later slices extend; P25 works the same way from S3. S14 adds `fast-check` `3.23.1` (the exact pin `packages/ui/package.json:58` uses) to `apps/web` devDependencies for P26. |
| R30 | `payment_withholdings` lacks a unique backstop; debit-note reversal has no storage | Confirmed | `UNIQUE (payment_id)` added. Debit-note reversal deferred (R16). |
| R31 | Combobox and checkbox primitives missing | Confirmed (`packages/ui/src/primitives` has six files; DESIGN.md:100) | HSN search reuses `EntityPicker` (cmdk plus a Radix popover, `entity-picker.tsx:1-3`). The catch-up confirmation is a `Dialog` with an explicit "Apply catch-up" action, so no checkbox is needed. |
| R32 | Composition liability rounding unspecified | Confirmed (`render.rs:27-28`) | §7: per category, `liability = round_dp(Σnet × rate / 100, 4, MidpointNearestEven)`, `SGST = round_dp(liability / 2, 4, ToZero)` and `CGST = liability − SGST`. All values have 4 places, so `format_money` renders them unchanged and the halves sum exactly. |

## Findings that shaped the design

- **The India pack has payable roles only.** `tax/packs/in-gst.json:9-13` declares `CGST_PAYABLE`, `SGST_PAYABLE` and `IGST_PAYABLE`, all `LIABILITY`. The bill posting debits each component to the code's own account (`posting.rs:215-233`). Precondition A4 (5c) adds input roles. This phase adds the reverse-charge payable pair and the eligibility branch.
- **Determination narrows only on known facts.** `rule_applies` (`provider.rs:89-124`) drops a template only when the fact is known (`(Some(want), Some(have)) => want == have, _ => true`, `provider.rs:117-121`). `ResolveContext` already carries `reverse_charge: Option<bool>` (`provider.rs:72`), and no caller supplies it today. Bundled India codes constrain only `supply` (`in-gst.json:19-92`) and have no `direction`. A new template therefore resolves uniquely only if every competing template is excluded by a fact that is always known. That is why the reverse-charge fact is computed for every line (§1) and `home_scheme` is passed on outward lines only.
- **5c treats purchases from unregistered and composition suppliers as outside scope** (`supplier_not_charging_gst`, 5c design "Provider"). This phase keeps that for composition suppliers and lifts it for unregistered suppliers only when reverse charge applies.
- **The calculator's identity is `net_total + tax_total == gross_total`, and inclusive pricing adds `extended_total − discount_total == gross_total`** (`calc.rs:23-26`). The AP/AR open item is materialized at `header.gross_total` (`payables/materialize.rs:192,208`; `receivables/materialize.rs:177,193`). Self-assessed tax must live outside `tax`/`gross` on exclusive lines only, and withholding must reduce what is owed through an allocation.
- **Journal lines carry only account, debit, credit, currency, dimension and `tax`, and a `tax` object must have a non-empty `code`** (`finance/posting/plan.rs:198-283`, `:252-266`). The tax report reads every `tax_snapshot` as a GST posting (`tax/service.rs:637-650`, `:690`). Withholding legs therefore carry no `tax` object, and non-creditable GST is marked inside its `tax` object.
- **Settlement kinds are closed by CHECK constraints** (`m20261002_000128_create_finance_ap_lifecycle_v2.sql:188`, `m20261002_000127_create_finance_ar_lifecycle_v2.sql:225`) and Rust enums (`payables/types.rs:192-223`, `receivables/types.rs:110-130`). A forward migration widened one before (`m20261003_000131_create_settlement_corrections.sql:118-130`). Generic reverse refuses only VOID_ABSORB (`payables/allocations.rs:611-613`, `receivables/allocations.rs:545-546`).
- **Void collapses only the AR side in-transaction** (`corrections.rs:126-136`). AP close is the separate `payables.open_item.close` (`payables/lifecycle.rs:459-560`). Cancel-and-replace calls `void_document` (`corrections.rs:406`), so one hook covers both.
- **A document command may commit several journal legs** with distinct deterministic identities (`posting.rs:298-343`, journal keys such as `"void-journal"`, `corrections.rs:106`).
- **Draft inputs have no `detail` field.** `DraftSpec` and `UpdateDraftSpec` (`documents/types.rs:520-565`) have none. `insert_draft_header` writes `detail` (`rows.rs:296-330`, `$20`). `update_draft_header` does not (`rows.rs:351-391`), and 5c adds it as `$14` for `place_of_supply`. Lines have their own `detail` column, written by `insert_line` (`rows.rs:641-690`, `$23`). Header `detail` is frozen at issue (`documents/migrations/tenant.sql:115`), and line rows and line tax rows are frozen once the parent leaves DRAFT (`tenant.sql:143-190`).
- **Container fixtures provision the full tenant template** (`tests-container/tests/finance_harness/fixtures.rs:158-170`, `provision_startup_pool_tenant`). New columns therefore exist in every fixture tenant with no extra step.
- **The extension config-row vocabulary is closed** (`m20261003_000144_create_finance_extensions.sql:90-92`; `finance/extensions/types.rs:171-199`). Withholding sections fit as `TAX_RATE` rows of a separate family with a meta-row `pack_type`.
- **The issued snapshot has no party address, GSTIN, place of supply or HSN** (`issue.rs:91-160`), and `legal_entity_profile` has no address (`m20261002_000114_create_finance_context_tables.sql:10-25`).
- **Units are insert-if-absent** (`catalog.rs:119-143`) but versioned (`units_of_measure.row_version`, `m20261002_000122_create_master_data_tables.sql:287-299`). No update path exists.
- **Item HSN and category have one writer today**, `commercial.catalog.upsert`, which overwrites them in place (`catalog.rs:190-210`). Its reach decision is `Always` (`reach/decisions.rs:72`).
- **The act grant is private to `uow`** (`static GRANT`, `uow.rs:243-245`, read at `:403`). `ActGrant` exposes `operation` and `approval_id` (`uow.rs:175-180`). The policy decision id lives on the approval's preview row (`workflow/preview.rs:46-72`).
- **The existing GST working papers name the concepts** (`tax/gst/review.rs:6-60`: `OutwardTreatment`, `ItcEligibility {Unreviewed, Eligible, Ineligible}`, `ItcConditions.not_blocked`). The frozen facts use exactly these values.
- **Payment intents require targets** (`settlements/intents.rs:67-68`), and release rebuilds `RecordSpec` from intent columns (`intents.rs:678-697`). `payments.payment.record` is a person command (`reach/decisions.rs:209`), and no web screen calls it today.
- **Deductee kind is derivable.** `validate.rs:203-213` checks the PAN's fourth character, and a TAN validator exists (`validate.rs:215-221`).
- **Tax configuration is person-only.** `tax.registration.*` and `tax.profile.save` are `Exclude` (`reach/decisions.rs:325-340`). `act_gate::excluded_reason` and `is_floor_operation` are code rules (`act_gate.rs:104-127`).

## 1. Pack model additions (`tax/pack.rs`, `tax/provider.rs`, `tax/store.rs`, `tax/rcm.rs` new)

- `ComponentTemplate` (`pack.rs:83-91`) gains `offset_account_role: Option<String>`, skip-serialized when absent, so existing descriptors and stored rows are unchanged.
- `AppliesWhen` (`pack.rs:37-59`) gains `home_scheme: Option<Vec<String>>` over `{regular, composition}`. `ResolveContext` and `RuleFacts` (`provider.rs:52-83`) gain `home_scheme`, and `rule_applies` gains one clause, the same shape as `party_treatment`. **Who supplies it:** determination (5c `determine::for_draft` and the issue re-check) sets `home_scheme` from `scheme_on` (§7) only for OUTPUT lines. On INPUT lines it stays `None` and removes nothing.
- **Reverse-charge fact.** Pack data adds `REPORTING_MAP` rows keyed `rcm-rule:<key>` with payload `{direction: OUTPUT|INPUT, item_category?: [..], sac_prefix?: [..], party_treatment?: [..], source_ref}`. There are two kinds of rule: section 9(3) notified supplies, where the recipient pays whoever supplies, and section 9(4) notified supplies from unregistered suppliers, with `party_treatment: [unregistered]`. The pure function `tax::rcm::reverse_charge(rules: Option<&[RcmRule]>, facts) -> Option<bool>` works as follows:
  - `None` when the pinned pack declares no `rcm-rule` rows (`rules` is `None`). Older versions keep today's behaviour.
  - `Some(true)` when any rule matches on known facts.
  - `Some(false)` when no rule can match given the known facts.
  - `None` when a rule could match but a fact it names is unknown (item category or party treatment unknown).

  A person's draft override `tax_inputs.reverse_charge {value, reason}` (§4a) takes precedence. Determination passes the result as `ResolveContext.reverse_charge`. When the result is `None`, the category is unknown or the version is old, and 5c already leaves an unknown-category line `UNRESOLVED` (5c P8).
- **5c `outside_scope` change** (`IndiaGstProvider`): INPUT with `party_treatment = unregistered` is outside scope only when `reverse_charge != Some(true)`. INPUT from `composition` stays outside scope (`supplier_not_charging_gst`).
- `validate_pack` (`pack.rs:219-339`) and `validate_applies_when` (`pack.rs:184-214`) check the following:
  - the offset role is declared;
  - an offset role appears only on `reverse_charge: true` templates;
  - every `reverse_charge: true` plus `direction: INPUT` template's components carry an offset role;
  - no `reverse_charge: true` template is `inclusive: true` (R15);
  - the `home_scheme` vocabulary is valid;
  - `rcm-rule` payloads are valid (closed keys and vocabularies, SAC prefixes of digits starting `99`).
- `materialize` (`pack.rs:363-414`) copies the offset role's account number into a new optional `TaxComponentSpec.offset_account_number` (`types.rs:47-56`, `serde(default, skip_serializing_if)`). Materialized `tax_codes.components` JSON keeps its shape for every existing code.
- `TaxCode::charge_basis()` is derived: `REVERSE_CHARGE` when any component has an offset account, else `SUPPLIER`. No column is added to `tax_codes`.
- ITC rules ride as `REPORTING_MAP` rows keyed `itc-rule:<key>` with payload `{when: {item_category?, hsn_prefix?, party_treatment?}, outcome: INELIGIBLE, blocked: bool, reason_code, source_ref}`. The pure function `itc::evaluate(rules, facts) -> ItcResult {outcome: ELIGIBLE|INELIGIBLE|UNREVIEWED, blocked, rule_key, reason, unevaluated[]}` is described in §5.
- Composition rates ride as `REPORTING_MAP` rows keyed `composition-rate:<category>` with `{rate, effective_from, effective_to}`.
- `store::export_manifest` and `assemble` (`store.rs:222`, `:362`) carry the new keys. P1 extends the existing round-trip proptest.
- **New bundled `in-gst` version** (next after 5c's `2026.2.0`; the base is `in-gst.json:3`), marked `approximate: true` (requirement 1.6):
  - roles `CGST_RCM_PAYABLE`, `SGST_RCM_PAYABLE` and `IGST_RCM_PAYABLE` (LIABILITY). The input roles come from 5c (A4).
  - every existing supplier-charged template (`GST*`, `IGST*`, `EXP0`) gains `reverse_charge: false`, and the outward-only constraint `home_scheme: [regular]`. `home_scheme` is only ever known on OUTPUT lines, so these templates still resolve on any bill.
  - RCM input templates `RCM5`, `RCM18`, `RCM-IGST5` and `RCM-IGST18` carry `reverse_charge: true`, `direction: INPUT`, `supply` intra or inter, `item_category` `["gst-5"]` or `["gst-18"]` matching the 5c slabs, and offset roles equal to the input roles. The rates are the slab rates (`in-gst.json:8` notes the 22 September 2025 slab change).
  - `RCM-OUT`: 0%, `reverse_charge: true`, `direction: OUTPUT`, `supply: domestic`.
  - `BOS0`: 0%, `reverse_charge: false`, `direction: OUTPUT`, `home_scheme: [composition]`, `supply: domestic`.
  - `rcm-rule` rows for the notified supplies the build-time source check confirms, each with a `source_ref`. ITC rules and composition rates are included too.

  Installed by `ensure_bundled_tx` (`store.rs:635`) with version succession. Registrations stay pinned (`registrations.rs::upgrade_tx`, `:834`).
- **Uniqueness argument** (Property 2b): for an India line in the depth version with known category and supply, the reverse-charge fact is known, and on OUTPUT the scheme is known. That leaves exactly one template:
  - supplier slab when the fact is false and the scheme is regular;
  - RCM slab when the fact is true on INPUT;
  - `RCM-OUT` when the fact is true on OUTPUT;
  - `BOS0` when the fact is false and the scheme is composition.

## 2. HSN/SAC classification

- **Dictionary** `tax/hsn/` (new): `dictionary.json` is bundled and versioned. It holds HSN chapters and four-digit headings and SAC codes, each with a description. It is loaded once into a `OnceLock`, process-wide and read-only. It is reference text, not tenant data. API: `validate_code(kind, code) -> Result<(), Reason>` and `search(query, limit)`.
- **Provenance accessor** (`finance/commands/uow.rs`): `pub fn current_grant() -> Option<GrantView { operation: String, approval_id: Uuid }>` reads the task-local `GRANT` (`uow.rs:243-245`) the same way `execute` does (`:403`). `classify::provenance(tx, grant)` loads the approval row's deciding person (`finance/workflow/approval`) and the preview row's `policy_decision_id` (`workflow/preview.rs:46-72`) inside the command's transaction. No grant means origin `PERSON`, with the approving person set to the caller.
- **Single history for both writers.** Shared helper `classification::record(tx, item_before, item_after, provenance, writer, command_id)` appends a history row whenever `hsn_sac` or `tax_category` changes:
  - `commercial.catalog.upsert` (`catalog.rs:147-210`) now reads the item `FOR UPDATE` before its `INSERT ... ON CONFLICT`. It runs the dictionary check (reasons `hsn_heading_unknown`, `sac_unknown`, `sac_on_goods`, `hsn_on_service`) after the existing shape check (`catalog.rs:160-180`), and calls the helper with `writer = 'UPSERT'`.
  - The new command `commercial.catalog.classify` calls it with `writer = 'CLASSIFY'`.
- **Command** `commercial.catalog.classify` is registered in `api/v2/suite/mod.rs` next to `link_stock` (`suite/mod.rs:211,317`), with an authority row beside `authority.rs:181`. Input: `{catalog_item_id, expected_version, hsn_sac, tax_category, confidence?, rationale?}`. There is no `origin` field. `confidence` and `rationale` are accepted only under a grant, and refused without one (`model_fields_without_grant`). The command validates 2.2 and 2.5: the tax category must appear in an `item_category` rule of the entity's pinned India pack, read with `store::load_pinned_tx` (`store.rs:606`). It updates `catalog_items` under `row_version` and appends the history row. Effect `CATALOG_CLASSIFICATION`.
- **Migration** `catalog_item_classifications`: `(classification_id PK, entity_id, catalog_item_id FK, seq, writer CHECK IN ('UPSERT','CLASSIFY'), prev_hsn_sac, prev_tax_category, hsn_sac, tax_category, origin CHECK IN ('PERSON','MODEL'), confidence NUMERIC(5,4) NULL CHECK 0..1, rationale VARCHAR(500), approved_by_kind, approved_by_id, approval_id UUID NULL, policy_decision_id UUID NULL, dictionary_version, command_id, created_at, UNIQUE (catalog_item_id, seq), UNIQUE (command_id, catalog_item_id), CHECK ((origin = 'MODEL') = (approval_id IS NOT NULL)))`, with an append-only trigger.
- **Reads** (`api/v2/tax.rs` READS, `tax.rs:25-37`): `tax/hsn-search?q=&kind=`, `tax/unclassified-items` and `tax/item-classifications?catalog_item_id=`.

## 3. AI-suggested classification (`finance/copilot/reach/tools/classify.rs`)

- `items.classify` is a `ReachTool` (`reach/tool.rs:106-177`):
  - `op = "commercial.catalog.classify"`, `review() = Review::Always`, `amount_bearing() = false`, `groups = ["items"]`;
  - `required_scope` overridden from the default `ledger:write` (`reach/tool.rs:139-141`) to the scope the v2 boundary checks for `commercial.catalog.*`, read from the boundary at build time;
  - `fact_keys = ["classification_confidence", "item_known"]`, `undo = Undo::Person("classify the item again")`.
- `normalise` uses a closed schema `{catalog_item_id, hsn_sac, tax_category, confidence, rationale}`. Confidence is decimal text in `[0,1]` with at most 4 places; floats are refused, as `draft.rs` refuses them. The tool reads `expected_version` itself in `facts`, and a model-supplied version is refused.
- `facts` reads the item (label, current codes, and `row_version` as the bound `Source`), the dictionary descriptions, and the rate the proposed category resolves to today through `registrations::resolve_tx` (`registrations.rs:993`). `observe` re-reads `catalog_items.row_version` inside the write, so a changed item makes the approval stale.
- `readable` headline: "Classify <item> as <code> <description>". It also shows before and after values, today's rate, the confidence and the rationale. No raw JSON is shown (requirement 3.3).
- The tool is registered in `reach/registry.rs:12-17`. `GRANTS` (`reach/grants.rs:18-29`) adds `items` to `agent.ar_specialist` and `agent.ap_specialist`.
- The read tool `search_hsn_sac` joins the tax read tools (`tax/profile/copilot.rs:22-28`, `tax:read`, `ToolEffect::ReadOnly`).
- Decision rows (`reach/decisions.rs`, sorted and binary-searched by `decision_for`, `reach/mod.rs:25-30`):
  - `commercial.catalog.classify`: `Offer`.
  - `tax.registration.save_details`, `tax.registration.set_scheme`, `tax.withholding.party_profile.save`, `commercial.uom.set_gst_uqc`: `Exclude` ("tax configuration is a person only").

  `catalog.txt` is regenerated.
- Gate behaviour (`act_gate.rs:1016-1029`): ALLOW is upgraded to REQUIRE_APPROVAL for a `Review::Always` tool, and DENY stays a refusal with no approval (P6).

## 4. Reverse charge (`documents/calc.rs`, `posting.rs`, `issue.rs`)

- `TaxComponentCalc` (`calc.rs:91-98`) gains `offset_account_number: Option<String>` and `charge_basis`. `CalculatedLine` (`calc.rs:102-120`) keeps `tax`/`gross` as the supplier-charged amounts and gains `self_assessed: Decimal`. `CalculatedDocument` (`calc.rs:148-159`) gains `self_assessed_total`. In `calculate` (`calc.rs:202`), a line whose code's `charge_basis()` is `REVERSE_CHARGE` computes through `compute_tax` exactly as today (always exclusive). The result moves into `self_assessed`, with `tax = 0` and `gross = net`, so `net_total + tax_total == gross_total` and the exclusive identity `extended − discount == net` both hold. For codes with no offset account every output field is unchanged (P7).
- Draft and issue refuse a line whose code is reverse-charge with `tax_mode: INCLUSIVE` (`reverse_charge_inclusive`). The pack forbids inclusive reverse-charge templates (§1).
- Issue (`issue.rs:357-369`): line tax rows carry `charge_basis` and `offset_account_number`.
- Posting (`posting.rs:215-253`): each `REVERSE_CHARGE` component posts two lines:
  - DR the offset account (the input account, or the line's own account per §5), with `tax` metadata direction `INPUT`;
  - CR the component's RCM payable account, with direction `OUTPUT`;
  - both carry `"charge_basis": "REVERSE_CHARGE"` and the code.

  The control line stays `calc.gross_total` (`posting.rs:179-190`). `load_journal_mirror` (`posting.rs:260-292`) mirrors every line with its `tax_snapshot`, so void needs no change (P8).
- Issue guard: a bill that mixes non-zero `SUPPLIER` codes with `REVERSE_CHARGE` codes is refused (`reverse_charge_mixed`).
- Outward `RCM-OUT` is a zero-rate supplier code. The reverse-charge flag lives in the GST document facts (§6).
- **Migration** `line_tax_charge_basis`: `commercial_line_taxes ADD charge_basis VARCHAR(16) NOT NULL DEFAULT 'SUPPLIER' CHECK IN ('SUPPLIER','REVERSE_CHARGE')` and `ADD offset_account_number VARCHAR(31) NULL`. The insert-only guard (`tenant.sql:168-190`) is untouched, and the defaults keep old rows valid.

### 4a. Draft tax inputs (plumbing, S4)

- `TaxInputsSpec` (`documents/types.rs`, `deny_unknown_fields`) has these optional keys: `reverse_charge {value: bool, reason}` (S4), `withholding {section | none_reason, catch_up_base?, certificate_number?}` (S9) and `collection {section}` (S11). Reasons must be at least 10 characters. Each key arrives in the slice that uses it; until then it is refused as unknown.
- `DraftSpec.tax_inputs: Option<TaxInputsSpec>` and `UpdateDraftSpec.tax_inputs: Option<Option<TaxInputsSpec>>` (`types.rs:520-565`) carry the inputs. `rows::insert_draft_header` (`rows.rs:296-330`) writes `{"tax_inputs": ...}` into `detail` (`$20`). `rows::update_draft_header` (`rows.rs:351-391`) gains the `detail` parameter. If 5c's `$14` exists, it is shared and merged key-wise with `jsonb_set`, so `place_of_supply` is preserved.
- `DraftLineSpec` (`types.rs:500-517`) gains `itc_override: Option<ItcOverrideSpec {outcome: ELIGIBLE|INELIGIBLE, reason}>` (S5), merged into the line's `detail` by `rows::insert_line` (`rows.rs:641-690`, `$23`).
- The decoders `specs::decode_draftspec_v`, `decode_updatedraftspec_v` and `decode_draftlinespec_v` (`api/v2/specs.rs:1510`, `:1588`, `:1658`) decode them as optional. `draft_payload` (`documents/service.rs:234-265`) adds them only when present, so existing payload digests are unchanged. `packages/api-client` types are updated.
- Header `detail` and line rows are frozen at issue (`tenant.sql:115`, `:143-170`), so issued inputs cannot change.

## 5. Input-credit eligibility (`tax/itc.rs` new, `posting.rs`)

- Runs at issue of a `BILL` or `DEBIT_NOTE` (payable side, `types.rs:69`), only when the registration's pinned pack declares at least one `itc-rule` row. Otherwise the columns stay NULL and posting is exactly 5c's, and the UI says "Credit eligibility not checked: upgrade the registration's tax pack". Steps for each input component:
  1. Scheme `COMPOSITION` on the accounting date: `INELIGIBLE`, reason `composition_taxpayer` (§7).
  2. Else, for a `DEBIT_NOTE` line whose `source_line_ref` names a line of the original bill (`corrections.rs:266`): copy that line's frozen eligibility for the same component.
  3. Else, `itc::evaluate` over the line's facts: the stamped `tax_category` and `hsn_sac` (A5), party `tax_treatment`, and charge basis. The outcome is:
     - `INELIGIBLE` (with `blocked` from the rule) when a rule matches on known facts;
     - `UNREVIEWED` when a rule could match but references an unknown fact, with the rules named in `unevaluated`;
     - `ELIGIBLE` otherwise.
  4. A person's line `itc_override` replaces the outcome and records `overridden = true` with the original rule key.
- Account choice in `build_issue_plan` (`posting.rs:143`): `ELIGIBLE` posts to the component's input account (A4). `INELIGIBLE` and `UNREVIEWED` post to the line's own account from `resolve_line_account_number` (`posting.rs:63-78`). The amount is unchanged and only the debit account moves, so totals and control are unaffected.
- The `tax` metadata (`posting.rs:103-126`) of every evaluated input component gains `"itc_eligibility"`. The tax report (`tax/service.rs:637-671`) changes in two ways:
  - `paid` sums only rows where the key is absent or `ELIGIBLE`;
  - a new additive `input_not_creditable` sum on `TaxReportRow` carries the others.

  Old journals have no key, so their figures are unchanged.
- **Migration** `line_tax_itc_eligibility`: `commercial_line_taxes ADD itc_eligibility VARCHAR(12) NULL CHECK IN ('ELIGIBLE','INELIGIBLE','UNREVIEWED')`, `itc_blocked BOOLEAN NULL`, `itc_rule_key VARCHAR(96) NULL`, `itc_reason VARCHAR(255) NULL`, `itc_unevaluated TEXT[] NULL`, `itc_overridden BOOLEAN NOT NULL DEFAULT FALSE` and `itc_override_reason VARCHAR(500) NULL`. Output rows leave them NULL.
- The draft tools never emit `itc_override` (P10 allow-list).
- The bill preview read returns per-line eligibility, so the person sees it before issuing.

## 6. GST document facts and seller details (`tax/gst_facts.rs` new)

- **Migration** `gst_document_facts` creates or changes four things:
  - `tax_registration_details (detail_id PK, registration_id FK, revision, legal_name, trade_name, address1, address2, place, pincode CHECK '^[1-9][0-9]{5}$', state_code CHECK two digits, phone NULL, email NULL, einvoice_applicable BOOLEAN DEFAULT FALSE, command_id UNIQUE, created_at, UNIQUE (registration_id, revision))`, append-only;
  - `units_of_measure ADD gst_uqc VARCHAR(8) NULL`. The closed UQC list is checked in Rust;
  - `commercial_document_gst_facts (header_id PK FK commercial_headers_v2, entity_id, registration_id, seller_detail_id, seller_gstin, supply_type CHECK IN ('B2B','B2C','SEZWP','SEZWOP','EXPWP','EXPWOP','DEXP'), place_of_supply CHECK two digits or '96', reverse_charge BOOLEAN, document_title CHECK IN ('TAX_INVOICE','BILL_OF_SUPPLY','CREDIT_NOTE','DEBIT_NOTE'), counterparty_gstin NULL, counterparty_treatment VARCHAR(16) NULL, counterparty_snapshot JSONB, line_facts JSONB NOT NULL, einvoice_applicable BOOLEAN, facts_version, command_id, created_at)`, insert-only. `line_facts` is `[{ordinal, is_service, hsn_sac, uqc}]` as of issue.
- **UQC mapping**: `UomInput` (`types.rs:832-838`) gains `gst_uqc`, used only when `ensure_uom` inserts (`catalog.rs:119-143`). The new command `commercial.uom.set_gst_uqc {uom_code, expected_version, gst_uqc | null}` updates an existing unit under `row_version` and is audited. Decision `Exclude`.
- Facts are written in the issue transaction when the document's line taxes carry an India GST registration (A2). Supply type comes from the party treatment (`parties.tax_treatment`, `m20261119_000159_party_commercial_fields.sql`) and the classified supply (`provider.rs:288-313`). For SEZ and export, "with payment" or "without payment" depends on whether IGST is non-zero, matching `OutwardTreatment` (`tax/gst/review.rs:8-20`). The title is `TAX_INVOICE`, `CREDIT_NOTE` or `DEBIT_NOTE` until §7 adds `BILL_OF_SUPPLY`. A bill from a composition or unregistered supplier records `counterparty_treatment`, so Phase 5e can report it.
- Command `tax.registration.save_details` (`can_configure`). Read `tax/document-facts?header_id=`.

## 7. Composition scheme (`tax/scheme.rs` new)

- **Migration** `tax_registration_schemes`: `(event_id PK, registration_id FK tenant_tax_registrations, seq, scheme CHECK IN ('REGULAR','COMPOSITION'), composition_category CHECK IN ('MANUFACTURER','TRADER','RESTAURANT','SERVICES') NULL, effective_from DATE, command_id UNIQUE, recorded_by_kind, recorded_by_id, created_at, UNIQUE (registration_id, seq))`, with an append-only trigger and `CHECK ((scheme='COMPOSITION') = (composition_category IS NOT NULL))`.
- `scheme_on(tx, registration_id, date)` returns the latest event with `effective_from <= date`, ordered by `(effective_from, seq)`. No event means `REGULAR`.
- Command `tax.registration.set_scheme` (`api/v2/tax.rs` OPS, gate `can_configure`, `tax.rs:39-41`; authority row beside `authority.rs:912-922`; effect `TAX_REGISTRATION`):
  - takes `SELECT ... FROM tenant_tax_registrations WHERE id = $1 FOR UPDATE`, the same lock as `registrations.rs:766` and `:869`;
  - refuses an `effective_from` on or before the latest accounting date of any issued document of the entity whose line taxes name the registration, or that carries no registration stamp (documents issued before A2) (`scheme_backdated`);
  - refuses `COMPOSITION` unless the pinned pack version declares `BOS0` and a `composition-rate:<category>` row covering the date (`scheme_requires_pack_upgrade`).
- Issue of a document with India-registered lines takes `FOR SHARE` on each registration row it names, before numbering. Issues do not block each other, and a concurrent `set_scheme` waits or is waited on. Either way the back-dating check sees every committed issue (P11).
- Determination: §1 passes `home_scheme` on OUTPUT lines. Issue guards (before numbering) refuse `composition_tax_charged` and `composition_inter_state` (requirement 6.2) for outward kinds. §5 forces input to `INELIGIBLE / composition_taxpayer`. The facts title is `BILL_OF_SUPPLY` for invoices under composition.
- Read `tax/composition-liability?registration_id=&quarter=YYYY-Qn`. For each category in force: `Σnet` is the issued invoice net minus credit-note net whose facts name the registration and whose accounting date falls in the quarter. Then `liability = round_dp(Σnet × rate / 100, 4, MidpointNearestEven)`, `SGST = round_dp(liability / 2, 4, ToZero)` and `CGST = liability − SGST`. It is a pure function over rows, and posting is Phase 5e.

## 8. Withholding pack type (`tax/withholding/` new)

- The meta row (`store.rs:43`, `tax-pack-meta`) gains `pack_type` (default `tax`, or `withholding`). `assemble` routes a withholding pack to `WithholdingDescriptor { pack_id, version, roles, sections: Vec<Section> }`. A `TAX_RATE` row's payload is a `Section` (`deny_unknown_fields`) with these fields: `section, name, direction (DEDUCT|COLLECT), events[], rates[{deductee_kind: INDIVIDUAL_HUF|OTHER|ANY, rate}], no_pan_rate, threshold_single, threshold_aggregate, base (TAXABLE_VALUE|DOCUMENT_TOTAL), rounding {increment, mode: HALF_UP|HALF_EVEN|UP}, account_role, effective_from, effective_to, source_ref`. Every rate, threshold and increment is decimal text.
- `PackCatalog` (`store.rs:439`) keeps tax and withholding descriptors apart, and `list_packs` shows the type. The GST resolver never sees a withholding pack.
- `registrations::enable_tx` (`registrations.rs:557`) branches on the type. A withholding pack runs `ensure_role_accounts_tx` (`registrations.rs:364`) and skips code materialization (`upsert_materialized_code`, `:476`). The registration number is validated as a TAN (`validate.rs:215-221`). `upgrade_tx` re-pins the version and provisions new roles only.
- Bundled `tax/packs/in-tds.json`: family `in-tds`, jurisdiction `IN`. Roles: `TDS_PAYABLE` and `TCS_PAYABLE` (LIABILITY), `TDS_RECEIVABLE` and `TCS_RECEIVABLE` (ASSET). Sections cover the common business cases under both Act numberings, split by effective date. Rates are checked against official sources at build time and carry `source_ref`s, and the pack is marked `approximate: true`.
- **Migration** `party_withholding_profiles`: `(profile_id PK, entity_id, party_id FK parties, revision, deductee_kind_override NULL CHECK IN ('INDIVIDUAL_HUF','OTHER'), default_section VARCHAR(31) NULL, certificates JSONB NOT NULL DEFAULT '[]', command_id UNIQUE, recorded_by_kind, recorded_by_id, created_at, UNIQUE (party_id, revision))`, with an append-only trigger. Certificate entries are validated in Rust.
- Command `tax.withholding.party_profile.save` (`party:write` plus `tax:write`, expected revision, idempotent).
- `withholding::determine(desc, party_facts, profile, event, base, date, ytd) -> Determination {section, rate, rate_source (CERTIFICATE|NO_PAN|DEDUCTEE_KIND), base, amount, below_threshold, catch_up_suggestion?}` is pure. Deductee kind is the profile override if set, else derived from a valid PAN's fourth character (`P` or `H` gives `INDIVIDUAL_HUF`, anything else `OTHER`). With no valid PAN, the kind is unknown and the section's `no_pan_rate` applies. Rounding uses the section's increment and mode on `Decimal` only.
- Reads: `tax/withholding-sections?date=`, `tax/withholding-party?party_id=` and `tax/withholding-ytd?party_id=&section=&fy=`. The YTD read sums the frozen document rows, including zero rows (§9), and payment rows net of `REVERSED` events (§10). It also lists the party's issued bills in that FY with no withholding row as "not assessed", from `commercial_headers_v2` (kind, party, status, accounting date, `net_total`).

## 9. TDS on bills (`issue.rs`, `payables/withholding.rs` new)

- Draft input `tax_inputs.withholding` (§4a). When the party profile has a `default_section`, the draft UI pre-fills it. Preview returns the `Determination`, the catch-up suggestion and the not-assessed list.
- **Migration** `document_withholdings` does two things:
  - creates `commercial_document_withholdings (withholding_id PK, entity_id, header_id UNIQUE, registration_id, pack_id, pack_version, section, direction CHECK IN ('DEDUCT','COLLECT'), deductee_kind, pan_status, certificate_number NULL, rate VARCHAR(31), base NUMERIC(28,4) CHECK >= 0, catch_up_base NUMERIC(28,4) NOT NULL DEFAULT 0, advance_offset NUMERIC(28,4) NOT NULL DEFAULT 0, amount NUMERIC(28,4) CHECK >= 0, below_threshold BOOLEAN NOT NULL, account_number, journal_id NULL, settlement_id NULL, command_id, created_at, CHECK ((amount = 0) = (journal_id IS NULL)), CHECK ((amount = 0) = (settlement_id IS NULL) OR direction = 'COLLECT'))`, with an insert-only trigger;
  - widens AP: drop and re-add the `ap_settlement_sources.kind` CHECK as `('PAYMENT','DEBIT_NOTE','WRITE_OFF','VOID_ABSORB','WITHHOLDING')` (precedent `000131`). `payables::types::SettlementKind` gains `Withholding`.
- Issue, after step 13 (`issue.rs:572-591`), for a bill naming a section:
  1. Determine, then refuse `withholding_exceeds_document` when `amount > gross_total` (R14).
  2. Insert the withholding row, whatever the amount.
  3. When `amount > 0`, `commit_journal` (`posting.rs:298`) with `journal_key = "withholding"`: DR AP control (`control_account_number`, `posting.rs:82-93`), CR the section account. The leg has **no `tax` object** (R3), and its description is "TDS <section> on <document number>".
  4. When `amount > 0`, insert a `WITHHOLDING` `ap_settlement_sources` row (`declared_total = amount`, `journal_id` = the leg) and apply it to the bill's open item through `payables::withholding::apply` (lane lock order: settlement, then item).

  Every id derives with `effect_identity` from the issue command id (P16).
- **Generic reverse refuses it**: `payables::allocations::reverse` (`allocations.rs:583-624`) adds `if settlement.kind == SettlementKind::Withholding { forbidden("withholding_irreversible") }` beside the VOID_ABSORB refusal (`:611-613`).
- **Void and cancel-and-replace.** `void_document` (`corrections.rs:29-145`) gains, for payable kinds, `payables::withholding::on_document_voided(tx, ctx, inv, &header)` before `Ok`. The hook does three things:
  1. loads the bill's withholding row and, when `amount > 0`, mirrors its journal with `load_journal_mirror` under `journal_key = "void-withholding"`;
  2. appends a REVERSAL allocation event for the WITHHOLDING allocation and marks that settlement `REVERSED`, through an internal function that bypasses the generic refusal;
  3. appends `RELEASED` events for any advance consumption (§10).

  The open item's residual is back to gross, and the existing `payables.open_item.close` absorbs it through VOID_ABSORB as for every voided bill today. `cancel_replace` calls `void_document` (`corrections.rs:406`), so it is covered.
- A debit note never changes withholding in this phase (Owner decision 22).
- `ap.draft_bill` (`reach/tools/draft.rs`) gains optional `withholding_section`, validated against active sections at staging. The tool emits `tax_inputs: {withholding: {section}}` and nothing else (requirement 8.7, P10).

## 10. Withholding on payments and receipts (`settlements/payments.rs`, `settlements/withholding.rs` new)

- `RecordSpec` (`settlements/types.rs:349-365`) gains `withholding: Option<WithholdingInput {section, withheld_amount?, certificate_ref?}>`. For `payments.payment.record` with no targets, the amount is determined (8.2) on the gross advance; with targets, withholding is refused (`withholding_on_bill_payment`, because the bill withheld at issue). For `payments.receipt.record`, the customer's withheld amount is supplied and validated (9.4).
- Vendor advance journal (inside `record`, `payments.rs:407`): DR vendor advance (cash plus withheld), CR funding (cash), CR TDS payable (withheld). No `tax` object is written, and the AP settlement declares cash plus withheld.
- Customer receipt journal: DR funding (cash), DR TDS receivable (withheld), CR control (cash plus withheld). The AR side gets a `WITHHOLDING` settlement source for the withheld part, allocated to the same targets. `receivables::allocations::reverse` refuses it (`withholding_irreversible`, beside `allocations.rs:545-546`).
- **Migration** `payment_withholdings` creates two tables and widens AR:
  - `payment_withholdings (payment_withholding_id PK, entity_id, payment_id UNIQUE, party_id, direction CHECK IN ('DEDUCT','DEDUCTED_BY_CUSTOMER'), section, rate NULL, base NUMERIC(28,4), amount NUMERIC(28,4) CHECK > 0, account_number, certificate_ref NULL, command_id, created_at)`, insert-only;
  - `payment_withholding_events (event_id PK, entity_id, payment_withholding_id FK, seq, kind CHECK IN ('CONSUMED','RELEASED','REVERSED'), amount NUMERIC(28,4) CHECK > 0, document_withholding_id NULL, releases_event_id NULL, command_id, created_at, UNIQUE (payment_withholding_id, seq), UNIQUE (command_id, payment_withholding_id, kind))`, insert-only;
  - the AR widening of `ar_settlement_sources.kind` to add `'WITHHOLDING'`. `receivables::types::SettlementKind` gains `Withholding`.
- **Advance offset** (9.2): bill determination takes the party's same-section `DEDUCT` advance withholdings oldest first, each locked `FOR UPDATE` (a row lock only; the row is never updated). It consumes `min(available, remaining bill amount)`, where `available = amount − Σ CONSUMED + Σ RELEASED`. It writes `CONSUMED` events naming the bill's withholding row, and `advance_offset` records the total. Void releases them (§9).
- **Payment reversal and correction**: `reverse_payment_core` (`settlements/corrections/engine.rs`, used by `reverse_payment`, `:1072`) refuses `advance_withholding_consumed` while `Σ CONSUMED − Σ RELEASED > 0`. Otherwise it appends `REVERSED` and, for a receipt, reverses the AR WITHHOLDING allocation through the internal function. The payment journal mirror already carries the withholding line. `correct_payment` (`engine.rs:1134-1188`) gains `corrected_withholding: Option<Option<WithholdingInput>>`: absent carries the original's input forward, and `Some(None)` drops it.

## 11. TCS on invoices

- Invoice draft `tax_inputs.collection {section}` (§4a). The determination uses direction `COLLECT` on the section's base.
- Issue writes the `commercial_document_withholdings` row (`direction = COLLECT`, any amount), commits a `collection` leg (DR AR control, CR TCS payable, **no `tax` object**) when the amount is positive, and passes the collected amount to `receivables::materialize` and to `rows::insert_schedule` (`issue.rs:517-530`). Their open item and schedule become `gross_total + collected` (P19). `header.gross_total` is unchanged. Void mirrors the leg through the same hook pattern on the receivable side, next to `receivables::on_document_voided` (`corrections.rs:126-136`).

## 12. E-invoice export (`tax/export/` new)

- `json_writer.rs` is a small canonical writer over an enum `J { Str, Num(DecimalLiteral), Int, Bool, Arr, Obj }`. `Num` holds a validated decimal string, and the writer never constructs `serde_json::Number` from `f64`. `serde_json`'s `arbitrary_precision` feature is not enabled.
- `einvoice.rs`: `build(facts, snapshot, line_taxes) -> Result<Payload, Vec<Issue>>` maps to the NIC INV-01 schema version named by a constant. HSN, UQC and service flag come from `facts.line_facts`, not from current records. The schema version is checked at build time, and a golden fixture pins it. Payload blocks:
  - `Version` and `TranDtls` (`TaxSch`, `SupTyp`, `RegRev`, `IgstOnIntra`);
  - `DocDtls` (`Typ` INV/CRN/DBN, `No`, `Dt` dd/mm/yyyy);
  - `SellerDtls` and `BuyerDtls` (with `Pos`);
  - `ItemList`: `SlNo`, `PrdDesc`, `IsServc`, `HsnCd`, `Qty`, `Unit`, `UnitPrice`, `TotAmt`, `Discount`, `AssAmt`, `GstRt`, `IgstAmt`, `CgstAmt`, `SgstAmt`, cess fields zero, `OthChrg`, `TotItemVal`;
  - `ValDtls`: `AssVal`, `CgstVal`, `SgstVal`, `IgstVal`, `CesVal`, `Discount`, `OthChrg`, `RndOffAmt`, `TotInvVal`.

  Collected TCS goes to `OthChrg`. Amounts round half-up to 2 places per line, and `RndOffAmt = round2(ledger gross + collected) − Σ`. The build refuses unless `|RndOffAmt| < 1` (P21).
- Read `tax/einvoice?header_id=` returns `{schema_version, digest, payload}` or `{issues[]}`. `POST reads/tax/einvoice-batch` takes up to 100 header ids. Both run in the read-only transaction and write nothing.

## 13. E-way bill export (`tax/export/ewaybill.rs`)

- `POST reads/tax/ewaybill` takes `{header_ids[], transport{mode, distance_km, transporter_id?, transporter_name?, doc_no?, doc_date?, vehicle_no?, vehicle_type?}}` and builds the bulk-generation JSON from the frozen facts, `line_facts` and seller details. Goods lines only. The wrapper and version are constants checked at build time and pinned by a golden fixture. The threshold flag comes from pack data (`ewb-threshold` `REPORTING_MAP` row).

## 14. Web (`apps/web/src`) and mobile

All new UI uses `@finops/ui/primitives` (`packages/ui/src/primitives/{button,dialog,entity-picker,feedback,field,select}.tsx`), token classes only (the ADR-0012 item 6 check returns nothing), Lucide icons, sentence case, tabular numerals for money and rates, and status as text plus icon. No new primitive is hand-rolled. Searchable choice uses `EntityPicker` (cmdk plus a Radix popover). Confirmations use `Dialog` with an explicit action button, so no checkbox is needed. India-only rendering goes through one pure predicate, `indiaControlsVisible(registrationsQuery)` (`features/tax/tax-model.ts`, next to `taxTabs`, `:222`), which is false while loading.

- **Items** (`features/items/ItemsPage.tsx`, `ItemDialog.tsx:217-226`): the HSN/SAC field becomes an `EntityPicker` over `tax/hsn-search` (label: code, detail: description). Adds an "Unclassified" filter and a history list ("Suggested by Copilot, approved by <name>", "Changed by <name>"). Empty state: one sentence and one action ("Classify an item"). Units list: a UQC `Select` that saves through `commercial.uom.set_gst_uqc`.
- **Bill entry and review** (`features/money-out/BillNewPage.tsx`, `BillReviewPage.tsx`):
  - reverse-charge label, self-assessed amount, and a "Supplier charged reverse charge" override with reason (S4);
  - per-line eligibility text ("Eligible credit", "Not creditable: 17(5) motor vehicles", "Not reviewed: posted to cost") with an override dialog that requires a reason (S5);
  - a Tax section with the withholding section `Select`, computed rate, base, amount and net payable, a threshold notice, and a catch-up `Dialog` that lists the earlier documents and has an "Apply catch-up" action (S9).
- **Record vendor advance** (`features/money-out/VendorAdvancePage.tsx`, new, S10): party, amount, funding account, date, and an optional section with the computed withholding. Submits `payments.payment.record` with no targets.
- **Invoice entry and detail** (`features/money-in/InvoiceNewPage.tsx`, `InvoiceDetailPage.tsx`): a TCS section, the "Bill of supply" title under composition, and "Download e-invoice JSON" and "Download e-way bill JSON" as secondary actions. The e-way action opens a transport `Dialog`. When an export refuses, the issues are listed in words.
- **Receipts** (`features/money-in/ReceiptPage.tsx`): "Customer deducted TDS" amount and section. **Payments** (`features/payments/PreparePage.tsx`): shows the net outstanding after withholding, with no new input.
- **Taxes** (`features/tax/TaxRegistrations.tsx`, `TaxPage.tsx`): withholding registrations (TAN) in the same list with their type; scheme history and a "Change scheme" dialog; seller details form; e-invoice declaration; composition liability for a quarter; the approximate-rates note; and the "upgrade to check credit" note.
- **Party record** (`features/contacts`): a withholding profile section (deductee kind with its source, default section, certificates).
- **Mobile** (`apps/mobile/src/screens/money-out/BillReviewScreen.tsx`, `screens/money/InvoiceDetailScreen.tsx`, `ReceiptScreen.tsx`): read-only rows using `packages/ui-native`.

## Correctness properties

Each property maps to exactly one property-based test, in exactly one slice, with at least 100 generated cases and no deadline. The test's doc comment cites "Property N … Validates: Requirements X.Y". P24 and P25 are each one test whose case table later slices extend; the test itself is not duplicated.

- **Property 1: Pack round trip with depth fields.** For every valid descriptor with offset roles, `home_scheme`, RCM rules, ITC rules, composition rates and withholding sections, export then assemble yields an equal descriptor. Validates: Requirements 1.2, 1.3, 1.4, 7.1.
- **Property 2: Scheme and reverse-charge facts narrow to one.** (a) For any context and templates, adding a known `home_scheme` or `reverse_charge` never adds a resolved template, and an unknown one removes none. (b) For the bundled depth India version and any known category, supply and direction, with the reverse-charge fact from `rcm::reverse_charge` and `home_scheme` known on OUTPUT only, exactly one template resolves. On INPUT, the supplier slab resolves under either scheme. Validates: Requirements 1.3, 4.7, 6.2.
- **Property 3: Pinned registrations survive a new India version.** Installing the new version leaves pinned registrations, their codes and issued documents unchanged and reports `update available`. Validates: Requirements 1.5.
- **Property 4: HSN/SAC validation.** A code is accepted iff it has 4, 6 or 8 digits, its heading or SAC code is in the dictionary, and its kind matches the item. Normalisation is idempotent. Validates: Requirements 2.2.
- **Property 5: Classification history covers both writers.** After any interleaving of `catalog.upsert` and `catalog.classify` calls, the item's codes equal the last history row's new values. There is one history row per change and none for an upsert that leaves both fields unchanged. Rows are never updated or deleted, and a stale version changes nothing. Validates: Requirements 2.4, 2.7, 2.8.
- **Property 6: AI classification never runs on its own.** For every policy set, an `items.classify` call changes no catalog row by itself. A held approval exists iff the policy outcome is not DENY (a DENY leaves a refusal and no approval). Only a person's approval executes it, and the history row then records origin `MODEL`, that person, the approval id and the policy decision id. A direct caller cannot produce origin `MODEL`. Validates: Requirements 3.3, 3.4, 14.3.
- **Property 7: Reverse charge keeps the calculator identities and is invisible otherwise.** For any exclusive line set, `net_total + tax_total == gross_total` and `extended − discount == net` hold exactly, and `self_assessed_total` equals the engine tax of the reverse-charge lines. An inclusive reverse-charge line is refused. For line sets with no reverse-charge code, every output equals the baseline calculator's. Validates: Requirements 4.1, 4.6, 4.8.
- **Property 8: Reverse-charge posting balances.** For any issued reverse-charge bill, the journal balances, the control equals the supplier gross, each self-assessed debit equals its RCM payable credit, and the void mirror nets every account to zero. Validates: Requirements 4.2, 4.5.
- **Property 9: Unknown facts never grant credit.** For any rules and facts: a rule that could match but references an unknown fact gives `UNREVIEWED`, and such a component posts to the line's account. Learning a fact never turns `INELIGIBLE` into `ELIGIBLE` without an override. The tax report's `paid` never includes a non-`ELIGIBLE` component. Validates: Requirements 5.1, 5.2, 5.3, 5.7.
- **Property 10: Overrides are a person's, with a reason.** A draft override without a reason of at least 10 characters is refused. Every issued override is frozen with its reason and the overridden rule. For any model output, the normalised payload of every draft tool contains at most the `tax_inputs` key `withholding.section`, and never `itc_override`, `reverse_charge`, `catch_up_base`, `certificate_number` or `collection`. Validates: Requirements 4.7, 5.4, 5.5, 8.7.
- **Property 11: Composition holds on every date.** For any scheme history and document date under composition, no issued outward document carries non-zero GST, inter-state outward issue is refused, and every input component is `INELIGIBLE`. An event dated on or before an issued document (stamped or not) is refused, including when `set_scheme` and an issue run concurrently. Validates: Requirements 6.1, 6.2, 6.3.
- **Property 12: Composition liability is exact and order-free.** The liability equals `round_dp(Σnet × rate / 100, 4, MidpointNearestEven)`, the CGST and SGST halves sum to it exactly, `format_money` of each value equals its exact value, and permuting the documents changes nothing. Validates: Requirements 6.5.
- **Property 13: Withholding registrations create no tax codes.** Enabling or upgrading a withholding pack creates role accounts only, and no `tax_codes` row exists for any section. Validates: Requirements 7.3, 7.4.
- **Property 14: Withholding determination is deterministic.** Rate precedence is certificate (valid and within limit), then no-PAN, then deductee kind. The amount equals the base times the rate, rounded per the section. Below both thresholds the amount is zero. A threshold crossing yields a suggestion, never a deduction, until confirmed. Validates: Requirements 7.2, 8.2, 8.3.
- **Property 15: Bill withholding keeps subledger and ledger equal.** For any sequence of issue, generic reverse attempts, void or cancel-and-replace, and close on a bill with withholding:
  - after issue, outstanding equals gross minus withheld, and the document's AP control balance equals that outstanding;
  - every generic `payables.allocation.reverse` or `payments.allocation.reverse` of the WITHHOLDING allocation is refused and changes nothing;
  - after void, the document's AP control and section payable each net to zero, and the open item's residual equals gross;
  - after the existing close, the residual is zero.

  Validates: Requirements 8.4, 8.5, 8.8.
- **Property 16: Replay withholds once.** Replaying an issue or a payment with the same idempotency key creates no second withholding row, event, journal leg or allocation. Validates: Requirements 8.6.
- **Property 17: Customer TDS on receipts balances.** For any receipt with a withheld amount, cash plus withheld equals the allocated total, and TDS receivable is debited exactly the withheld amount. An amount above the outstanding minus cash is refused before any write. Generic reverse of the AR WITHHOLDING allocation is refused. Validates: Requirements 9.3, 9.4, 9.6.
- **Property 18: No base is withheld twice.** For any sequence of advances with withholding, bills, bill voids and payment reversals for one party and section, the following hold at every step:
  - for each advance, `Σ CONSUMED − Σ RELEASED` is between 0 and its amount;
  - a reversed advance has no live consumption;
  - total live withholding never exceeds the rate times the total live base.

  Validates: Requirements 9.1, 9.2, 9.5.
- **Property 19: TCS raises what the customer owes, exactly.** For any invoice with collection, the open item and schedule equal gross plus collected, the collection leg balances and carries no `tax` object, and the header gross equals the calculator gross. Validates: Requirements 10.1, 10.2.
- **Property 20: GST facts are frozen.** A facts row is written once per India-registered issued document, and any update or delete is refused. Its `line_facts` equal the line's HSN, UQC and service flag at issue. Validates: Requirements 11.2, 11.3.
- **Property 21: E-invoice numbers are exact and sums hold.** Every numeric literal parses as a decimal equal to its source rounded half-up to the schema precision. Item values sum to the value block, and `TotInvVal` reconciles with a round-off below one rupee. Validates: Requirements 12.2.
- **Property 22: Incomplete documents export nothing.** For any document missing a mandatory field, the export returns at least one issue naming it and no payload. Validates: Requirements 12.3.
- **Property 23: E-way bill includes goods only, totals exactly and is deterministic.** Every exported item has an HSN outside chapter 99, the totals equal the exact sum of the goods lines, a services-only document is refused, and exporting twice (before and after editing the party, items and units) yields identical bytes. Validates: Requirements 13.2, 13.4.
- **Property 24: Tenant isolation.** No read, export or command of this phase returns or changes another tenant's documents, parties, items, units, schemes, profiles or withholding rows. Created in S2, and each later slice adds its reads and commands to the case table. Validates: Requirements 14.4.
- **Property 25: Reach coverage and governance.** Every command in `PHASE_5D_COMMANDS` has exactly one decision row. The tax configuration commands and `commercial.uom.set_gst_uqc` are `Exclude`. `commercial.catalog.classify` is reachable only through `items.classify`. No new path reaches a write without `submit_command`. Created in S3 and extended per slice. Validates: Requirements 3.5, 14.1, 14.2, 14.3.
- **Property 28: The customer is asked for what is due.** For any invoice, with or without a collection, the total shown in the document, its email and the payment request equals the open item to two decimals, and the statement closes on what is owed. Validates: Requirement 10.4.
- **Property 26: India-only surfaces.** For any generated registrations state (none, loading, error, non-India only, India active, India inactive), `indiaControlsVisible` is true iff an India registration is active and the query has settled. Tested with `fast-check` in `apps/web`. Validates: Requirements 15.2.
- **Property 27: E-invoice export is deterministic.** Exporting the same document twice, before and after editing its party, items and units, yields identical bytes and the same SHA-256 digest. Validates: Requirements 12.4.

## Slice plan

Each slice is its own branch off `main`, small enough to review alone, and merged in order. Every slice that adds a migration adds it as a NEW file numbered at build time (next free after `main`) and registers it in `migrations/tenant_template/src/lib.rs`. Container fixtures need nothing extra, because `pool_tenant` provisions the full template (`fixtures.rs:158-170`). Every new table goes on the `schema_diff.rs` extra-table list (`schema_diff.rs:134-148`, `:312`). DB cases go in `apps/core/tests/india_tax_depth_db.rs` (private Postgres, the `party_item_data_db.rs` pattern), and the same cases go in `tests-container/tests/india_tax_depth.rs` (testcontainers). The local gate runs before push. UI follows `/Users/jai/.agents/DESIGN.md` and `/Users/jai/.agents/skills/frontend-design-spec/SKILL.md`, with screenshots at 375px and 1280px in light and dark.

| Slice | Scope | Main files | Migration | Properties |
|---|---|---|---|---|
| **S1** Pack depth data | Offset roles, `home_scheme`, RCM rules and `rcm::reverse_charge`, ITC rules, composition rates; `outside_scope` change; new bundled `in-gst` version; store round trip; precondition check A1 to A5 | `tax/pack.rs`, `tax/provider.rs`, `tax/store.rs`, `tax/types.rs`, `tax/rcm.rs`, `tax/itc.rs` (evaluate only), `tax/packs/in-gst.json` | none | P1, P2, P3 |
| **S2** HSN/SAC dictionary, classify command, upsert history | Dictionary, grant accessor, shared history helper in upsert and classify, reads; Items picker, filter, history | `tax/hsn/`, `finance/commands/uow.rs`, `master_data/{catalog,classification}.rs`, `api/v2/suite/mod.rs`, `api/v2/tax.rs`, `authority.rs`, `features/items/` | `catalog_item_classifications` | P4, P5, P24 (created) |
| **S3** AI classification | `items.classify`, `search_hsn_sac`, grants, decision rows, catalog, eval cases | `reach/tools/classify.rs`, `reach/{registry,grants,decisions}.rs`, `reach/catalog.txt`, `tax/profile/copilot.rs`, `tests-container/tests/copilot_evals.rs` | none | P6, P25 (created) |
| **S4** Reverse charge and draft tax inputs | Calculator bucket, inclusive refusal, line tax columns, posting pair, mixed guard, determination passes the reverse-charge fact; `tax_inputs` plumbing with `reverse_charge` override; bill UI | `documents/{calc,issue,posting,rows,types,drafts,service,determine}.rs`, `api/v2/specs.rs`, `packages/api-client`, `features/money-out/` | `line_tax_charge_basis` | P7, P8 |
| **S5** ITC eligibility | Evaluation at issue, debit-note mirroring, account branch, report `paid` filter, line override; bill review UI | `tax/itc.rs`, `tax/service.rs`, `documents/{issue,posting,drafts,rows,types}.rs`, `api/v2/specs.rs`, `features/money-out/` | `line_tax_itc_eligibility` | P9, P10 |
| **S6** GST facts, seller details, UQC | Seller details command, `set_gst_uqc`, frozen facts and `line_facts` at issue, facts read; Taxes and units UI | `tax/gst_facts.rs`, `documents/issue.rs`, `master_data/catalog.rs`, `api/v2/tax.rs`, `features/tax/`, `features/items/` | `gst_document_facts` | P20 |
| **S7** Composition scheme | Scheme events, locked `set_scheme`, issue `FOR SHARE`, `home_scheme` on outward lines, guards, forced ineligible, bill-of-supply title, liability read; Taxes UI | `tax/scheme.rs`, `api/v2/tax.rs`, `documents/{issue,determine}.rs`, `tax/gst_facts.rs`, `features/tax/`, `features/money-in/` | `tax_registration_schemes` | P11, P12 |
| **S8** Withholding pack type | Descriptor, `in-tds` seed, enable branch, party profile command and reads; Taxes and party UI | `tax/withholding/`, `tax/store.rs`, `tax/registrations.rs`, `tax/packs/in-tds.json`, `features/tax/`, `features/contacts/` | `party_withholding_profiles` | P13, P14 |
| **S9** TDS on bills | `tax_inputs.withholding`, preview, frozen rows incl. zero, leg without `tax`, AP `WITHHOLDING` settlement, generic-reverse refusal, void hook, draft tool key; bill UI | `documents/{issue,corrections,drafts,types}.rs`, `api/v2/specs.rs`, `payables/{withholding,allocations,types}.rs`, `reach/tools/draft.rs`, `features/money-out/` | `document_withholdings` | P15, P16 |
| **S10** Withholding on payments and receipts | Vendor advance TDS, customer TDS receivable, AR `WITHHOLDING` and its refusal, consumption events, reversal and correction; receipt UI, vendor advance page | `settlements/{payments,types,withholding}.rs`, `settlements/corrections/engine.rs`, `receivables/{allocations,types}.rs`, `features/money-in/ReceiptPage.tsx`, `features/money-out/VendorAdvancePage.tsx` | `payment_withholdings` | P17, P18 |
| **S11** TCS on invoices | `tax_inputs.collection`, leg, open item and schedule, void mirror; invoice UI | `documents/{issue,corrections,types}.rs`, `receivables/materialize.rs`, `features/money-in/` | none (S9 table) | P19 |
| **S12** E-invoice export | JSON writer, INV-01 builder, validation, single and batch reads; download actions | `tax/export/{json_writer,einvoice}.rs`, `api/v2/tax.rs`, `features/money-in/InvoiceDetailPage.tsx` | none | P21, P22, P27 |
| **S13** E-way bill export | Builder, transport input, threshold flag; dialog | `tax/export/ewaybill.rs`, `api/v2/tax.rs`, `features/money-in/`, `features/money-out/` | none | P23 |
| **S14** Surfaces and gate | `indiaControlsVisible` across every control, `fast-check` devDependency, mobile read-only rows, roadmap progress, end-to-end scenario, full verification | `features/tax/tax-model.ts`, `apps/web/package.json`, `apps/mobile/src/screens/{money,money-out}/`, `docs/roadmap/2026-11-ai-run-suite.md` | none | P26 |

Dependencies:
- S1 before S4, S5 and S7;
- S2 before S3;
- S4 before S5 and S6 (the reverse-charge flag and the `tax_inputs` plumbing);
- S5 and S6 before S7 (forced ineligibility and the bill-of-supply title);
- S8 before S9, S10 and S11;
- S9 before S10 (consumption names document withholding rows) and S11 (shared table);
- S6 before S12 and S13.

The order S1 to S14 satisfies all of them.

## Testing

- Pure unit tests and proptests live in the owning modules: `tax::pack`, `tax::provider`, `tax::rcm`, `tax::store`, `tax::itc`, `tax::scheme`, `tax::withholding`, `tax::hsn`, `tax::export`, `documents::calc` and `reach::tools`.
- DB tests per slice run against a real Postgres: `tests/india_tax_depth_db.rs` locally with `LEDGERMIND_TEST_PG_HOST`, and `tests-container/tests/india_tax_depth.rs` in the counted container suite with the fail-closed probe. P11's concurrent case uses the harness barriers (`tests-container/tests/finance_harness/barriers.rs`).
- Regression: golden parity, `schema_diff.rs`, `finance_documents.rs`, `finance_payables.rs`, `finance_receivables.rs`, `finance_settlements.rs`, `tax_runtime_packs.rs`, `party_item_data.rs`, `api_v2_surface`, `reach_coverage` and `copilot_evals.rs`.
- Golden export fixtures, one per supply type and direction, live under `apps/core/tests/golden/india_exports/`.
- Web: component tests for every state of each new section, P26 with `fast-check`, and screenshots.
- End-to-end (S14) against a local stack:
  - intra-state and inter-state invoices with no code chosen;
  - an RCM bill from an unregistered supplier;
  - a bill with blocked credit and one not reviewed;
  - a bill with TDS, then voided;
  - a vendor advance with TDS, then a bill offsetting it;
  - a customer receipt with TDS;
  - e-invoice and e-way bill downloads.

## Rejected alternatives

- **A new extension config-row kind for withholding.** It needs a CHECK change and a manifest-parser change for no gain.
- **Withholding as negative tax components.** It breaks the calculator identity, makes sections selectable as line codes, and needs a `tax.code`, so the GST report would count it.
- **Reducing the bill's gross by the withheld amount.** The open item would no longer equal the supplier's invoice.
- **Self-assessed tax inside `tax_total`.** The payable control would include tax the supplier is never paid.
- **Splitting every India code by direction to carry `home_scheme`.** It doubles the code list and breaks 5c's direction-free codes and `load_tax_code_for`. Passing the scheme on outward lines only achieves the same result.
- **A `COMP-IN0` inward code.** 5c already makes such lines `NOT_TAXABLE`, and the frozen counterparty treatment gives Phase 5e what it needs.
- **A mutable `consumed_amount` column.** It breaks append-only history and cannot be released. Insert-only events can.
- **Letting `upsert` keep writing HSN without history.** It leaves an audit gap, and two writers would disagree.
- **Computing e-invoice applicability from turnover, enabling `serde_json/arbitrary_precision`, or bundling an HSN-to-rate table.** Rejected as before: turnover would be an unreliable guess, the feature flag would change number output across the whole binary, and a bundled rate table would go stale and misclassify silently.

## Deferred (and why)

- Recording the IRN, acknowledgement and QR, and IRN cancellation: these need Phase 7 documents and Phase 5e's filing records.
- E-way bill Part-B updates, extension, cancellation, consolidated bills and challans: challans need Phase 6.
- Any portal or GSP call: excluded by the roadmap.
- TDS and TCS returns, challans, Form 16A, and 26AS or AIS reconciliation: return work. TDS on salary is Phase 7.
- GST TDS and TCS (sections 51 and 52), imports, ISD, and cess beyond zero fields.
- Posting the composition liability and the reverse-charge cash payment: Phase 5e.
- GSTR-2B matching, the 180-day rule, and reclassing `UNREVIEWED` credit after issue: Phase 5e.
- **Debit-note withholding reversal** (R16, R30): it needs a reversal row shape, AP allocation semantics against an already-settled open item, and return-period rules. Over-withholding is corrected by void or cancel-and-replace, or in the TDS return.
- **Payment intents carrying withholding for on-account advances** (R8): intents require targets (`intents.rs:67-68`). Advances use the person-only record page.
- A scheduled AI sweep of unclassified items: the Phase 4 AI data steward.
- Mobile editing of the new fields: Phase 3 native migration.

## Owner decisions (defaults taken)

1. **Withholding timing.** TDS is deducted at bill issue. On a vendor payment it is deducted only for an on-account advance, and later bills consume the advance's withholding oldest first. Safe: the earlier event always withholds, and no base is withheld twice.
2. **One section per document.** Mixed cases are split.
3. **The TDS base excludes GST** (`TAXABLE_VALUE`). Collection sections that tax the total say `DOCUMENT_TOTAL`.
4. **Threshold catch-up is suggested, never applied automatically.**
5. **Bundled rates, RCM rules, ITC rules and sections are flagged `approximate`** until an owner-reviewed version clears the flag.
6. **AI classification is `Review::Always`**, granted to the AR and AP specialists only.
7. **HSN dictionary depth**: chapters and four-digit headings plus SAC codes. No rate table.
8. **Composition violations are refused, not warned.**
9. **No scheme event means `REGULAR`.** Composition needs the depth pack version.
10. **Non-creditable credit becomes cost** on the line's own account. A person can override per line with a reason, and a model never can.
11. **An unevaluable blocking rule gives `UNREVIEWED`, posted to cost** (changed from the first draft, R28). A person claims it on the draft with a reasoned override. After issue, a reclass is Phase 5e. Safe: credit is never claimed on a missing fact.
12. **Export schema versions are constants checked at build time**, and e-invoice amounts round half-up to 2 places.
13. **E-invoice applicability is declared on the registration** (default off).
14. **Exports are web downloads only.**
15. **Withholding sections live in a separate `in-tds` family.**
16. **Seller details are per GSTIN registration**, as append-only revisions.
17. **Deductee kind comes from the PAN's fourth character**, overridable. With no valid PAN, the no-PAN rate applies.
18. **TDS rounding is section data**, defaulting to the nearest rupee, half up.
19. **Mixed reverse-charge and supplier-charged lines on one bill are refused.**
20. **TCS on invoices is the last withholding slice.**
21. **Vendor advances with TDS are recorded only through the person-only "Record vendor advance" page** (`payments.payment.record`, reach `Exclude`), not through prepare and release.
22. **Debit notes never change withholding in this phase.** The preview says so.
23. **The reverse-charge fact comes from pack rules, and a person may override it on the draft with a reason.** A model cannot (P10).
24. **Composition-supplier purchases stay `NOT_TAXABLE` (5c)**, with the treatment frozen in the GST facts. No zero-rate code is added.
25. **`commercial.catalog.upsert` keeps changing HSN and category but always records history.** It is not refused, because imports and the Items dialog depend on it.
26. **A payment reversal is refused while its advance withholding is consumed.** Void the consuming bill first.
