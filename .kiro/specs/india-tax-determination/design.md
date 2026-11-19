# Automatic tax determination on documents: design

Builds on the document kernel (`apps/core/src/finance/commercial/documents/`), the runtime tax packs and resolver (`apps/core/src/tax/{pack,provider,registrations,store,service}.rs`), the party and item master (`apps/core/src/finance/commercial/master_data/`), and the AI draft tools (`apps/core/src/finance/copilot/reach/tools/draft.rs`). One forward-only tenant-template migration, new versions of the bundled packs, no new command, two new or extended reads, and screens on web and mobile. Nothing posted is rewritten.

All `file:line` references are to the tree at commit `2008de0` plus the uncommitted working set on `feat/ai-operator-remaining` as read on 19 November 2026. Paths without a prefix are under `apps/core/src/finance/commercial/` (`documents/…`, `master_data/…`) or `apps/core/src/` (`tax/…`, `api/v2/…`); `m...000122...sql` and `m...000125...sql` abbreviate `apps/core/migrations/tenant_template/src/m20261002_000122_create_master_data_tables.sql` and `…/m20261002_000125_create_commercial_documents_v2.sql`.

## Review resolutions

Adversarial review raised 28 objections. Each was checked against the code; several were duplicates. Verdicts and changes:

| # | Objection (short) | Verdict | Resolution |
|---|---|---|---|
| 1 | Draft uses today's date, issue uses the issue date; a backdated document across a rate window never converges | Confirmed: `DraftSpec` has no document date (`documents/types.rs:522-546`), `IssueSpec.issue_date` exists only at issue (`types.rs:588-592`); claims issue backdated (`expenses/claims.rs:1437`) | Drafts gain a stored **tax date** (req 1.8, 3.9). Determination, the code-in-force check (3.5) and the preview `stale` flag use it. The refusal names the issue date; "Review tax for <date>" sets the tax date, which re-determines with the same date the issue uses, so it converges (4.2, P12). Draft-and-issue commands store the issue date as the tax date. Old-rate codes can be chosen once the tax date is in their window. |
| 2 | Enforcement not limited to India; VAT packs give several domestic candidates, so UK/EU/GCC/AU/NZ issue is blocked; US bills become unresolved | Confirmed: `uk-vat` GB has three `supply: domestic` templates, `au-nz-gst` AU two, no category rules anywhere outside `in-gst` (`tax/packs/*.json`) | Determination engages only for a **determining registration** (pinned version declares `item_category` rules; glossary, req 1.2). Every other tenant gets `NOT_DETERMINED`: the caller's code exactly as today, no refusal. The US slice-6 test is restated (explicit codes still post; `resolve` returns no INPUT candidates). |
| 3, 21 | Tenants pinned to `in-gst 2026.1.0` would see every line unresolved; the safe default blocks issue; the same upgrade also moves input tax | Confirmed: resolver uses the pinned version (`tax/registrations.rs:1066-1084`); `2026.1.0` templates constrain only `supply` | Fixed by the same rule: `2026.1.0` is not determining, so un-upgraded tenants behave as today (req 6.4). Decoupling the two changes rejected for this phase: `upgrade_tx` always moves to the latest active version (`registrations.rs:834-862`), so two revisions would still land together for most tenants. Both changes are forward-only and the upgrade dialog names both (6.5, owner decision 7). Listed in Out of scope. |
| 4, 20 | Slice 5 blocks issue before the web, mobile and AI changes land | Confirmed: web bill entry hard-codes `tax_code: null` (`apps/web/src/features/money-out/billEntry.ts:194-206`), mobile sends `catalog_item_id: null, tax_code: null` (`apps/mobile/src/screens/money/api.ts:529-541`), AI `exec` sets `catalog_item_id: None` (`draft.rs:361-362`) | Slices reordered: the engine and enforcement land dormant (no bundled pack is determining), then AI tools, web and mobile, and only then the `in-gst 2026.2.0` bundle that turns determination on (req 8.6). Tests before that slice install the candidate descriptor through `extensions::install::install_reviewed_pack_tx` (`apps/core/src/finance/extensions/install.rs:38`). |
| 5 | Void mirror's sign rule wrong for pre-phase notes | Confirmed: the mirror copies `tax_snapshot` verbatim (`documents/posting.rs:260-292`); with "absent counts as false" an old credit note's void double-counts | The mirror writes `reverses = !effective(original)`, where effective is the explicit key, else the same posting-side inference the report uses (req 7.3). New journals always write the key explicitly. P4 covers pre-phase notes voided after the migration. |
| 6, 16 | P4, P15 and req 7.4 fail for foreign-currency documents | Confirmed: line-tax rows come from `calc` in document currency (`documents/issue.rs:333-371`), the journal from `conv.calc` after `fx::issue::convert_document` (`issue.rs:440-455`, `apps/core/src/finance/fx/issue.rs:111-145`) | Line-tax rows gain `book_tax_amount` and `book_currency`, written from the matching component of the pure conversion in step 7. P4 and 7.4 compare book amounts; P15 compares document-currency sums with `tax_total` and book sums with the journal. |
| 7, 22 | After an upgrade a debit note or correction reverses tax on the new input account instead of the payable the bill posted to | Confirmed: `upsert_materialized_code` rewrites `components` in place (`registrations.rs:476-550`); `tax_codes.code` is unique (`m20260919_000105_create_finance_tables.rs:25`); corrections keep only the code string (`corrections.rs:262`, `:439`) | `ORIGINAL` lines rebuild components (name, rate, account) from the original's `commercial_line_taxes` rows (req 2.9, 6.7); input-account substitution applies only to non-legacy, non-`ORIGINAL` lines (6.3). Legacy lines load without substitution (2.10). P14 now checks accounts. |
| 8, 18 | Other draft and issue callers are missing (quote conversion, expense claims, recurring, AI tool literal); new struct fields break them | Confirmed: `receivables/conversions.rs:81-116`, `expenses/claims.rs:128-141`, `:239`, `:1427`, `:1469`, `projects/recurring.rs:1052-1080`, `:1130`, `copilot/reach/tools/draft.rs:361`, plus `documents/service.rs:613-616` (correct-and-issue) | Every caller is named in slice 4b with its behaviour (req 1.1, 2.11, 4.1): quote conversion carries the quote line's choice and reason; recurring carries template codes; carried codes that need a reason get a system reason naming the source; expense-claim bills are source-attested `MANUAL` lines and never refused. The new spec fields sit in one `LineTaxIntent` struct with `Default`, and every literal site is in the slice's file list. |
| 9 | POS override or party change via header-only update leaves lines stale; create path cannot store the override | Confirmed: lines re-inserted only when `spec.lines` is `Some` (`documents/drafts.rs:167-172`); `insert_header_draft` writes `{}` for `detail` (`documents/rows.rs:297-340`) | `insert_header_draft` takes `detail`; a header-only update that changes party, POS or tax date re-settles the saved lines in place with their stored choices (req 3.9). |
| 10, 23 | `resolve_tx` applies one caller region to every registration | Confirmed: `registrations.rs:1087-1093`; generic classify prefers `ctx.home_region` (`tax/provider.rs:173-179`) | `Resolver::resolve_for(registration_id, &ResolveRequest)` resolves one registration with its own context; determination calls it for the determining registration only (req 1.7, 2.1). `resolve` (all registrations) keeps today's shape for the `tax/resolve` read. Old req 2.3 (narrow across registrations) removed. |
| 11 | P9 contradicts the data: `EXP0` has no window or category | Confirmed (`tax/packs/in-gst.json`, `EXP0` `applies_when: {supply: export}`) | P9 and req 2.8 restated: export and SEZ give `EXP0` for any category and date; the `no_candidate` clause applies to intra- and inter-state only. |
| 12 | Bill review lets tax change after `payables.bill.register`; `declared_total` goes stale | Confirmed: `bills.rs:229`, `:253`, used by dedupe (`:300-334`) and the approval amount (`:607`) | `payables.bill.register` refuses unresolved lines (req 4.7); the bill review section is editable only until registration, then read-only with the cancel-and-re-enter route (8.1). Changing a registered bill's tax is listed as out of scope. |
| 13 | AI tools cannot pass a reason between slices 4 and 9 | Confirmed (`draft.rs:112-141` schema has no `tax_reason`) | Moot under the reorder (dormant until the bundle), and the AI tool change now lands in slice 6, before web, mobile and the bundle. |
| 14 | Audit notes keyed and overwritten | Confirmed: `uow::record_audit_note` inserts by key (`apps/core/src/finance/commands/uow.rs:296-302`); claims issue two bills (`claims.rs:1427`, `:1469`), cancel-replace drafts and issues (`corrections.rs:449-454`) | Keys are per document: `tax_determination:<header_id>`, `tax_issue:<header_id>` (req 3.6). P11 asserts a two-document command keeps both. |
| 15 | Wrong citation for `DocumentKind::side` | Confirmed | Glossary now cites `documents/types.rs:69`, and `posting.rs:155-158` for the direction string. |
| 17 | P8 is false: learning a foreign country, `sez` or `unregistered` changes the code | Confirmed: `rule_applies` lets `Supply::Unknown` match only intra/inter (`provider.rs:96-102`); classification and `outside_scope` change with treatment | P8 restated: monotone in `item_category` with direction, treatment and place of supply held fixed. Treatment and POS changes are covered by P10 and P12, not claimed monotone. |
| 19 | Overseas or SEZ suppliers on a bill determine `EXP0` | Confirmed: India `classify` returns `Export` for any foreign counterparty regardless of direction (`provider.rs:293-303`) | `outside_scope` returns `import_outside_document_tax` for `INPUT` from an overseas counterparty or an `sez`/`overseas` party, so the line is `NOT_TAXABLE` (req 2.5); SEZ-as-export is `OUTPUT` only (2.8). |
| 22b | Partial credit notes with caller lines and later updates of correction drafts lose `ORIGINAL` | Confirmed: corrections mirror only when `spec.lines` is empty (`corrections.rs:245-270`); update replaces all lines | `ORIGINAL` is derived from `source_line_ref` naming a line of the original, on draft and on every update (req 2.9); the web dialog resends `source_line_ref` unchanged. |
| 24 | AI `amount` fact may use untaxed gross | Confirmed: `amount: Some(format_money(&calculated.gross_total))` with only AI-supplied codes (`draft.rs:264-335`) | `facts` calculates from settled codes (req 3.8, P17). |
| 25 | "Signed sum of line-tax rows" undefined (no sign, voids write none) | Confirmed: `CHECK (tax_amount >= 0)`, no reversal column (`m...000125...sql:455-472`) | Req 7.4 and P4 define the expected value per document kind and per void, by accounting date, in book amounts. |
| 26 | Property-test mapping breaks "one property, one test"; P15 lint; P3 has no pre-migration harness | Confirmed (`AGENTS.md`; only `Migrator::up(&tx, None)` at `apps/core/src/db/provisioner.rs:28`) | P18 split into P18 (web) and P19 (mobile); the float lint is a gate step, not a property; P3's harness applies the template with `Migrator::up(&tx, Some(n))` up to the migration before this one, writes pre-migration rows with raw SQL matching the old columns, applies the last step and fingerprints (Testing layout). |
| 27 | AI can steer the rate by choosing an item without an override fact | Confirmed: an item choice yields `DETERMINED`, not `OVERRIDE` | New policy fact `tax_item_chosen: true` when the AI supplies any `catalog_item_id`; the approver display names the item and its category (req 3.8, P17). |

