# E08 — Accounting-profile review inventory

§25 acceptance requires the inventory to state which accounting profiles are
**activated with evidence** and which are **explicitly DISABLED pending
review** — disabled, not faked or silently approximated. Verified by reading
the enforcement tests on `finance-os/integration` @ `eba66e9`, not by trusting
lane prose.

## Activation model (verified in code)

| Domain | Mechanism | Enforcement evidence |
|--------|-----------|----------------------|
| Lease profiles | `fa_lease_profiles.status` starts **DISABLED by construction** for every created profile — including implemented adapters. Enable requires a **bound APPROVED approval** (`assets.lease.profile.enable`) + review binding (`review_evidence_ref`, `review_digest`). | `finance_schedules.rs::unreviewed_lease_profile_reports_disabled` — both `STRAIGHTLINE` and `IFRS16_FINANCE` rows assert `status = 'DISABLED'` after create; lease activation on the disabled profile → `FEATURE_UNAVAILABLE`/`lease_profile_disabled` |
| Lease adapters | Adapter registry is closed. An unimplemented adapter can never be approved into existence. | same test — `IFRS16_FINANCE` enable under a *valid bound approval* still → `FEATURE_UNAVAILABLE`/`adapter_not_implemented` |
| Revenue recognition profiles | Closed profile vocabulary. `STRAIGHT_LINE_MONTHLY` is the activated bounded profile; any other name is rejected at create/modify. | `finance_revenue.rs::unbounded_profile_reports_unavailable` — `USAGE_METERED` contract create → `FEATURE_UNAVAILABLE`; unknown modification kind `ROLLUP` → `FEATURE_UNAVAILABLE` |
| Asset depreciation methods | Closed method vocabulary; unbounded methods denied, not approximated. | `finance_schedules.rs::capability_and_scope_denied` — `DECLINING_BALANCE` register → `FEATURE_UNAVAILABLE` |
| Consolidation ownership | `ownership_pct` bounded to full consolidation. | `finance_consolidation.rs::minority_ownership_is_unsupported` — 60% member_add → `FEATURE_UNAVAILABLE` |
| FX rate provenance | Rates exist only as digest-pinned FEED/MANUAL versions; MANUAL publish is an authorized command. | `finance_fx.rs` suite — missing → RATE_REQUIRED; same-currency → FORBIDDEN; `finance_intercompany.rs::foreign_functional_counterpart_books_through_bound_rate` — manual rate published by approver ctx, `rate_version_id` stored on the counterpart row |

## Activated profiles (with evidence)

| Profile | Status | Activation evidence |
|---------|--------|---------------------|
| Lease `OPERATING_STRAIGHTLINE` (adapter `STRAIGHTLINE`) | DISABLED at create → ENABLED after bound approval + review binding; then materializes and posts | `unreviewed_lease_profile_reports_disabled`: enable commits → `status='ENABLED'` → `activate_lease` posts 4 occurrences (journal_count 4) |
| Rev-rec `STRAIGHT_LINE_MONTHLY` | ACTIVE — the only accepted recognition profile | `finance_revenue.rs` happy-path tests (e.g. `annual_invoice_defers_revenue`, `position_reconciles_at_every_step`, `modification_writes_new_version`) all run on it |
| Book treatment kinds `MIRROR` / `REMAP` / `ADJUST` | ACTIVE via versioned `book_treatment_maps` (one ACTIVE per entity+source_kind) | `finance_multibook.rs::batch_posts_all_books_atomically` (MIRROR+REMAP), `adjust_leg_uses_book_lines` (ADJUST) |
| Elimination rule (reviewed) | DRAFT → reviewable only by a *different* actor → ACTIVE | `finance_consolidation.rs::unreviewed_rule_blocks_and_self_review_denied` (self-review refused) + `complete_run_…` (reviewed rule eliminates) |
| Full (100%) consolidation membership | Supported | `finance_consolidation.rs::complete_run_…`, `eur_subsidiary_translates_at_pinned_rate` |

## Explicitly DISABLED / unavailable pending review

| Profile / capability | State | Evidence it is disabled, not faked |
|----------------------|-------|------------------------------------|
| Leases beyond gated fixtures (`IFRS16_FINANCE`, any unimplemented adapter) | **DISABLED** — cannot be enabled even with bound approval | `unreviewed_lease_profile_reports_disabled` → `adapter_not_implemented` |
| Any newly created lease profile | **DISABLED at birth** — review+approval required before any schedule materializes | same test — both profiles `status='DISABLED'`; activation `lease_profile_disabled` |
| Complex rev-rec (`USAGE_METERED`, or any profile ≠ `STRAIGHT_LINE_MONTHLY`) | **UNAVAILABLE** at contract create and at modify | `unbounded_profile_reports_unavailable` → `FEATURE_UNAVAILABLE` (both sites) |
| Unknown modification kinds (`ROLLUP`, etc.) | **UNAVAILABLE** | same test → `FEATURE_UNAVAILABLE` |
| Asset methods outside the bounded set (`DECLINING_BALANCE` and any unreviewed method) | **UNAVAILABLE** | `capability_and_scope_denied` → `FEATURE_UNAVAILABLE` |
| Minority interest / NCI (`ownership_pct < 100`) | **UNSUPPORTED** by policy | `minority_ownership_is_unsupported` → `FEATURE_UNAVAILABLE` |
| Unreviewed elimination rules | **BLOCKED** (DRAFT never fires; self-review refused) | `unreviewed_rule_blocks_and_self_review_denied` → `elimination_rule_missing` |
| Equity-translation methods beyond pinned bound rates | **NOT PRESENT as a profile** — translation only ever runs through a bound `rate_version_id` the group pins | `eur_subsidiary_translates_at_pinned_rate` — no current/closing-rate-method machinery exists to enable; a run without pinned rates degrades to RATE_REQUIRED-style blockers, never an inferred method |
| Same-currency "conversion" | **FORBIDDEN** (would be a silent 1:1) | `replay_binds_stored_version_not_today` → FORBIDDEN |
| Book opening by unreviewed balance copy | **ABSENT by construction** — `books.initialize` accepts only `DECLARED_OPENING` under bound approval; no balance-copy command exists | `initialize_uses_declared_opening` + `initialize_denied_without_bound_approval` |

## Notes for the controller

- The disabled-by-default lease model is the strongest signal in the wave:
  approval *cannot* conjure missing code (`adapter_not_implemented` outranks
  the approval check), and *no* profile is ever ACTIVE without review.
- Every `FEATURE_UNAVAILABLE`/`FORBIDDEN`/`RATE_REQUIRED` outcome above is
  asserted on real DB state in the cited test — none is a docstring claim.
- This inventory is a mechanical review record. Per §14 preamble and the
  work-package rules, it is **not** a certification of IFRS/GAAP/statutory
  correctness — activation decisions stay with the controller/reviewer lanes.