Rejected outright: none. Partly rejected: the decoupling half of 3 and 21 (reason above).

## Findings that shaped the design

1. **The calculator is pure by contract.** `calc::calculate` is documented "Pure and deterministic — same input, same output, no clock or environment reads" (`documents/calc.rs:199-202`) and takes an already-loaded `TaxCode` per line (`calc.rs:57-72`). Determination therefore runs one step earlier, in a new `documents/determine.rs`, and feeds the calculator exactly the `TaxCode` it takes today. `calc.rs` itself is not changed.

2. **Today no line is ever taxed unless the caller names a code, and no client names one.** The draft line spec carries an optional `tax_code` (`documents/types.rs:498-517`); the web invoice page sends no code (`apps/web/src/features/money-in/InvoiceNewPage.tsx:398`); the web bill entry hard-codes `tax_code: null` (`apps/web/src/features/money-out/billEntry.ts:194-206`); mobile does the same (`apps/mobile/src/screens/money/api.ts:529-541`); the AI tool forwards only a model-supplied code and no item (`copilot/reach/tools/draft.rs:361-380`).

3. **Line-tax rows already have jurisdiction and registration columns, always written as NULL.** `rows::insert_line_tax` takes `jurisdiction` and `registration_id` (`documents/rows.rs:704-742`); the issue path passes `None, None` (`documents/issue.rs:358-370`). The journal metadata builder takes the same two (`documents/posting.rs:103-126`) and is also called with `None, None` (`posting.rs:242-250`). The column is `jurisdiction VARCHAR(2)` (`m...000125...sql:466`), while `tax_codes.jurisdiction` and `tenant_tax_registrations.jurisdiction` are `VARCHAR(63)` (`m20260919_000105_create_finance_tables.rs:27`, `m20260927_000108_tax_registrations.rs:32`).

4. **The tax report reads the canonical journal's tax metadata but counts reversals as positive tax.** `tax::service::tax_report` decodes `book_journal_lines.tax_snapshot` (`tax/service.rs:623-649`) and filters by `registration_id` (`service.rs:614-619`). The tax amount is `CASE WHEN debit_amount <> 0 THEN debit_amount ELSE credit_amount END` summed per direction (`service.rs:640-671`). A credit note posts output tax as a debit (`posting.rs:228-232`) and a void mirrors the journal while copying the tax metadata verbatim (`posting.rs:260-292`). The only consumer is the Copilot report tool (`apps/core/src/copilot/tools.rs:1080`).

5. **Input tax on bills posts to the payable account.** `build_issue_plan` falls back to `TAX_RECEIVABLE` for the payable side (`posting.rs:159-162`) only when a component has no account (`posting.rs:218-222`), and every materialized pack component has one (`tax/pack.rs:363-410`), all payables in the bundled packs. The starter chart has `1400 Recoverable tax` (`apps/core/src/accounting/service.rs:235`).

6. **No bundled pack can determine a rate today.** Every `in-gst` template constrains only `supply`; the VAT and GST packs have several `supply: domestic` templates per jurisdiction (`uk-vat` GB: `VAT-GB-STD`, `VAT-GB-RED`, `VAT-GB-ZERO`; `au-nz-gst` AU: `GST-AU-10`, `GST-AU-FREE`; `eu-vat` up to four). Rule evaluation already supports `item_category` with "unknown never removes" (`tax/provider.rs:89-124`). Only a pack revision with category rules makes determination meaningful, which is why engagement is tied to that (review item 2).

7. **Two representations of Indian states coexist, and the resolver shares one region across registrations.** The India provider derives a home region from a GSTIN as a letter code from its own table (`tax/provider.rs:318-331`), while the party master uses two-digit GST codes (`master_data/validate.rs:18`, `state_code_for_region` at `validate.rs:153`, `gstin_parts` at `validate.rs:280`). `resolve_tx` applies the caller's `home_region` and `counterparty_region` to every selected registration (`registrations.rs:1087-1093`). Determination therefore resolves one registration at a time and passes both regions as two-digit codes.

8. **Container fixtures rerun module DDL after the template migrations.** A pool tenant is provisioned with the full template (`apps/core/src/db/provision.rs:30-55`), then fixtures such as `tests-container/tests/finance_documents.rs:102-125` re-execute `documents::ddl::TENANT_DDL`, a byte-identical copy of migration 125 (`documents/ddl.rs:1-9`). `CREATE TABLE IF NOT EXISTS` is a no-op, but `CREATE OR REPLACE FUNCTION commercial_header_guard()` would revert any guard change. The design adds no guard change: new line and line-tax columns are frozen by the column-agnostic guards (`m...000125...sql:143-190`, attached at `:452` and `:479`), and header-level overrides live in `commercial_headers_v2.detail`, which the header guard freezes once issued (`m...000125...sql:115`).

9. **Corrections copy only the original's code string.** `create_correction_draft` and `cancel_replace` mirror lines with `tax_code: l.tax_code.clone()` (`documents/corrections.rs:262`, `:439`) only when the caller supplies none (`corrections.rs:245-270`, `:425-447`), through `insert_draft_line` (`corrections.rs:283-340`). Codes are re-materialized in place on upgrade (`registrations.rs:527-550`), so the original's posting accounts must come from its line-tax rows.

10. **The audit hook is keyed.** `uow::record_audit_note(key, value)` inserts into a map (`apps/core/src/finance/commands/uow.rs:296-302`) merged into the audit `detail` (`uow.rs:305-329`). Keys must be unique per document.

11. **Many paths draft and issue through the kernel.** Draft: `drafts::create_draft` (`drafts.rs:22`), `update_draft` (`drafts.rs:107`), `create_correction_draft` (`corrections.rs:152`), `cancel_replace` (`corrections.rs:354`), quote conversion (`receivables/conversions.rs:81-116`), recurring occurrences (`projects/recurring.rs:1052-1155`), expense claims (`expenses/claims.rs:128-168`, `:227-241`, calling `insert_draft_line` directly), AI tools (`draft.rs:361-381`). Issue: `commercial.document.issue` (`documents/service.rs:394-433`), `commercial.document.correct` (`service.rs:613-616`), cancel-and-replace (`corrections.rs:454`), `payables.bill.post` (`payables/bills.rs:879`), expense claims (`claims.rs:1427`, `:1469`, `issue_date: Some(claim.report_date)` at `:1437`).

12. **Foreign-currency documents post book amounts.** Step 7 writes line-tax rows from `calc` (document currency) (`issue.rs:333-371`); step 9 posts `conv.calc` from the pure `fx::issue::convert_document` (`issue.rs:440-455`; `fx/issue.rs:111-145`), which converts each line component by component.

13. **Bills fix their declared total at registration.** `payables.bill.register` runs `drafts::preview` and stores `declared_total: preview.gross_total` (`payables/bills.rs:229`, `:253`), used for duplicate detection (`:300-334`) and as the approval amount (`:607`); `payables.bill.cancel` exists (`payables/service.rs:52`).

## Approaches considered

1. **A determination step before the calculator, using the existing resolver per registration (chosen).** `documents/determine.rs` loads the facts, resolves the determining registration, applies a small pure decision table, and hands the calculator the chosen `TaxCode`. Rules stay pack data; India-only behaviour stays in the coded India provider.
2. Determination inside `calc::calculate`. Rejected: breaks the purity contract (finding 1).
3. Determine only at issue. Rejected: the person and the AI approver would not see the tax before posting.
4. Silently re-determine at issue and use the new answer. Rejected as the default: tax could change between review and posting. Issue refuses and the person reviews (owner decision 2), with a convergent path (tax date).
5. A separate determination-rules table. Rejected: tax-runtime-packs made rules pack data with review and activation.
6. Engage determination for every registration. Rejected after review: packs without category rules leave every domestic line ambiguous and would block issue for non-India tenants (review item 2).

## Data model (one new migration)

`apps/core/migrations/tenant_template/src/m2026MMDD_000NNN_document_tax_determination.{rs,sql}`, number = next free after `main` at build time (162 if nothing lands first; the branch's latest is `m20261119_000161_item_master_links`, registered last in `migrations/tenant_template/src/lib.rs`). The `.rs` shim follows `m20261119_000161_item_master_links.rs`. Additive and nullable; existing rows satisfy every new constraint without being written.

```sql
-- Phase 5c (spec india-tax-determination). Additive: no existing row is
-- updated, no guard function is replaced. Issued rows stay frozen by the
-- existing guards in m20261002_000125.
ALTER TABLE commercial_line_taxes
    ALTER COLUMN jurisdiction TYPE VARCHAR(63),          -- widen only; no rewrite
    ADD COLUMN IF NOT EXISTS tax_code_id UUID,
    ADD COLUMN IF NOT EXISTS pack_id VARCHAR(63),
    ADD COLUMN IF NOT EXISTS pack_version VARCHAR(31),
    ADD COLUMN IF NOT EXISTS direction VARCHAR(7)
        CHECK (direction IS NULL OR direction IN ('OUTPUT', 'INPUT')),
    ADD COLUMN IF NOT EXISTS supply VARCHAR(15)
        CHECK (supply IS NULL OR supply IN
            ('domestic', 'intra_state', 'inter_state', 'export', 'unknown')),
    ADD COLUMN IF NOT EXISTS place_of_supply VARCHAR(63),
    ADD COLUMN IF NOT EXISTS hsn_sac VARCHAR(8),
    ADD COLUMN IF NOT EXISTS tax_category VARCHAR(31),
    ADD COLUMN IF NOT EXISTS tax_source VARCHAR(15)
        CHECK (tax_source IS NULL OR tax_source IN
            ('DETERMINED', 'OVERRIDE', 'MANUAL', 'ORIGINAL', 'NOT_DETERMINED')),
    ADD COLUMN IF NOT EXISTS book_tax_amount NUMERIC(28,4)
        CHECK (book_tax_amount IS NULL OR book_tax_amount >= 0),
    ADD COLUMN IF NOT EXISTS book_currency VARCHAR(3);
CREATE INDEX IF NOT EXISTS idx_line_taxes_registration
    ON commercial_line_taxes (registration_id, jurisdiction)
    WHERE registration_id IS NOT NULL;

ALTER TABLE commercial_lines_v2
    ADD COLUMN IF NOT EXISTS tax_source VARCHAR(15)
        CHECK (tax_source IS NULL OR tax_source IN
            ('DETERMINED', 'OVERRIDE', 'MANUAL', 'ORIGINAL',
             'NOT_TAXABLE', 'UNRESOLVED', 'NOT_DETERMINED')),
    ADD COLUMN IF NOT EXISTS determined_tax_code VARCHAR(31),
    ADD COLUMN IF NOT EXISTS tax_reason TEXT
        CHECK (tax_reason IS NULL OR char_length(tax_reason) BETWEEN 1 AND 500),
    ADD COLUMN IF NOT EXISTS tax_determination JSONB,
    ADD CONSTRAINT commercial_lines_v2_override_reason
        CHECK (tax_source IS DISTINCT FROM 'OVERRIDE' OR tax_reason IS NOT NULL);
```

Notes:
- Widening a `VARCHAR` and adding nullable columns without defaults rewrite nothing and fire no row trigger.
- `commercial_lines_v2.tax_source` NULL marks a legacy line (req 2.10). `UNRESOLVED` is allowed on drafts and refused at issue in code (4.3); issued lines are then frozen by `commercial_line_guard`.
- `commercial_line_taxes.tax_source` never holds `NOT_TAXABLE` or `UNRESOLVED` (such lines write no tax rows).
- `book_tax_amount` and `book_currency` are written at issue from the pure FX conversion when the document is foreign-currency, else equal to `tax_amount` and the document currency (req 5.1).
- Header-level choices live in `detail.tax` on the draft header: `{"date": "2025-08-14", "place_of_supply": {"value": "27", "reason": "…", "set_by": "<principal kind>"}}`. `rows::insert_header_draft` (`documents/rows.rs:297-340`) takes `detail` instead of writing `{}`; `rows::update_draft_header` (`rows.rs:351-391`) gains `detail = COALESCE(detail, '{}'::jsonb) || $14::jsonb` so other `detail` keys survive. The header guard freezes `detail` once issued.
- `tests-container/tests/schema_diff.rs` needs no change (no new table; columns on tables not in the golden fixture).
- Module DDL `documents/migrations/tenant.sql` stays byte-identical to migration 125 (finding 8).

## Tax module changes (`apps/core/src/tax/`)

### Pack model (`pack.rs`, `types.rs`, `store.rs`)

- `ComponentTemplate` (`pack.rs:83-91`, `deny_unknown_fields`) gains `#[serde(default, skip_serializing_if = "Option::is_none")] input_account_role: Option<String>`. `validate_pack` (`pack.rs:219`) checks it names a declared role with `account_type == "ASSET"`, else `PackError("pack <id>: input role '<r>' must be a declared ASSET role")`.
- `TaxComponentSpec` (`types.rs:44-56`, `deny_unknown_fields`) gains `#[serde(default, skip_serializing_if = "Option::is_none")] input_account_number: Option<String>`. Existing JSON decodes as `None`; serialization of codes without it is byte-identical.
- `pack::materialize` (`pack.rs:363-410`) fills `input_account_number` like `account_number`.
- `store.rs` exports and assembles through `ComponentTemplate` (`store.rs:171`, `:284`, `:407`), so the key round-trips.
- New `pack::declares_rate_selection(&PackDescriptor) -> bool`: true when any template's `applies_when.item_category` is set. A registration is determining when its pinned descriptor returns true.

### Provider (`provider.rs`)

- `TaxProvider` (`provider.rs:149`) gains `fn outside_scope(&self, jurisdiction: &str, ctx: &ResolveContext) -> Option<&'static str> { None }`.
- `IndiaGstProvider` (`provider.rs:273-331`):
  - `classify`: for `direction == Some(Output)` and `party_treatment == Some("sez")`, return `Supply::Export` before the region comparison. `INPUT` is unchanged here (handled by `outside_scope`).
  - `outside_scope`, `INPUT` only: treatment `unregistered` or `composition` gives `supplier_not_charging_gst`; a counterparty country other than `IN`, or treatment `sez` or `overseas`, gives `import_outside_document_tax`.
- `rule_applies` (`provider.rs:89-124`) is unchanged.

### Resolver (`registrations.rs`)

`resolve_tx` (`registrations.rs:993-1120`) loads the catalog, the active registrations and the code owners, then resolves each selected registration with one shared context. The load is split out and a per-registration call added:

```rust
pub struct Resolver { /* catalog, selected registrations + pinned descriptors, providers, code_owners */ }
impl Resolver {
    pub async fn load_tx(tx: &DatabaseTransaction, entity_id: Option<Uuid>) -> Result<Self, TaxError>;
    pub fn determining(&self) -> Vec<&TaxRegistration>;          // pinned descriptor declares rate selection
    pub fn resolve(&self, req: &ResolveRequest) -> Result<Vec<ResolveRow>, TaxError>;  // today's semantics
    pub fn resolve_for(&self, registration_id: &str, req: &ResolveRequest)
        -> Result<Vec<ResolveRow>, TaxError>;                    // one registration, its own regions
    pub fn outside_scope_for(&self, registration_id: &str, req: &ResolveRequest) -> Option<&'static str>;
    pub fn active_codes(&self) -> &HashMap<String, (Option<String>, Option<String>)>; // for 3.4
}
pub async fn resolve_tx(tx, entity_id, req) -> Result<Vec<ResolveRow>, TaxError> {
    Resolver::load_tx(tx, entity_id).await?.resolve(req)
}
```

`resolve_tx`, `resolve_tax`, the `tax/resolve` read (`api/v2/tax.rs:133-160`) and the Copilot `resolve_tax` tool keep their shapes and semantics (tax-runtime-packs 3.7).

### Taxed journals and report (`service.rs`, `api/v2/tax.rs`)

- `expand_taxed_entry` (`service.rs:476-583`): for `TaxDirection::Input`, a component with `input_account_number` posts there (req 6.3). It always writes `reverses: false` (a hand-entered taxed journal is a forward entry).
- `tax_report` (`service.rs:592-705`) splits into `tax_report_tx(tx, range, filters)` plus the wrapper.
- The canonical sub-select (`service.rs:637-649`) adds `tax_snapshot->>'jurisdiction' AS jurisdiction` and a sign:

```sql
CASE WHEN COALESCE((tax_snapshot->>'reverses')::boolean,
                   CASE tax_snapshot->>'direction'
                        WHEN 'OUTPUT' THEN debit_amount > 0
                        WHEN 'INPUT'  THEN credit_amount > 0
                        ELSE FALSE END)
     THEN -1 ELSE 1 END AS sign
```
  with `sign * (debit_amount + credit_amount)` for tax and `sign * base_amount` for base. The inference expression is also exposed as the Rust function `posting::effective_reverses(direction, debit, credit, marker)` so the void mirror (below) uses the identical rule.
- Rows gain `jurisdiction` (`MAX(jurisdiction)` per code; codes are unique per tenant). A `jurisdiction` filter joins the `registration_id` filter.
- New read `GET /api/v2/finance/reads/tax/report` in `api/v2/tax.rs`, added to `READS` (`api/v2/tax.rs:25-37`), gate `tax:read`. `packages/api-client/src/tax-v2.ts` gains `taxReport`. No screen (5e).

## Determination (`apps/core/src/finance/commercial/documents/determine.rs`, new)

### Spec fields

To keep struct-literal churn to one field per site, the new line and header inputs are grouped with `Default`:

```rust
#[derive(Debug, Clone, Default)]
pub struct LineTaxIntent {            // on DraftLineSpec as `tax: LineTaxIntent`
    pub choice: Option<TaxChoiceSpec>, // None = automatic; Some(NoTax); explicit code stays in tax_code
    pub reason: Option<String>,        // 1..=500 chars
    pub carry: Option<TaxCarry>,       // internal only, never decoded from a payload
}
pub enum TaxCarry { Source { label: String }, Attested { label: String } }
#[derive(Debug, Clone, Default)]
pub struct HeaderTaxIntent {          // on DraftSpec and UpdateDraftSpec as `tax: HeaderTaxIntent`
    pub tax_date: Option<AccountingDate>,
    pub place_of_supply: Option<PosOverrideSpec>, // value + reason
}
```

`DraftLineSpec` (`types.rs:498-517`) gains `tax: LineTaxIntent`; `DraftSpec` (`types.rs:522-546`) and `UpdateDraftSpec` (`types.rs:550-565`) gain `tax: HeaderTaxIntent`. `specs::decode_draftlinespec_v` and `decode_draftspec_v` (`api/v2/specs.rs:1510-1531`, `:1588`) decode `tax_choice`, `tax_reason`, `tax_date`, `place_of_supply` as optional; `draft_payload` (`documents/service.rs:234-265`) adds each only when present. Literal sites updated: `api/v2/specs.rs:1514`, `:1591`, `:1662`; `documents/drafts.rs:32`; `documents/corrections.rs:218`, `:255`, `:373`, `:432`; `receivables/conversions.rs:81`, `:96`; `expenses/claims.rs:129`, `:147`; `projects/recurring.rs:1053`, `:1069`, `:1134`; `copilot/reach/tools/draft.rs:361`, `:381`.

### Pure core

```rust
pub enum Direction { Output, Input }                      // from DocumentKind::side (types.rs:69)
pub enum TaxChoice { Auto, Code(String), NoTax }
pub enum TaxSource { Determined, Override, Manual, Original, NotTaxable, Unresolved, NotDetermined }

pub struct PartyFacts { pub treatment: Option<String>, pub gstin_state: Option<String>,
                        pub addresses: Vec<AddressFacts> }
pub struct ItemFacts { pub category: Option<String>, pub hsn_sac: Option<String>, pub kind: ItemKind }
pub struct PlaceOfSupply { pub country: Option<String>, pub region: Option<String>, pub source: PosSource }

pub fn place_of_supply(dir: Direction, party: &PartyFacts, item: Option<&ItemFacts>,
                       home: &Home, override_: Option<&PosOverride>) -> PlaceOfSupply;   // req 1.6
pub enum Determined {
    NotEngaged,                                                   // req 1.2
    One { code: String, registration_id: String, jurisdiction: String, supply: String },
    NotTaxable { reason: String },
    Unresolved { reason: String, candidates: Vec<Candidate> },
}
pub fn narrow(rows: Vec<ResolveRow>, outside: Option<&'static str>, determining: usize) -> Determined; // 2.2-2.6
pub fn settle(determined: &Determined, choice: &TaxChoice, reason: Option<&str>,
              carry: Option<&TaxCarry>, code_is_allowed: impl Fn(&str) -> bool)
    -> Result<Settled, DocumentError>;                                                 // 3.2-3.4, 2.11
```

`settle` is the decision table (every cell is a P11 case):

| Determined | Choice | Result |
|---|---|---|
| NotEngaged | any | `NOT_DETERMINED`, caller's code or none, validated as today |
| any | any, carry `Attested` | `MANUAL` with the carried code or none, carried label as reason |
| One(c) | Auto | `DETERMINED` c |
| One(c) | Code(c) | `DETERMINED` c |
| One(c) | Code(d), d ≠ c | `OVERRIDE` d; reason required (carry `Source` supplies its label) |
| One(c) | NoTax | `OVERRIDE` none; reason required (as above) |
| NotTaxable | Auto or NoTax | `NOT_TAXABLE` |
| NotTaxable | Code(d) | `OVERRIDE` d; reason required (as above) |
| Unresolved | Auto | `UNRESOLVED` |
| Unresolved | Code(d), d allowed (3.4) | `MANUAL` d |
| Unresolved | Code(d), otherwise | refused `tax_code_not_applicable` |
| Unresolved | NoTax | `MANUAL` none |

`ORIGINAL` is decided before `settle`: a line whose `source_line_ref` names a line of the corrected original settles as `Original { original_line_id }` when its choice is `Auto` or the original's code, and as `OVERRIDE` against the original's code (reason required) otherwise. A missing required reason gives `DocumentError::forbidden("tax_override_reason_required:<ordinal>:<determined>")`; refusals use `FORBIDDEN` with a reason token because the error vocabulary is a locked set.

### Loader (I/O, read-only)

`load_document_facts(tx, entity_id, party_id, item_ids) -> DocFacts` runs three queries per document through the caller's routed transaction:
- party: `parties.tax_treatment` (`m20261119_000159_party_commercial_fields.sql`), `party_tax_identities` of type `GSTIN` (`m...000122...sql:166-181`), primary `party_addresses` per kind (`m...000122...sql:144-162`); the party id through `rows::resolve_party_alias` (`documents/rows.rs:1059`) as drafts do (`drafts.rs:29`);
- items: `catalog_items.item_kind, tax_category, hsn_sac` for `catalog_item_id = ANY($1)` (`m...000122...sql:301-319`, `m20261119_000161_item_master_links.sql`);
- home: from `Resolver::determining()`; an India home state is `gstin_parts(registration_number)`; a GSTIN that does not validate leaves home unknown (`missing_fact:home_state`).

When `Resolver::determining()` is empty, the loader returns immediately and every line is `NotEngaged` (no party or item query).

### Where it runs

- `drafts::create_draft` (`drafts.rs:22-103`) and `update_draft` (`drafts.rs:107-176`): after the header checks and before line insertion, `determine::for_draft(tx, ctx, &header, &lines, tax_date)` returns one `Settled` per line or the first refusal. `insert_draft_line` (`corrections.rs:283-340`) gains `settled: &Settled`: it loads the code through `documents::tax::load_tax_code_settled(tx, settled, direction)` (below), runs the single-line preview as today, and `rows::insert_line` (`rows.rs:641`) writes `tax_code`, `tax_source`, `determined_tax_code`, `tax_reason`, `tax_determination`.
- Header-only `update_draft` that changes party, `tax.place_of_supply` or `tax.tax_date` (req 3.9): reads the saved lines, rebuilds each line's choice from its stored columns (`DETERMINED`/`NOT_TAXABLE`/`UNRESOLVED` give `Auto`; `OVERRIDE`/`MANUAL` give the stored code or `NoTax` with the stored reason; `ORIGINAL` is kept), re-settles, and updates the tax and computed columns in place (allowed while the parent is `DRAFT` by `commercial_line_guard`).
- `corrections::create_correction_draft` (`corrections.rs:152-280`): stores `tax_date = spec.issue_date.or(spec.accounting_date)`; lines naming an original line are `ORIGINAL`; others go through `for_draft`. The same `ORIGINAL` rule runs in `update_draft` when the header has `original_header_id` (`types.rs:330`).
- `corrections::cancel_replace` (`corrections.rs:354-470`): `tax_date = spec.accounting_date`; mirrored lines are `ORIGINAL` against the voided original.
- `receivables/conversions.rs:81-116`: each line's `tax` carries the quote line's choice and reason (req 2.11.1), with `carry: Source { label: "Kept from quote <number> line <n>" }`.
- `projects/recurring.rs:1052-1155`: template lines carry their code with `carry: Source { label: "Kept from recurring template <code> version <v>" }`; lines without a code are automatic. An occurrence draft with an unresolved line waits for a person before `projects.recurring.issue`, like any draft.
- `expenses/claims.rs:128-141`, `:227-241`: `doc_line` sets `carry: Attested { label: "From expense claim <reference>" }`; the bound-draft path calls `insert_draft_line` with `Settled::attested(...)`.
- Audit: `for_draft` calls `uow::record_audit_note(&format!("tax_determination:{header_id}"), …)` with `[{ordinal, source, determined, chosen, reason, principal_kind}]` for `OVERRIDE` and `MANUAL` lines and the header override.

### Documents tax loader (`documents/tax.rs`)

`load_tax_code` (`documents/tax.rs:18-62`) stays and serves legacy lines unchanged (req 2.10). `load_tax_code_settled(tx, settled, direction)`:
- `ORIGINAL`: loads the code row for its inclusive flag and identity, then replaces its components with name, rate and `account_number` read from the original line's `commercial_line_taxes` rows ordered by `component_ordinal` (req 2.9, 6.7);
- `NOT_DETERMINED`, `DETERMINED`, `OVERRIDE`, `MANUAL` with `Direction::Input`: replaces each component's `account_number` with `input_account_number` when present (req 6.3);
- otherwise as `load_tax_code`.
The calculator carries the account into `TaxComponentCalc.account_number` (`calc.rs:393-404`) and `build_issue_plan` posts there (`posting.rs:215-252`).

## Issue (`documents/issue.rs`)

A new step between "draft completeness" (`issue.rs:233-237`) and the entity gates (`issue.rs:239`):

```
2b. determine::verify_for_issue(tx, ctx, &header, &lines, issue_date)
    - legacy (NULL) and NOT_DETERMINED lines: skip                       (req 2.10, 1.2)
    - UNRESOLVED anywhere: refuse tax_unresolved:<ordinals>               (4.3)
    - DETERMINED / NOT_TAXABLE: re-run with issue-time facts and issue_date;
      different outcome: refuse tax_determination_changed:<o>:<before>:<after>:<issue_date> (4.2)
    - OVERRIDE / MANUAL: code active and in force on issue_date           (4.4)
    - ORIGINAL: code exists and original line-tax rows readable           (4.5)
```

Every refusal returns before `rows::allocate_number` (`issue.rs:329-331`), so the uow records only a FAILED receipt (4.6). `recalculate` (`issue.rs:53-86`) loads codes through `load_tax_code_settled`. Step 7 (`issue.rs:333-371`) computes, when `fx_bound` is set, the pure `fx::issue::convert_document(&calc, …)` once before the loop and passes each component's converted amount; it passes a `LineTaxStamp` (code identity, registration, pack, version, direction, supply, place of supply, HSN/SAC, category, tax source, book amount, book currency) to `rows::insert_line_tax`. `snapshot_document` (`issue.rs:91-172`) adds per line `tax_source`, `determined_tax_code`, `tax_reason`, `place_of_supply`, `supply`, `jurisdiction`, `registration_id`, `tax_date`, and the header adds `"determination_version": "commercial-taxdet/1"` beside `calc_version` (`types.rs:24`). The issue audit note `tax_issue:<header_id>` lists every `OVERRIDE` and `MANUAL` line.

The re-check reads current party and item data in the issue transaction. The header is locked (`rows::get_header_for_update`, `issue.rs:220`); party and item rows are not, which is acceptable because what posts is what the check accepted.

`payables.bill.register` (`payables/bills.rs:161-260`) calls `determine::refuse_unresolved(tx, header_id)` before `drafts::preview` (req 4.7).

## Posting and stamping (`documents/posting.rs`)

- `build_issue_plan` (`posting.rs:143-255`) takes a `&[LineTaxStamp]` parallel to `lines`. `tax_line_meta` (`posting.rs:103-126`) writes `jurisdiction`, `registration_id`, `code_id`, `pack_id`, `pack_version`, `rate`, `supply`, `place_of_supply`, `tax_source`, and `reverses` explicitly (`true` for credit and debit notes, `forward == false` at `posting.rs:154`; `false` otherwise). The keys match `expand_taxed_entry`'s (`service.rs:549-573`).
- `load_journal_mirror` (`posting.rs:260-292`) builds a new journal; for each copied tax object it sets `reverses = !effective_reverses(direction, original_debit, original_credit, original_marker)` (req 7.3). The original journal is not touched. Worked case: a credit note posted before this phase has an `OUTPUT` debit and no key, so its effective marker is `true` (counts −X); its mirror is an `OUTPUT` credit written with `reverses: false` (counts +X); net 0.
- FX: the journal already carries functional amounts (`conv.calc`); the line-tax rows now carry the same book amounts (step 7), so the two reconcile (P15).

## Pack revisions (`apps/core/src/tax/packs/*.json`)

Seeding (`store::ensure_bundled_tx`, `store.rs:635-680`) installs each new version and leaves registrations pinned; previous rows stay readable (tax-runtime-packs 1.6). No posted row and no `tax_codes` row changes until a person upgrades, and an upgrade only re-materializes code configuration.

`in-gst` `2026.2.0` (bundled in slice 9, last before verification):
- roles `CGST_INPUT` (`1410`, "Input CGST credit"), `SGST_INPUT` (`1420`, "Input SGST/UTGST credit"), `IGST_INPUT` (`1430`, "Input IGST credit"), all `ASSET`;
- every component adds `input_account_role`;
- intra- and inter-state templates add `item_category`: `GST0`/`IGST0` `["gst-0", "nil-rated", "exempt"]`, `GST5`/`IGST5` `["gst-5"]`, `GST12`/`IGST12` `["gst-12"]` (window unchanged, ends 2025-09-21), `GST18`/`IGST18` `["gst-18"]`, `GST28`/`IGST28` `["gst-28"]` (ends 2025-09-21), `GST40`/`IGST40` `["gst-40"]`; `EXP0` keeps no category rule and no window (any category exported is zero-rated);
- notes: "2026.2.0 chooses the rate from each item's tax category and posts input tax on new bills to separate credit accounts. Lines whose item has no GST category will need a tax code before you issue."

`eu-vat`, `uk-vat`, `gcc-vat` `2026.2.0`: role `VAT_RECOVERABLE` (`1400`, "Recoverable tax", `ASSET`), `input_account_role` on every component. `au-nz-gst` `2026.2.0`: `GST_RECOVERABLE` (`1400`). `us-sales-tax` `2026.2.0`: every template adds `direction: "OUTPUT"`. None adds category rules, so none is determining. The suggested `1400` reuses the starter chart's account because enable creates role accounts only where missing (tax-runtime-packs 3.1).

## AI draft tools (`apps/core/src/finance/copilot/reach/tools/draft.rs`)

- Schema (`draft.rs:112-141`) and `normalise` (`draft.rs:144-226`) accept optional line keys `catalog_item_id` (uuid, checked to be an active item of the entity in `facts`) and `tax_reason` (≤ 500 characters). `tax_code` stays optional.
- `fact_keys` (`draft.rs:102-104`) adds `tax_override` and `tax_item_chosen`. `facts` (`draft.rs:228-340`) runs `determine::for_draft` read-only in its existing read transaction; it sets `tax_override: true` when any line settles as `OVERRIDE`, `tax_item_chosen: true` when any line carries an AI-supplied item, and computes `calculated` (hence the `amount` fact at `draft.rs:335` and the readable preview at `:264-284`) from the settled codes. An override without a reason is refused at staging with the sentence a person sees. `display` (approver-only) gains per line "Tax set from item and place of supply: GST18 (9% CGST + 9% SGST)", "Item chosen by the assistant: Consulting (gst-18)", or "Changed from GST18 to GST5: <reason>".
- `exec` (`draft.rs:344-420`) forwards `catalog_item_id` and `tax_reason` into `LineTaxIntent`.
- Reach decisions unchanged (`reach/decisions.rs:78-81`: draft `Offer`, issue `Always`, update `Planned`). Presets (`finance/copilot/presets.rs:54-`) allow only journals, so a draft waits for a person; a custom policy can hold drafts with `fact_eq tax_override true` or `fact_eq tax_item_chosen true`. `act_gate::command_facts` (`act_gate.rs:788-803`) merges declared facts with base facts winning.

## Reads

- `commercial/preview_totals` (`api/v2/suite/reads.rs:851-901`) adds per line `tax_source`, `determined_tax_code`, `tax_reason`, `place_of_supply`, `supply`, `jurisdiction`, `candidates` (code, name, rates in words), `other_codes` (3.4), and `stale` (re-determined now, with the draft's tax date, gives a different outcome), plus the header's place of supply, its source, the tax date and whether determination is engaged. `drafts::preview` (`drafts.rs:233-271`) loads codes through `load_tax_code_settled`. Same `DOC_READ` gate (`reads.rs:799`).
- `tax/report` (above).

## Web (`apps/web/src/features/`)

Shared spec applies (`/Users/jai/.agents/DESIGN.md`, `/Users/jai/.agents/skills/frontend-design-spec/SKILL.md`): warm neutral tokens, the one terracotta accent, Radix-based primitives from `@finops/ui/primitives` (`Dialog`, `Select`, `Button`, `Badge`, `InlineError`, `Skeleton`, `packages/ui/src/primitives/index.ts:7-26`), Lucide icons at stroke 1.5, no colour-only status, tabular numerals, sentence-case copy, 375/1280 light/dark screenshots.

- `suite/lineTax.ts` (pure): `taxSourceLabel(source)`, `refusalSentence(token)` for every token in sections 3 and 4 (`tax_unresolved:2,3` gives "Lines 2 and 3 need a tax code before you can issue."; `tax_determination_changed:2:GST18:IGST18:2025-08-14` gives "Line 2's tax for 14 Aug 2025 is IGST 18%, not CGST 9% + SGST 9%. Review the tax for that date before issuing."), `ratesInWords(components)`.
- `suite/LineTaxSection.tsx`: a list of lines with description, code and rates (tabular), and the source as icon plus text: `Check` "Set from item and place of supply", `PencilLine` "Changed by you" with the reason, `CircleAlert` "Choose a tax code for this line", `Minus` "No tax" with reason, `Undo2` "Same as the original document". `NOT_DETERMINED` lines show the code only. One ghost `Change` button per line (not on `ORIGINAL` lines unless overriding). Loading uses `Skeleton` in the final layout; an error uses `InlineError` with "Try again".
- `suite/TaxChoiceDialog.tsx`: Radix dialog; `Select` with the determined code first ("Recommended"), other candidates, other available codes, then "No tax"; a reason field (label above, helper, error below) shown and required when the choice differs from the determined outcome; one primary button "Save"; Esc closes. Saving sends `commercial.document.update` with the full line set, preserving each line's `source_line_ref`, and the draft's `expected_version`.
- `suite/PlaceOfSupplyRow.tsx` (India workspaces): "Place of supply: Maharashtra (27), from the shipping address" with `Change` (state list `GST_STATES`, "Outside India", required reason). `suite/TaxDateRow.tsx`: "Tax worked out for 19 Nov 2026" with `Change` (date field); both send header-only updates.
- `money-in/InvoiceReviewPage.tsx` mounts the section and rows above the totals (`InvoiceReviewPage.tsx:222`). The bill review page (`money-out/BillReviewPage.tsx:72`) mounts them editable until the bill is registered, then read-only with "This bill is registered. To change its tax, cancel it and enter it again."
- Issue and post error handling maps tokens through `refusalSentence` with the action: "Choose a tax code"; "Review tax for <date>" (sets the tax date to the issue date, then shows the new outcome).
- `items/itemModel.ts:13-23` adds `gst-0`, `gst-5`, `gst-18`, `gst-40` to suggestions for an India workspace.
- `tax/TaxRegistrations.tsx:255-256` (slice 9): the Upgrade confirmation shows the newer version's notes and the accounts it creates.
- `packages/api-client`: line types gain `tax_choice`, `tax_reason`; draft types gain `tax_date`, `place_of_supply`; the preview type gains the new fields; `tax-v2.ts` gains `taxReport`.

## Mobile (`apps/mobile`)

- `src/screens/money/InvoiceReviewScreen.tsx` shows each line's tax and source in text from the extended preview (via `src/screens/money/api.ts`); an unresolved line shows the candidates as a native choice list from `@finops/ui-native`; choosing one sends `commercial.document.update` (`MANUAL`, no reason needed). Other refusals are explained in words with "Open this invoice on the web to change it." Override, place of supply and tax date are web-only (owner decision 11).

## Correctness properties

Each property maps to exactly one property-based test (≥ 100 generated cases, deadline-free proptest for Rust, fast-check for TypeScript; a table-driven test over the exhaustive domain where the domain is finite), whose docstring cites "Property N … Validates: Requirements X.Y".

- **Property 1: Stamp fidelity.** For any issued document, every `commercial_line_taxes` row's `jurisdiction`, `registration_id`, `tax_code_id`, `pack_id` and `pack_version` equal the `tax_codes` row used at issue, and every journal tax line's metadata carries the same values as its line-tax row, with an explicit `reverses`. Validates: Requirements 5.1, 5.3.
- **Property 2: Jurisdiction width.** Any registration jurisdiction id of up to 63 characters (including `US-CA` and every bundled jurisdiction) is stored and read back unchanged on a line-tax row. Validates: Requirements 5.2.
- **Property 3: Forward-only migration.** For a generated set of issued and draft documents written into a schema migrated to the step before this migration (rows inserted with raw SQL in the old column set), a fingerprint of every row of `commercial_lines_v2`, `commercial_line_taxes`, `commercial_headers_v2` and `book_journal_lines` is identical after applying this migration, and those issued documents still void and correct and those drafts still issue with their stored codes. Validates: Requirements 5.6, 2.10.
- **Property 4: Report reconciles with document tax.** For any generated sequence of invoices, bills, credit notes, debit notes and voids (including notes and invoices posted with the pre-phase metadata shape and voided after it), in functional and foreign currencies, under one or two registrations, and any date range, the report's collected and paid tax per registration equal the expected values of requirement 7.4 exactly to 1e-4, and the jurisdiction filter partitions the rows. Validates: Requirements 7.2, 7.3, 7.4, 5.5.
- **Property 5: Input account selection.** For any code, base amount and tax source, applying it in the `INPUT` direction posts each component to its input account when one is declared and the source is neither legacy nor `ORIGINAL`, and to its own account otherwise; `OUTPUT` never uses the input account; amounts equal the `OUTPUT` amounts exactly. Validates: Requirements 6.3, 2.10.
- **Property 6: Pack round trip with input roles.** For every valid generated descriptor with input roles, export then assemble returns the same templates including `input_account_role`; an undeclared or non-`ASSET` input role is rejected with a named reason; every bundled `2026.2.0` pack validates and materializes identically from the compiled and runtime forms; `declares_rate_selection` is true for `in-gst 2026.2.0` and false for every other bundled descriptor. Validates: Requirements 6.1, 6.2, 6.4, 6.6.
- **Property 7: Determination is a function.** For any document facts, each line's outcome is independent of line order and of the other lines, and two runs over the same facts, registrations and tax date give identical outcomes and `tax_determination` records. Validates: Requirements 2.7, 1.9.
- **Property 8: Item category only narrows.** For any facts with direction, party treatment and place of supply held fixed, learning a line's item category never adds a candidate: the candidate set after is a subset of the set before, so a `DETERMINED` line stays the same code and an `UNRESOLVED` line may become `DETERMINED`. Validates: Requirements 1.4, 2.1.
- **Property 9: India slab completeness.** Under a determining `in-gst 2026.2.0` registration with a valid home GSTIN: for every slab category, intra- and inter-state supply and every date on which that slab is in force, determination gives exactly one code whose components are CGST + SGST at half the slab each (intra) or IGST at the slab (inter); on a date outside the slab's window it gives `UNRESOLVED` with `no_candidate`; for every category (including unknown) and every date, an `OUTPUT` export or SEZ supply gives `EXP0`. Validates: Requirements 2.2, 2.6, 2.8.
- **Property 10: Place-of-supply and scope precedence.** For any generated party (treatment, GSTIN or none, any subset of address kinds with or without recognisable regions, any country) and any line (goods, service, no item) in either direction, `place_of_supply` returns the first known source in the order of requirement 1.6, records which source it used, returns unknown rather than guessing, and an `INPUT` line from an `unregistered`, `composition`, `sez`, `overseas` or foreign party is `NOT_TAXABLE` with the matching reason. Validates: Requirements 1.6, 1.7, 2.5, 3.7.
- **Property 11: Choice settlement.** For every cell of the settlement table, every carry kind and any reason (absent, blank, 1 to 500 characters, longer), `settle` gives the table's source, refuses an `OVERRIDE` without a valid reason and a non-allowed `MANUAL` code, and the audit notes of a command that drafts two documents list exactly the `OVERRIDE` and `MANUAL` lines of each under its own key. Validates: Requirements 3.2, 3.3, 3.4, 3.6, 2.11.
- **Property 12: Issue re-check is fail-closed, leaves nothing, and converges.** For any draft whose determining facts (party treatment, address, GSTIN, item category, registration state) or whose issue date relative to its tax date change after it was saved, issue is refused with `tax_determination_changed` exactly when the outcome changed, a refused issue leaves the series counter, snapshots, journals, line-tax rows and open items unchanged, and after setting the draft's tax date to the refused issue date (facts otherwise unchanged) the next issue on that date is not refused for that reason. Validates: Requirements 4.1, 4.2, 4.6, 1.8, 3.9.
- **Property 13: Unresolved never posts or registers.** For any draft with at least one `UNRESOLVED` line, issue and `payables.bill.register` are refused; after an explicit `NO_TAX` or allowed code choice, the same draft issues and its tax equals the calculator's output for the chosen codes. Validates: Requirements 4.3, 4.7, 3.4.
- **Property 14: Corrections mirror the original.** For any issued document, any later pack upgrade (including one that adds input accounts) and any rate-window end, a credit or debit note (lines mirrored by default or supplied with `source_line_ref`, and after any later update), a void and a cancel-and-replace carry the original's codes with source `ORIGINAL`, post every tax component to the same account and rate as the original's line-tax rows, are never re-determined, and issue regardless of the codes' windows. Validates: Requirements 2.9, 4.5, 6.7.
- **Property 15: Exact money end to end.** For any issued document in any currency, the sum of its line-tax `tax_amount` equals the header's `tax_total`, the sum of its line-tax `book_tax_amount` equals the sum of its journal tax lines, and every amount renders as a 4-decimal string from `format_money`. Validates: Requirements 5.1, 5.3, 7.1.
- **Property 16: Tenant isolation.** A party, item, registration or code created in one tenant is never read by determination or by the tax report of another tenant, and determination in a tenant with no registrations is `NOT_DETERMINED` even when another tenant has a determining registration. Validates: Requirements 9.1, 1.2.
- **Property 17: AI tax choices are visible and gated.** For any AI draft-tool payload, the staged write carries `tax_override: true` exactly when some line settles as `OVERRIDE` and `tax_item_chosen: true` exactly when some line carries an AI-supplied item; its `amount` fact equals the gross from the settled codes; an override without a reason is refused at staging; and no tool path issues the draft. Validates: Requirements 3.8.
- **Property 18: Web refusals and sources read as sentences.** For every refusal token of sections 3 and 4 (with generated ordinals, codes and dates) and every tax source, `refusalSentence` and `taxSourceLabel` return a non-empty sentence naming the line(s), and the rendered `LineTaxSection` shows text and an icon for every source. Validates: Requirements 8.1, 8.2, 8.5.
- **Property 19: Mobile refusals and sources read as sentences.** The same as Property 18 for the mobile mapping and `InvoiceReviewScreen`. Validates: Requirements 8.4, 8.5.
- **Property 20: Non-determining tenants are unchanged.** For any tenant with no registration, or only non-determining registrations (including every bundled `2026.2.0` pack except `in-gst`, and `in-gst 2026.1.0`), and any document with or without explicit codes, the draft, issue, line computed columns, line-tax amounts and journal lines equal those of the pre-phase code path apart from the new stamp columns and metadata keys, and no refusal of sections 3 or 4 occurs. Validates: Requirements 1.2, 6.4, 6.6.
- **Property 21: Derived drafts keep working.** Under a determining registration, for any quote (with generated line sources and reasons), recurring template and expense claim, `receivables.quote.convert`, recurring occurrence drafting and claim posting succeed, the converted invoice's lines carry the quote lines' choices (with a source label where a reason was needed), and claim bill lines are `MANUAL` with the claim's codes. Validates: Requirements 1.1, 2.11.

The "no `f32`/`f64` on the money path" check is a gate step (`rg -n '\bf(32|64)\b'` over the touched modules returns nothing), not a property.

## Testing layout

- Pure Rust (default suite): P5, P6, P7, P8, P9, P10, P11 in `tax::pack::tests`, `tax::provider::tests`, `tax::store::tests` and `finance::commercial::documents::determine::tests`.
- Private Postgres (the sandbox path of `tests/tax_runtime_packs_db.rs` and `tests/party_item_data_db.rs`, `LEDGERMIND_TEST_PG_HOST`): new `tests/tax_determination_db.rs` for P1, P2, P3, P4, P12, P13, P14, P15, P16, P20, P21, sharing case bodies with the container suite.
- P3 harness: a fresh schema in an outer transaction whose first statement is `SET LOCAL search_path TO "<schema>", public`; `tenant_template_migration::Migrator::up(&tx, Some(k))` where `k` is this migration's index in `Migrator::migrations()` (the provisioner applies all with `None`, `apps/core/src/db/provisioner.rs:28`); generated pre-migration documents inserted with raw SQL in the migration-125 column set (the kernel cannot write the old shape); fingerprint; `Migrator::up(&tx, Some(1))`; fingerprint again; then void, correct and issue through the kernel.
- Determining-pack fixture (slices 4 to 8): tests install the candidate `in-gst 2026.2.0` descriptor from `apps/core/tests/fixtures/in-gst-2026.2.0.json` through `extensions::install::install_reviewed_pack_tx` (`apps/core/src/finance/extensions/install.rs:38`), then upgrade the registration. Slice 9 moves the file to `tax/packs/in-gst.json` and deletes the fixture.
- Container suite (testcontainers, real Postgres, fail-closed Docker probe): new `tests-container/tests/tax_determination.rs` with the same cases plus the end-to-end acceptance: enable `in-gst` with a Maharashtra GSTIN at `2026.2.0`, a Maharashtra and a Karnataka customer, an item in `gst-18`, one invoice to each with no tax code chosen (CGST 9 + SGST 9 and IGST 18 rows and journal lines stamped with the registration), a USD export invoice (EXP0, book amounts in INR), a bill from a Karnataka supplier posting IGST to `1430`, a debit note on a bill posted before the upgrade reversing on the payable account, a credit note and a void, and the report per registration matching the line-tax book sums to the paisa. Existing `finance_documents.rs`, `finance_payables.rs`, `finance_receivables.rs`, `finance_expenses.rs` and `finance_projects.rs` container suites stay green unchanged (P20).
- AI: container cases in `tests-container/tests/finance_copilot_reach_tools.rs` for P17, and scripted cases in `tests-container/tests/copilot_evals.rs::cases()` for a draft that determines, one that overrides, one that chooses an item and one left unresolved.
- Surface: `api::v2::reach_coverage` unchanged (no new command); the capabilities inventory test counts one more read (`tax/report`).
- Web: `lineTax.ts` property test (P18) and component tests for every state of `LineTaxSection`, `TaxChoiceDialog`, `PlaceOfSupplyRow`, `TaxDateRow`, invoice and bill review (including the registered-bill read-only state); lint at zero warnings, `tsc`, Prettier; token check `rg -n '#[0-9a-fA-F]{3,8}\b|-\[(#|\d)[^\]]*\]' src --glob '!*.css'` returns nothing; screenshots at 375px and 1280px, light and dark.
- Mobile: P19, `npx tsc --noEmit`, `npx jest`, `npx expo export --platform android`.
- Regression: golden parity, `schema_diff.rs`, the 5a/5b tax suites, and the documents, receivables, payables, expenses and projects container suites.

## Slice plan

Each slice is one pull request off `main`, mergeable in order, and leaves the product working: until slice 9 no bundled pack is determining, so every production tenant is `NOT_DETERMINED` and behaves as today (P20), while the engine is exercised against the fixture pack. Local gate before every push (clippy both manifests with `-D warnings`, counted default suite, DB cases on a private Postgres, container suite via `scripts/run-suite-counted.py`, web/mobile checks where touched). One cargo process at a time; `CARGO_INCREMENTAL=0`.

### Slice 1: schema and provenance stamping

- Scope: 5.1 (columns that need no determination: jurisdiction, registration, code id, pack, version, direction, HSN/SAC and category from the line's item, tax source, book amount and currency), 5.2, 5.3, 5.5, 5.6, 7.3 (explicit marker and mirror rule).
- Files: new migration `m2026MMDD_000NNN_document_tax_determination.{rs,sql}` and its registration in `migrations/tenant_template/src/lib.rs`; `documents/rows.rs` (`insert_line_tax`, `list_lines`, `insert_line`), `documents/types.rs` (`LineTax`, `DocumentLine`), `documents/issue.rs` (step 7 stamping with the pure FX conversion, snapshot keys), `documents/posting.rs` (`tax_line_meta`, explicit `reverses`, `effective_reverses`, mirror). New lines are written `NOT_DETERMINED` (reason `no_determining_registration`).
- Migrations: the one above (all columns, so later slices add no schema).
- Tests: P1, P2, P3, P15 (DB and container); existing suites green unchanged.

### Slice 2: tax report sign, jurisdiction and v2 read

- Scope: 7.1 to 7.4.
- Files: `tax/service.rs` (`tax_report_tx`, signed sub-select, jurisdiction), `api/v2/tax.rs` (`READS`, route, handler), `packages/api-client/src/tax-v2.ts`.
- Tests: P4; Copilot report tool regression; capabilities inventory count.

### Slice 3: pack model and input accounts (no bundled pack change)

- Scope: 6.1 to 6.3.
- Files: `tax/pack.rs` (`input_account_role`, validation, materialize, `declares_rate_selection`), `tax/types.rs`, `tax/store.rs` tests, `tax/service.rs` (`expand_taxed_entry`), `documents/tax.rs` (`load_tax_code_settled` without `ORIGINAL` yet: direction substitution for non-legacy lines), `documents/issue.rs` and `drafts.rs` (load by source and direction).
- Tests: P5, P6 (generated descriptors; bundled packs unchanged), 5a P1/P3 extended; DB/container with a test pack declaring input roles: a bill posts input tax to the input account; a legacy draft bill does not.

### Slice 4a: resolver split, provider rules and the pure core

- Scope: 1.3 to 1.7, 2.1 to 2.3, 2.5 to 2.8 (pure parts).
- Files: `tax/registrations.rs` (`Resolver`, `resolve_for`, `outside_scope_for`, `determining`), `tax/provider.rs` (`outside_scope`, OUTPUT-only SEZ export, India input rules), new `documents/determine.rs` (pure `place_of_supply`, `narrow`, `settle`, types), `apps/core/tests/fixtures/in-gst-2026.2.0.json`.
- Tests: P7, P8, P9, P10, P11 (unit proptests against the fixture descriptor); the `tax/resolve` read and Copilot `resolve_tax` regression (shape unchanged; SEZ on OUTPUT now classifies as export).

### Slice 4b: determination on every draft path

- Scope: 1.1, 1.2, 1.8, 1.9, 2.4, 2.9 to 2.11, 3.1 to 3.7, 3.9, 9.1, 9.2.
- Files: `documents/determine.rs` (`load_document_facts`, `for_draft`, header-only re-settle), `documents/types.rs` (`LineTaxIntent`, `HeaderTaxIntent`), `documents/drafts.rs`, `documents/corrections.rs` (`insert_draft_line` settled argument, `ORIGINAL` by `source_line_ref`, tax date on correct and cancel-replace), `documents/tax.rs` (`ORIGINAL` components from the original's line-tax rows), `documents/rows.rs` (`insert_header_draft` and `update_draft_header` detail, in-place tax column update), `documents/service.rs` (`draft_payload`), `api/v2/specs.rs` (decoders and literals), `api/v2/suite/reads.rs` (`preview_totals` fields), `receivables/conversions.rs`, `projects/recurring.rs`, `expenses/claims.rs`, `copilot/reach/tools/draft.rs` (literal only: `tax: Default::default()`), `packages/api-client` types.
- Tests: P14, P16, P20, P21 (DB and container); drafts for intra, inter, export, SEZ, unregistered-supplier bill, overseas-supplier bill, unknown category, override without and with reason, POS override on create and via header-only update, tax date change.

### Slice 5: issue enforcement, registration refusal and snapshot

- Scope: 4.1 to 4.7, 5.1 (supply, place of supply, tax source from determination), 5.4, 3.6 (issue note).
- Files: `documents/issue.rs` (step 2b, snapshot, audit note), `documents/determine.rs` (`verify_for_issue`, `refuse_unresolved`), `documents/posting.rs` (stamps from determination), `payables/bills.rs` (register refusal).
- Tests: P12, P13; container acceptance against the fixture pack; all existing suites green unchanged (production tenants are not determining).

### Slice 6: AI draft tools

- Scope: 3.8.
- Files: `finance/copilot/reach/tools/draft.rs`, tool catalog regeneration (`reach/catalog.txt`), eval cases.
- Tests: P17; container reach-tool cases; `copilot_evals.rs` cases.

### Slice 7: web review, choice, place of supply and tax date

- Scope: 8.1, 8.2, 8.3, 8.5 (web).
- Files: `apps/web/src/features/suite/{lineTax.ts,LineTaxSection.tsx,TaxChoiceDialog.tsx,PlaceOfSupplyRow.tsx,TaxDateRow.tsx}`, `money-in/InvoiceReviewPage.tsx`, `money-out/BillReviewPage.tsx`, issue/post error mapping, `items/itemModel.ts`, tests beside each.
- Tests: P18, component tests for every state, lint/tsc/Prettier, token check, screenshots 375/1280 light/dark incl. dialogs, against a local stack with the fixture pack installed.

### Slice 8: mobile display and candidate choice

- Scope: 8.4, 8.5 (mobile).
- Files: `apps/mobile/src/screens/money/{InvoiceReviewScreen.tsx,api.ts}`, a line-tax list component, refusal mapping.
- Tests: P19, jest, tsc, Expo export.

### Slice 9: bundle `in-gst 2026.2.0` (turns determination on)

- Scope: 6.4, 6.5, 8.6.
- Files: `tax/packs/in-gst.json` (from the fixture), delete the fixture and point tests at the bundle, web `tax/TaxRegistrations.tsx` upgrade dialog.
- Tests: P6 and P9 against the bundle; bundled parity; DB/container: upgrade a `2026.1.0` registration (input accounts 1410/1420/1430 created; determination engaged; a bill posted before the upgrade unchanged and its debit note reversing on the payable account); a `2026.1.0` registration not upgraded stays `NOT_DETERMINED` (P20).

### Slice 10: other bundled pack revisions

- Scope: 6.6.
- Files: `tax/packs/{eu-vat,uk-vat,gcc-vat,au-nz-gst,us-sales-tax}.json`.
- Tests: P6 per pack; bundled parity; container: `uk-vat` upgrade then a bill's VAT on 1400 with lines still `NOT_DETERMINED` and explicit codes honoured; a `us-sales-tax` registration resolves no `INPUT` candidates and an explicit code on a bill still posts as today; P20 for each.

### Slice 11: verification and roadmap bookkeeping

- Scope: the full gate and the end-to-end browser scenario on a local stack: new India workspace, GSTIN in Maharashtra, item `gst-18`, invoices to Maharashtra and Karnataka customers with no tax code chosen, a backdated invoice across the 22 September 2025 window resolved through "Review tax for <date>", a bill from a Karnataka supplier, a credit note, then the `tax/report` read per registration matching line-tax sums to the paisa; screenshots of the review screens. Tick tasks, update the roadmap's Phase 5 progress, record results in the progress log.

## Owner decisions (defaults taken)

Each default is the safer option; each can be changed later without a migration.

1. **Unresolved lines block issue and bill registration, only under a determining registration.** A registered India business never issues an untaxed line by accident; "No tax" is an explicit, recorded choice. Tenants without a determining registration keep today's behaviour. Alternative: issue untaxed as today.
2. **A changed determination blocks issue** instead of silently switching codes between review and posting; the person reviews the new tax for the issue date. Alternative: auto-apply the new outcome and note it.
3. **Overrides need a written reason (1 to 500 characters)**, including from API clients; the place-of-supply override also needs one. Derived drafts supply a system reason naming their source instead of failing.
4. **The Indian rate comes from the item's slab category** (`gst-0`, `gst-5`, `gst-18`, `gst-40`, legacy `gst-12`/`gst-28`, `nil-rated`/`exempt` as 0%). HSN-to-rate lookup and AI classification wait for 5d. Items with a generic category or none stay unresolved until a person picks.
5. **Simplified place-of-supply rules** (requirement 1.6): goods by shipping address, services by the recipient's GSTIN or address, unregistered recipients of services with no address at the supplier's state, SEZ recipients zero-rated under LUT, purchases from unregistered or composition suppliers carry no GST. Special place-of-supply rules and reverse charge are 5d.
6. **Separate input credit accounts for India** (`1410`/`1420`/`1430`, ASSET), one recoverable account (`1400`) for the VAT/GST packs, US sales tax output-only. Packs without input roles keep the single control-account model.
7. **No automatic upgrade, and one upgrade turns on both India changes.** Registrations stay on their version until a person clicks Upgrade; until then nothing changes. The upgrade dialog names both changes (rate from category, separate input accounts). Upgrading to only one of them needs a target-version upgrade, deferred.
8. **No reclassification of history.** Input tax already posted to payable accounts stays where it is; corrections of those bills reverse on the payable account; a person may post a reclassification journal.
9. **Tax date:** a draft is determined for its stored tax date, else today (UTC); issue re-checks with the issue date; the refusal offers to set the tax date to the issue date. Draft-and-issue commands store the issue date as the tax date.
10. **The report's sign fix applies read-side to history** for non-zero tax lines (a reversal inferred from the posting side), so existing credit notes and voids stop inflating collected tax in the Copilot report. Zero-rated reversals posted before this phase cannot be told apart and keep their old (positive) base.
11. **Mobile is display plus candidate choice.** Override with reason, place-of-supply and tax-date changes are web-only until Phase 3 mobile parity.
12. **One determining registration per entity.** Only the India registration determines; codes of other registrations are offered for manual choice. No "primary registration" setting is introduced.
13. **Legacy drafts** saved before the migration issue exactly as before (no determination, no new refusal, no input-account substitution).
14. **AI drafts may pass an item and an override reason;** an override sets `tax_override`, an AI-chosen item sets `tax_item_chosen`. No preset changes: drafts already wait for a person under both presets, and issue stays a person's action.
15. **No new table for override audit:** per-document uow audit notes, the frozen line columns and the issued snapshot carry it.
16. **Imports and SEZ purchases carry no document GST** in 5c (`NOT_TAXABLE`, `import_outside_document_tax`); a person may override with a reason. Proper import and reverse-charge treatment is 5d.
17. **Expense-claim bills are source-attested:** their lines keep the claim's codes as `MANUAL` with the claim reference, never determined against the employee or card provider.
18. **A registered bill's tax is fixed:** change it by cancelling and re-entering the bill.
19. **Determination is India-only in this phase** (the only pack with category rules); other tenants are `NOT_DETERMINED` and keep explicit codes.

## Deferred (and why)

See requirements "Out of scope". In short: reverse charge, imports, TDS/TCS, credit eligibility, e-invoice and e-way bill, HSN classification (5d); returns from the books, liability and filing calendar (5e); AI tax operator (5f); non-India determination (no category rules in those packs); separate upgrades for categories and input accounts (target-version upgrade); tax changes on registered bills (payables change); US local rates and nexus (outside India-first scope); multi-GSTIN registrations (registration model change); mobile override (Phase 3); composing-time live determination (follow-up read); credit notes on retired codes (no code is retired in this phase).

## Rejected alternatives

- Changing `commercial_header_guard` to freeze typed place-of-supply columns: fixtures rerun the old guard (finding 8) and header `detail` is already frozen.
- A `document_tax_overrides` table: duplicates the uow audit row and would add to `schema_diff.rs`'s pinned table list.
- Mapping input tax to the book's `TAX_RECEIVABLE` role for every pack: one receivable account cannot separate CGST, SGST and IGST credit; pack-declared input roles can.
- Re-signing amounts in the posted journal for credit notes: rewrites posting conventions the void mirror and FX carry depend on; the report reads the sign instead.
- Re-determining correction lines against current codes: after an upgrade it would reverse tax on accounts the original never posted to (review items 7 and 22).
- Two `in-gst` revisions to decouple categories from input accounts: `upgrade_tx` moves to the latest version, so they would still land together (review items 3 and 21).
