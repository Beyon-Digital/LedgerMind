//! Operation authority — the service-boundary policy registry (LM-PAR-02).
//!
//! Every operation entering [`uow::execute`] is bound here to the
//! capability set the caller must hold (any-of), whether a P05 claim
//! is mandatory, the accepted contract version, and the effect kinds
//! the operation is documented to emit. An operation absent from this
//! table is rejected as `unmapped_operation` — new commands must be
//! mapped before they execute (hard-cutover: no recorded-but-
//! unauthorized work).
//!
//! Capability sets mirror what each domain service enforces at its
//! own entrypoint; the kernel re-checks at the boundary so nested
//! invocations cannot bypass a service check that was never wired.
//! `&[]` means the operation is bound by membership plus handler-
//! internal policy instead (approval-bound migration ops, workflow
//! queue ops, worker ingest ops).

/// The boundary policy for one operation.
pub struct OperationPolicy {
    /// Caller must hold at least one listed capability (`has_capability`).
    /// Empty: no static capability at the boundary — the handler itself
    /// applies approval/policy authority.
    pub capabilities: &'static [&'static str],
    /// Server-side claim policy: the envelope must carry a `claim_id`
    /// minted for this action + payload digest (the caller cannot
    /// disable it).
    pub claim_required: bool,
    /// Approval-bound authorization: an envelope carrying `approval_id`
    /// replaces the capability/claim gates with the bound approval — the
    /// UoW then verifies the approval in-tx (state, scope, unconsumed,
    /// `bound_digest == envelope.bound_artifact_digest()`) before any
    /// handler runs, so the artifact itself is the grant (§8.2,
    /// LM-PAR-02: an authorized invoice posts its constrained journal
    /// without gaining manual-post permission). The caller cannot
    /// self-select this path: only operations flagged here accept it,
    /// and a forged/unrelated approval fails closed in-tx.
    pub approval_bound: bool,
    /// Accepted contract version.
    pub contract_version: u32,
    /// Effect kinds the operation is documented to emit (observed in
    /// the domain handlers; `&[]` = not yet declared — domains complete
    /// their effect declarations during the HC03 projection cut).
    pub effects: &'static [&'static str],
}

const fn p(
    capabilities: &'static [&'static str],
    claim_required: bool,
    effects: &'static [&'static str],
) -> OperationPolicy {
    OperationPolicy {
        capabilities,
        claim_required,
        approval_bound: false,
        contract_version: 1,
        effects,
    }
}

/// `p` + approval-bound: the operation accepts an `approvals` binding as
/// its authorization (verified generically inside the UoW).
const fn pa(
    capabilities: &'static [&'static str],
    claim_required: bool,
    effects: &'static [&'static str],
) -> OperationPolicy {
    OperationPolicy {
        approval_bound: true,
        ..p(capabilities, claim_required, effects)
    }
}

/// The sorted registry — `operation` → policy.
static POLICIES: &[(&str, OperationPolicy)] = &[
    ("agent.activity.acknowledge", p(&[], false, &[])),
    ("agent.activity.undo", p(&[], false, &[])),
    ("agent.ap_specialist", p(&[], false, &[])),
    ("agent.ar_specialist", p(&[], false, &[])),
    ("agent.automation.activate", p(&[], false, &[])),
    ("agent.automation.cancel", p(&[], false, &[])),
    ("agent.automation.disable", p(&[], false, &[])),
    ("agent.automation.import", p(&["policy:manage"], false, &[])),
    (
        "agent.automation.register",
        p(&["policy:manage"], false, &[]),
    ),
    ("agent.automation.run", p(&[], false, &[])),
    ("agent.automation.suspend", p(&[], false, &[])),
    ("agent.close_assistant", p(&[], false, &[])),
    ("agent.controller_reviewer", p(&[], false, &[])),
    (
        "agent.eval.dataset.register",
        p(&["policy:manage"], false, &[]),
    ),
    ("agent.eval.run", p(&[], false, &[])),
    ("agent.eval.run.queue", p(&["policy:manage"], false, &[])),
    ("agent.memory.forget", p(&[], false, &[])),
    ("agent.memory.record", p(&[], false, &[])),
    ("agent.suggestion.reject", p(&[], false, &[])),
    ("app.simulation_run", p(&[], false, &[])),
    ("assets.asset.capitalize", p(&["journal:post"], false, &[])),
    ("assets.asset.dispose", p(&["journal:adjust"], false, &[])),
    ("assets.asset.impair", p(&["journal:adjust"], false, &[])),
    ("assets.asset.register", p(&["entity:manage"], false, &[])),
    (
        "assets.deferral.register",
        p(&["entity:manage"], false, &[]),
    ),
    ("assets.deferral.settle", p(&["journal:adjust"], false, &[])),
    ("assets.lease.activate", p(&["policy:manage"], false, &[])),
    (
        "assets.lease.profile.create",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "assets.lease.profile.enable",
        p(&["policy:manage"], false, &[]),
    ),
    ("assets.lease.register", p(&["entity:manage"], false, &[])),
    ("assets.occurrence.post", p(&["journal:post"], false, &[])),
    (
        "assets.occurrence.post_due",
        p(&["journal:post"], false, &[]),
    ),
    ("assets.schedule.revise", p(&["journal:adjust"], false, &[])),
    ("bank.statement_line", p(&[], false, &[])),
    ("banking.account.open", p(&["bank:import"], false, &[])),
    (
        "banking.account.store_details",
        p(&["bank:import"], false, &["BANK_DETAIL_SECRET"]),
    ),
    ("banking.account.update", p(&["bank:import"], false, &[])),
    ("banking.import.commit", p(&["bank:import"], false, &[])),
    ("banking.import.parse", p(&["bank:import"], false, &[])),
    ("banking.import.process", p(&[], false, &[])),
    ("banking.import.stage", p(&["bank:import"], false, &[])),
    (
        "banking.line.categorize",
        p(
            &["bank:match"],
            false,
            &[
                "BOOK_JOURNAL",
                "COMMERCIAL_DOCUMENT",
                "PAYMENT_RECORD",
                "BANK_LINE",
            ],
        ),
    ),
    // The lines are categorised by their own `banking.line.categorize`
    // commands, which declare the effects.
    ("banking.rule.apply", p(&["bank:match"], false, &[])),
    (
        "banking.rule.archive",
        p(&["bank:match"], false, &["BANK_RULE"]),
    ),
    (
        "banking.rule.reorder",
        p(&["bank:match"], false, &["BANK_RULE"]),
    ),
    (
        "banking.rule.set_paused",
        p(&["bank:match"], false, &["BANK_RULE"]),
    ),
    (
        "banking.rule.upsert",
        p(&["bank:match"], false, &["BANK_RULE"]),
    ),
    ("books.adjustment.post", p(&["journal:adjust"], false, &[])),
    ("books.batch.post", p(&["journal:post"], false, &[])),
    ("books.initialize", p(&["policy:manage"], false, &[])),
    (
        "books.leg.secondary",
        p(&[], false, &["journal:0", "ledger-event:0"]),
    ),
    ("books.map.activate", p(&["policy:manage"], false, &[])),
    ("books.map.create", p(&["policy:manage"], false, &[])),
    ("books.secondary.create", p(&["entity:manage"], false, &[])),
    (
        "close.definition.activate",
        p(&["entity:manage"], false, &[]),
    ),
    ("close.definition.create", p(&["entity:manage"], false, &[])),
    ("close.definition.retire", p(&["entity:manage"], false, &[])),
    ("close.definition.revise", p(&["entity:manage"], false, &[])),
    ("close.evidence.attach", p(&["period:close"], false, &[])),
    (
        "close.fiscal_year.open",
        p(&["period:close"], false, &["FISCAL_YEAR"]),
    ),
    ("close.period.commit", p(&["period:close"], false, &[])),
    ("close.period.reopen", p(&["period:reopen"], false, &[])),
    (
        "close.period.request_reopen",
        p(&["period:reopen"], false, &["APPROVAL"]),
    ),
    ("close.readiness.evaluate", p(&["period:close"], false, &[])),
    ("close.run.open", p(&["period:close"], false, &[])),
    ("close.signoff.record", p(&["period:close"], false, &[])),
    (
        "commercial.account_role.map",
        p(&["party:write"], false, &[]),
    ),
    (
        "commercial.bank_detail.store",
        p(&["party:write"], false, &["BANK_DETAIL_SECRET"]),
    ),
    (
        "commercial.beneficiary.register",
        p(&["party:write"], false, &[]),
    ),
    (
        "commercial.beneficiary.revise",
        p(&["party:write"], false, &["WORK_ITEM"]),
    ),
    (
        "commercial.catalog.classify",
        p(&["party:write"], false, &["CATALOG_CLASSIFICATION"]),
    ),
    (
        "commercial.catalog.link_stock",
        p(&["party:write"], false, &[]),
    ),
    ("commercial.catalog.upsert", p(&["party:write"], false, &[])),
    ("commercial.contact.map", p(&["party:write"], false, &[])),
    (
        "commercial.contacts.import",
        p(&["party:write"], false, &[]),
    ),
    (
        "commercial.document.cancel_replace",
        p(&["bill:approve", "invoice:correct"], false, &[]),
    ),
    (
        "commercial.document.capture_presentation",
        p(&["invoice:issue"], false, &["DOCUMENT_PRESENTATION"]),
    ),
    (
        "commercial.document.correct",
        p(&["bill:approve", "invoice:correct"], false, &[]),
    ),
    (
        "commercial.document.discard",
        p(&["bill:draft", "invoice:draft"], false, &[]),
    ),
    (
        "commercial.document.draft",
        p(&["invoice:draft", "bill:draft"], false, &[]),
    ),
    (
        "commercial.document.fulfill",
        p(&["bill:draft", "invoice:draft"], false, &[]),
    ),
    (
        "commercial.document.issue",
        p(&["bill:post", "invoice:issue"], false, &[]),
    ),
    (
        "commercial.document.update",
        p(&["bill:draft", "invoice:draft"], false, &[]),
    ),
    (
        "commercial.document.void",
        p(&["bill:approve", "invoice:correct"], false, &[]),
    ),
    (
        "commercial.document_link.create",
        p(&["invoice:issue"], false, &["DOCUMENT_LINK"]),
    ),
    (
        "commercial.document_link.revoke",
        p(&["invoice:issue"], false, &["DOCUMENT_LINK"]),
    ),
    (
        "commercial.document_series.upsert",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "commercial.party.bulk_update",
        p(&["party:write"], false, &[]),
    ),
    ("commercial.party.create", p(&["party:write"], false, &[])),
    (
        "commercial.party.email_preference.set",
        p(&["party:write"], false, &["EMAIL_PREFERENCE"]),
    ),
    (
        "commercial.party.import_rows",
        p(&["party:write"], false, &[]),
    ),
    (
        "commercial.party.merge",
        p(&["party:write"], false, &["PARTY_ALIAS"]),
    ),
    ("commercial.party.update", p(&["party:write"], false, &[])),
    (
        "commercial.sender_profile.save",
        p(&["entity:manage"], false, &["SENDER_PROFILE"]),
    ),
    ("commercial.terms.upsert", p(&["party:write"], false, &[])),
    (
        "commercial.uom.set_gst_uqc",
        p(&["party:write"], false, &["UNIT_OF_MEASURE"]),
    ),
    (
        "consolidation.elimination_rule.create",
        p(&["entity:manage"], false, &[]),
    ),
    (
        "consolidation.elimination_rule.retire",
        p(&["entity:manage"], false, &[]),
    ),
    (
        "consolidation.elimination_rule.review",
        p(&["entity:manage"], false, &[]),
    ),
    ("consolidation.group.activate", p(&[], false, &[])),
    ("consolidation.group.archive", p(&[], false, &[])),
    (
        "consolidation.group.create",
        p(&["entity:manage"], false, &[]),
    ),
    (
        "consolidation.mapping.put",
        p(&["entity:manage"], false, &[]),
    ),
    (
        "consolidation.mapping.retire",
        p(&["entity:manage"], false, &[]),
    ),
    (
        "consolidation.member.add",
        p(&["entity:manage"], false, &[]),
    ),
    (
        "consolidation.member.remove",
        p(&["entity:manage"], false, &[]),
    ),
    (
        "consolidation.member.update",
        p(&["entity:manage"], false, &[]),
    ),
    (
        "consolidation.run.execute",
        p(&["journal:post"], false, &[]),
    ),
    (
        "controls.alerts.acknowledge",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "controls.definitions.register",
        p(&["policy:manage"], false, &[]),
    ),
    ("controls.evaluate", p(&["policy:manage"], false, &[])),
    ("controls.seed", p(&["policy:manage"], false, &[])),
    ("core.accounts.import_csv", p(&["journal:post"], false, &[])),
    ("core.accounts.upsert", p(&["journal:post"], false, &[])),
    (
        "corrections.credit.apply",
        p(&["invoice:correct", "payment:record"], false, &[]),
    ),
    (
        "corrections.credit.unwind",
        p(&["invoice:correct", "payment:record"], false, &[]),
    ),
    (
        "corrections.payment.correct",
        p(&["payment:reconcile", "payment:record"], false, &[]),
    ),
    (
        "corrections.payment.reverse",
        p(&["payment:reconcile"], false, &[]),
    ),
    (
        "corrections.refund.apply",
        p(&["payment:reconcile"], false, &[]),
    ),
    ("document_delivery.deliver", p(&[], false, &[])),
    ("document_delivery.delivered", p(&[], false, &[])),
    (
        "document_delivery.dispatch",
        p(&["bill:post", "invoice:issue"], false, &[]),
    ),
    (
        "document_delivery.requeue",
        p(&["bill:post", "invoice:issue"], false, &[]),
    ),
    (
        "evidence.append_version",
        p(&["evidence:manage"], false, &["EVIDENCE_VERSION"]),
    ),
    (
        "evidence.extract",
        p(&["evidence:manage"], false, &["EXTRACTION_JOB"]),
    ),
    (
        "evidence.inbound.route.rotate",
        p(&["evidence:manage"], false, &["INBOUND_EMAIL_ROUTE"]),
    ),
    (
        "evidence.inbound.sender.add",
        p(&["evidence:manage"], false, &["INBOUND_EMAIL_SENDER"]),
    ),
    (
        "evidence.inbound.sender.remove",
        p(&["evidence:manage"], false, &["INBOUND_EMAIL_SENDER"]),
    ),
    (
        "evidence.link",
        p(&["evidence:manage"], false, &["EVIDENCE_LINK"]),
    ),
    (
        "evidence.redact",
        p(&["evidence:manage"], false, &["EVIDENCE_LIFECYCLE"]),
    ),
    (
        "evidence.register",
        p(
            &["evidence:manage"],
            false,
            &["EVIDENCE_OBJECT", "EVIDENCE_VERSION"],
        ),
    ),
    (
        "evidence.set_hold",
        p(&["evidence:manage"], false, &["EVIDENCE_LIFECYCLE"]),
    ),
    (
        "evidence.verify_link",
        p(&["evidence:read"], false, &["EVIDENCE_LINK"]),
    ),
    ("expenses.card.clear", p(&["payment:reconcile"], false, &[])),
    ("expenses.claim.cancel", p(&["bill:draft"], false, &[])),
    ("expenses.claim.decide", p(&["bill:approve"], false, &[])),
    ("expenses.claim.post", p(&[], false, &["ar_open_items"])),
    (
        "expenses.claim.register",
        p(
            &["bill:draft"],
            false,
            &["EVIDENCE_OBJECT", "EVIDENCE_VERSION", "WORK_ITEM"],
        ),
    ),
    (
        "expenses.claim.resolve_duplicate",
        p(&["bill:draft"], false, &[]),
    ),
    (
        "expenses.claim.submit",
        p(
            &["bill:draft"],
            false,
            &["APPROVAL", "POLICY_DECISION", "WORK_ITEM"],
        ),
    ),
    ("expenses.claim.sync", p(&["payment:reconcile"], false, &[])),
    (
        "expenses.claim.void",
        p(
            &["bill:approve", "invoice:correct", "journal:adjust"],
            false,
            &[],
        ),
    ),
    (
        "expenses.policy.activate",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "expenses.policy.upsert",
        p(&["policy:manage"], false, &["POLICY_SET"]),
    ),
    (
        "extensions.config.append",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "extensions.config.review",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "extensions.packs.activate",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "extensions.packs.register",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "extensions.packs.suspend",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "extraction.record",
        p(&["evidence:manage"], false, &["EXTRACTION_RUN"]),
    ),
    (
        "extraction.review",
        p(&["evidence:manage"], false, &["EXTRACTION_RUN"]),
    ),
    (
        "fx.allocation.reverse",
        p(&["payment:reconcile"], false, &[]),
    ),
    ("fx.payment.record", p(&["payment:record"], false, &[])),
    ("fx.rates.manual", p(&["journal:adjust"], false, &[])),
    ("fx.rates.publish", p(&["policy:manage"], false, &[])),
    ("fx.receipt.record", p(&["payment:record"], false, &[])),
    ("fx.revaluation.reverse", p(&["journal:adjust"], false, &[])),
    ("fx.revaluation.run", p(&["journal:adjust"], false, &[])),
    ("fx.unapplied.apply", p(&["payment:record"], false, &[])),
    ("ic.committed.v1", p(&["journal:post"], false, &[])),
    ("ic.compensated.v1", p(&["journal:adjust"], false, &[])),
    ("ic.intent.v1", p(&["journal:post"], false, &[])),
    ("ic.reconciled.v1", p(&["payment:reconcile"], false, &[])),
    (
        "ic.rejected.v1",
        p(&["journal:post"], false, &["ar_open_items"]),
    ),
    (
        "intercompany.counterpart.accept",
        p(&["journal:post"], false, &[]),
    ),
    (
        "intercompany.counterpart.reject",
        p(&["journal:post"], false, &[]),
    ),
    (
        "intercompany.operation.commit",
        p(&["journal:post"], false, &[]),
    ),
    (
        "intercompany.operation.compensate",
        p(&["journal:adjust"], false, &[]),
    ),
    (
        "intercompany.operation.compensation_required",
        p(&["journal:adjust"], false, &[]),
    ),
    (
        "intercompany.operation.prepare",
        p(&["journal:post"], false, &[]),
    ),
    (
        "intercompany.operation.reconcile",
        p(&["payment:reconcile"], false, &[]),
    ),
    ("inventory.adjust", p(&["journal:post"], false, &[])),
    (
        "inventory.costing_policy.set",
        p(&["entity:manage"], false, &[]),
    ),
    (
        "inventory.issue",
        p(&["bill:post", "invoice:issue", "journal:post"], false, &[]),
    ),
    ("inventory.item.create", p(&["entity:manage"], false, &[])),
    ("inventory.item.update", p(&["entity:manage"], false, &[])),
    (
        "inventory.location.create",
        p(&["entity:manage"], false, &[]),
    ),
    ("inventory.receipt", p(&["journal:post"], false, &[])),
    (
        "inventory.replenishment.set",
        p(&["entity:manage"], false, &[]),
    ),
    (
        "inventory.reservation.release",
        p(&["journal:adjust"], false, &[]),
    ),
    ("inventory.reserve", p(&["journal:adjust"], false, &[])),
    (
        "inventory.source_document.register",
        p(&["entity:manage"], false, &[]),
    ),
    (
        "inventory.transfer.cancel",
        p(&["journal:adjust"], false, &[]),
    ),
    (
        "inventory.transfer.dispatch",
        p(&["journal:adjust"], false, &[]),
    ),
    (
        "inventory.transfer.receive",
        p(&["journal:adjust"], false, &[]),
    ),
    (
        "inventory.warehouse.create",
        p(&["entity:manage"], false, &[]),
    ),
    (
        "inventory.warehouse.deactivate",
        p(&["entity:manage"], false, &[]),
    ),
    ("journal.post", pa(&["journal:post"], true, &[])),
    ("journal.reverse", p(&["journal:adjust"], true, &[])),
    ("migration.activate", p(&[], false, &[])),
    ("migration.approve", p(&[], false, &[])),
    ("migration.backfill.batch", p(&[], false, &[])),
    ("migration.backup", p(&[], false, &[])),
    ("migration.expand", p(&[], false, &[])),
    ("migration.external_scan", p(&[], false, &[])),
    ("migration.open", p(&[], false, &[])),
    ("migration.postcheck", p(&[], false, &[])),
    ("migration.preflight", p(&[], false, &[])),
    ("migration.quiesce", p(&[], false, &[])),
    ("migration.rehearse_restore", p(&[], false, &[])),
    ("migration.resume", p(&[], false, &[])),
    ("migration.rollback", p(&[], false, &[])),
    ("migration.status", p(&[], false, &[])),
    ("migration.verify", p(&[], false, &[])),
    ("party.duplicate_suspect", p(&[], false, &[])),
    (
        "payables.allocation.apply",
        p(&["payment:record"], false, &[]),
    ),
    (
        "payables.allocation.reverse",
        p(&["payment:reconcile"], false, &[]),
    ),
    ("payables.bill.cancel", p(&["bill:draft"], false, &[])),
    ("payables.bill.decide", p(&["bill:approve"], false, &[])),
    (
        "payables.bill.post",
        p(&["bill:post"], false, &["ap_open_items"]),
    ),
    (
        "payables.bill.register",
        p(
            &["bill:draft"],
            false,
            &["EVIDENCE_OBJECT", "EVIDENCE_VERSION", "WORK_ITEM"],
        ),
    ),
    (
        "payables.bill.resolve_duplicate",
        p(&["bill:draft"], false, &[]),
    ),
    ("payables.bill.submit", p(&["bill:draft"], false, &[])),
    (
        "payables.open_item.close",
        p(&["payment:record"], false, &[]),
    ),
    (
        "payables.open_item.hold",
        p(&["payment:prepare"], false, &["WORK_ITEM"]),
    ),
    (
        "payables.open_item.materialize",
        p(&["bill:post"], false, &["ap_open_items"]),
    ),
    (
        "payables.open_item.release_hold",
        p(&["payment:prepare"], false, &[]),
    ),
    (
        "payables.open_item.write_off",
        p(&["journal:adjust"], false, &[]),
    ),
    ("payment.reapproval_required", p(&[], false, &[])),
    (
        "payments.allocation.reverse",
        p(&["payment:reconcile"], false, &[]),
    ),
    ("payments.approve", p(&["payment:approve"], false, &[])),
    (
        "payments.chargeback.record",
        p(&["payment:reconcile"], false, &[]),
    ),
    (
        "payments.payment.record",
        p(&["payment:record"], false, &[]),
    ),
    ("payments.prepare", p(&["payment:prepare"], false, &[])),
    (
        "payments.receipt.record",
        p(&["payment:record"], false, &[]),
    ),
    (
        "payments.refund.record",
        p(&["payment:reconcile"], false, &[]),
    ),
    (
        "payments.release",
        p(&["payment:release"], false, &["WORK_ITEM", "ar_open_items"]),
    ),
    (
        "payments.run.cancel",
        p(&["payment:prepare"], false, &["PAYMENT_RUN"]),
    ),
    (
        "payments.run.create",
        p(&["payment:prepare"], false, &["PAYMENT_RUN"]),
    ),
    ("payments.run.download", p(&["payment:release"], false, &[])),
    (
        "payments.run.export",
        p(&["payment:release"], false, &["PAYMENT_RUN"]),
    ),
    (
        "payments.run.mark_returned",
        p(&["payment:record"], false, &["PAYMENT_RUN"]),
    ),
    (
        "payments.run.remove_line",
        p(&["payment:prepare"], false, &["PAYMENT_RUN"]),
    ),
    (
        "payments.unapplied.apply",
        p(&["payment:record"], false, &[]),
    ),
    (
        "payroll.assignment.revise",
        p(&["payroll:manage"], false, &["PAYROLL_SETUP"]),
    ),
    (
        "payroll.component.upsert",
        p(&["payroll:manage"], false, &["PAYROLL_SETUP"]),
    ),
    (
        "payroll.declaration.revise",
        p(&["payroll:manage"], false, &["PAYROLL_SETUP"]),
    ),
    (
        "payroll.employee.enroll",
        p(&["payroll:manage"], false, &["PAYROLL_EMPLOYEES"]),
    ),
    (
        "payroll.employee.revise",
        p(&["payroll:manage"], false, &["PAYROLL_EMPLOYEES"]),
    ),
    (
        "payroll.liability.record_payment",
        p(&["payment:record"], false, &["PAYROLL_LIABILITY_PAYMENT"]),
    ),
    (
        "payroll.liability.reverse_payment",
        p(&["payment:record"], false, &["PAYROLL_LIABILITY_PAYMENT"]),
    ),
    (
        "payroll.pay_run.create",
        p(&["payroll:prepare"], false, &["PAYMENT_RUN"]),
    ),
    (
        "payroll.register.accept",
        p(&["payroll:prepare"], false, &["PAYROLL_RUN"]),
    ),
    (
        "payroll.register.discard",
        p(&["payroll:prepare"], false, &["PAYROLL_REGISTER"]),
    ),
    (
        "payroll.register.map",
        p(&["payroll:prepare"], false, &["PAYROLL_REGISTER"]),
    ),
    (
        "payroll.register.read",
        p(&["payroll:prepare"], false, &["PAYROLL_REGISTER"]),
    ),
    (
        "payroll.rules.review",
        p(&["payroll:manage"], false, &["PAYROLL_RULES"]),
    ),
    (
        "payroll.run.adjust",
        p(&["payroll:prepare"], false, &["PAYROLL_RUN"]),
    ),
    (
        "payroll.run.decide",
        p(&["payroll:approve"], false, &["PAYROLL_RUN"]),
    ),
    (
        "payroll.run.discard",
        p(&["payroll:prepare"], false, &["PAYROLL_RUN"]),
    ),
    (
        "payroll.run.post",
        p(&["payroll:approve"], false, &["PAYROLL_RUN"]),
    ),
    (
        "payroll.run.prepare",
        p(&["payroll:prepare"], false, &["PAYROLL_RUN"]),
    ),
    (
        "payroll.run.recompute",
        p(&["payroll:prepare"], false, &["PAYROLL_RUN"]),
    ),
    (
        "payroll.run.reverse",
        p(&["payroll:approve"], false, &["PAYROLL_RUN"]),
    ),
    (
        "payroll.run.submit",
        p(&["payroll:prepare"], false, &["PAYROLL_RUN"]),
    ),
    (
        "payroll.run.withdraw",
        p(&["payroll:prepare"], false, &["PAYROLL_RUN"]),
    ),
    (
        "payroll.salary.record_payment",
        p(&["payment:record"], false, &["SALARY_PAYMENT"]),
    ),
    (
        "payroll.salary.reverse_payment",
        p(&["payment:record"], false, &["SALARY_PAYMENT"]),
    ),
    (
        "payroll.settings.save",
        p(&["payroll:manage"], false, &["PAYROLL_SETTINGS"]),
    ),
    (
        "payroll.structure.revise",
        p(&["payroll:manage"], false, &["PAYROLL_SETUP"]),
    ),
    (
        "procurement.budget.close",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "procurement.budget.create",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "procurement.match.apply",
        p(&["bill:approve"], false, &["WORK_ITEM"]),
    ),
    ("procurement.match.decide", p(&["bill:approve"], false, &[])),
    (
        "procurement.match.policy.set",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "procurement.match.receive",
        p(&["journal:post"], false, &[]),
    ),
    ("procurement.match_tolerance", p(&[], false, &[])),
    ("procurement.po.cancel", p(&["bill:draft"], false, &[])),
    ("procurement.po.create", p(&["bill:draft"], false, &[])),
    ("procurement.po.decide", p(&[], false, &[])),
    ("procurement.po.mark_billed", p(&["bill:post"], false, &[])),
    (
        "procurement.po.mark_paid",
        p(&["payment:record"], false, &[]),
    ),
    (
        "procurement.po.retry_commit",
        p(&["bill:draft"], false, &[]),
    ),
    (
        "procurement.po.submit",
        p(&["bill:draft"], false, &["APPROVAL", "WORK_ITEM"]),
    ),
    (
        "procurement.receipt.decide_tolerance",
        p(&["bill:approve"], false, &[]),
    ),
    (
        "procurement.receipt.receive",
        p(
            &["bill:draft", "journal:post"],
            false,
            &["WORK_ITEM", "INV_MOVEMENT"],
        ),
    ),
    (
        "procurement.receipt.record",
        p(&["bill:draft"], false, &["WORK_ITEM"]),
    ),
    (
        "procurement.requisition.cancel",
        p(&["bill:draft"], false, &[]),
    ),
    (
        "procurement.requisition.convert",
        p(&["bill:draft"], false, &[]),
    ),
    (
        "procurement.requisition.create",
        p(&["bill:draft"], false, &[]),
    ),
    (
        "procurement.requisition.decide",
        p(&["bill:approve"], false, &["WORK_ITEM"]),
    ),
    (
        "procurement.requisition.retry_reserve",
        p(&["bill:draft"], false, &["WORK_ITEM"]),
    ),
    (
        "procurement.requisition.submit",
        p(&["bill:draft"], false, &["APPROVAL", "WORK_ITEM"]),
    ),
    (
        "projects.allocation.run",
        p(&["journal:adjust"], false, &[]),
    ),
    ("projects.budget.close", p(&["policy:manage"], false, &[])),
    ("projects.budget.create", p(&["policy:manage"], false, &[])),
    ("projects.commitment.cancel", p(&["bill:draft"], false, &[])),
    (
        "projects.commitment.commit",
        p(&["bill:approve"], false, &[]),
    ),
    (
        "projects.commitment.consume",
        p(&["bill:approve"], false, &[]),
    ),
    ("projects.commitment.create", p(&["bill:draft"], false, &[])),
    (
        "projects.commitment.release",
        p(&["bill:approve"], false, &[]),
    ),
    ("projects.commitment.submit", p(&["bill:draft"], false, &[])),
    ("projects.cost.create", p(&["bill:draft"], false, &[])),
    ("projects.cost.transition", p(&["bill:approve"], false, &[])),
    (
        "projects.cost_center.create",
        p(&["policy:manage"], false, &[]),
    ),
    ("projects.driver.create", p(&["policy:manage"], false, &[])),
    ("projects.driver.retire", p(&["policy:manage"], false, &[])),
    (
        "projects.entry.mark_billed",
        p(&["invoice:issue"], false, &[]),
    ),
    (
        "projects.milestone.create",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "projects.milestone.transition",
        p(&["policy:manage"], false, &[]),
    ),
    ("projects.pnl", p(&["report:export"], false, &[])),
    ("projects.pnl.worker", p(&["audit:read"], false, &[])),
    ("projects.project.create", p(&["policy:manage"], false, &[])),
    (
        "projects.project.transition",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "projects.rate_profile.create",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "projects.rate_profile.retire",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "projects.rate_version.create",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "projects.rate_version.transition",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "projects.recurring.add_version",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "projects.recurring.cancel",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "projects.recurring.create",
        p(&["policy:manage"], false, &[]),
    ),
    ("projects.recurring.draft", p(&[], false, &[])),
    (
        "projects.recurring.generate",
        p(&["bill:draft", "invoice:draft"], false, &["APPROVAL"]),
    ),
    ("projects.recurring.issue", p(&[], false, &[])),
    (
        "projects.recurring.renew",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "projects.recurring.repair",
        p(&["policy:manage"], false, &[]),
    ),
    // A person needs `policy:manage`; the service lets the worker, which has
    // only the drafting capabilities, in on its own channel.
    (
        "projects.recurring.scan",
        p(
            &["bill:draft", "invoice:draft", "policy:manage"],
            false,
            &[],
        ),
    ),
    (
        "projects.recurring.transition",
        p(&["policy:manage"], false, &[]),
    ),
    ("projects.recurring.usage", p(&["bill:draft"], false, &[])),
    ("projects.time.create", p(&["bill:draft"], false, &[])),
    ("projects.time.price", p(&["journal:adjust"], false, &[])),
    ("projects.time.transition", p(&["bill:approve"], false, &[])),
    ("projects.wip.evaluate", p(&["journal:adjust"], false, &[])),
    ("projects.wip.recognize", p(&["journal:adjust"], false, &[])),
    (
        "projects.wip.recognize.request",
        p(&["journal:adjust"], false, &["APPROVAL"]),
    ),
    (
        "projects.wip_policy.create",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "projects.wip_policy.retire",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "purchases.expense.record",
        p(
            &["payment:record"],
            false,
            &["BOOK_JOURNAL", "COMMERCIAL_DOCUMENT", "PAYMENT_RECORD"],
        ),
    ),
    (
        "receivables.allocation.apply",
        p(&["invoice:correct", "payment:record"], false, &[]),
    ),
    (
        "receivables.allocation.reverse",
        p(&["payment:reconcile"], false, &[]),
    ),
    (
        "receivables.dunning.policy.activate",
        p(&["entity:manage"], false, &["DUNNING_POLICY"]),
    ),
    (
        "receivables.dunning.policy.deactivate",
        p(&["entity:manage"], false, &["DUNNING_POLICY"]),
    ),
    (
        "receivables.dunning.policy.save",
        p(&["entity:manage"], false, &["DUNNING_POLICY"]),
    ),
    (
        "receivables.dunning.run",
        p(&["invoice:draft"], false, &["PAYMENT_REMINDER"]),
    ),
    (
        "receivables.open_item.close",
        p(&["payment:record"], false, &[]),
    ),
    (
        "receivables.open_item.dispute",
        p(&["payment:record"], false, &["WORK_ITEM"]),
    ),
    (
        "receivables.open_item.materialize",
        p(&["bill:post", "invoice:issue"], false, &[]),
    ),
    (
        "receivables.open_item.promise",
        p(&["payment:record"], false, &[]),
    ),
    (
        "receivables.open_item.resolve_dispute",
        p(&["payment:record"], false, &[]),
    ),
    (
        "receivables.open_item.write_off",
        p(&["journal:adjust"], false, &[]),
    ),
    (
        "receivables.quote.convert",
        p(&["invoice:draft"], false, &[]),
    ),
    (
        "receivables.reminder.send",
        p(
            &["invoice:issue"],
            false,
            &["PAYMENT_REMINDER", "DELIVERY_INTENT"],
        ),
    ),
    (
        "receivables.statement.prepare",
        p(&["invoice:issue"], false, &["CUSTOMER_STATEMENT"]),
    ),
    (
        "recon.adjustment.record",
        p(&["journal:adjust"], false, &[]),
    ),
    ("recon.candidates.generate", p(&["bank:match"], false, &[])),
    ("recon.line.ignore", p(&["bank:match"], false, &[])),
    ("recon.line.park", p(&["bank:match"], false, &["WORK_ITEM"])),
    ("recon.match.commit", p(&["bank:match"], false, &[])),
    ("recon.match.confirm", p(&["bank:match"], false, &[])),
    ("recon.match.reject", p(&["bank:match"], false, &[])),
    ("recon.match.reverse", p(&["payment:reconcile"], false, &[])),
    ("recon.session.close", p(&["bank:match"], false, &[])),
    ("recon.session.open", p(&["bank:match"], false, &[])),
    (
        "reporting.budget.create",
        p(&["period:close"], false, &["GL_BUDGET"]),
    ),
    (
        "reporting.budget.revise",
        p(&["period:close"], false, &["GL_BUDGET"]),
    ),
    (
        "reporting.budget.set_status",
        p(&["period:close"], false, &["GL_BUDGET"]),
    ),
    (
        "reporting.cash_flow.classify",
        p(&["period:close"], false, &["CASH_CLASS"]),
    ),
    ("revenue.billing.execute", p(&["invoice:issue"], false, &[])),
    (
        "revenue.contract.activate",
        p(&["policy:manage"], false, &[]),
    ),
    ("revenue.contract.cancel", p(&["policy:manage"], false, &[])),
    (
        "revenue.contract.complete",
        p(&["policy:manage"], false, &[]),
    ),
    ("revenue.contract.create", p(&["policy:manage"], false, &[])),
    ("revenue.contract.modify", p(&["policy:manage"], false, &[])),
    (
        "revenue.contract.position",
        p(&["report:export"], false, &[]),
    ),
    ("revenue.credit.issue", p(&["invoice:issue"], false, &[])),
    (
        "revenue.recognition.execute",
        p(&["journal:adjust"], false, &[]),
    ),
    // A person needs `invoice:issue` and `journal:adjust`; the service lets the
    // worker, which has only the drafting capabilities, in on its own channel.
    (
        "revenue.schedule.scan",
        p(
            &["invoice:draft", "invoice:issue", "journal:adjust"],
            false,
            &[],
        ),
    ),
    (
        "sales.delivery.record",
        p(
            &["bill:post", "invoice:issue", "journal:post"],
            false,
            &["SALES_DELIVERY", "SALES_ORDER", "INV_MOVEMENT"],
        ),
    ),
    (
        "sales.delivery.return",
        p(
            &["bill:post", "invoice:issue", "journal:post"],
            false,
            &["SALES_DELIVERY", "SALES_ORDER", "INV_MOVEMENT"],
        ),
    ),
    (
        "sales.order.cancel",
        p(&["invoice:draft"], false, &["SALES_ORDER"]),
    ),
    (
        "sales.order.close",
        p(&["invoice:draft"], false, &["SALES_ORDER"]),
    ),
    (
        "sales.order.confirm",
        p(&["invoice:draft"], false, &["SALES_ORDER"]),
    ),
    (
        "sales.order.create",
        p(&["invoice:draft"], false, &["SALES_ORDER"]),
    ),
    (
        "sales.order.invoice",
        p(
            &["invoice:draft"],
            false,
            &["SALES_ORDER", "COMMERCIAL_DOCUMENT"],
        ),
    ),
    (
        "sales.order.update",
        p(&["invoice:draft"], false, &["SALES_ORDER"]),
    ),
    (
        "setup.chart.apply_starter",
        p(&["entity:manage", "journal:post"], false, &[]),
    ),
    (
        "setup.checklist.choose",
        p(&["entity:manage", "journal:post"], false, &[]),
    ),
    ("setup.import.post", p(&["journal:post"], false, &[])),
    ("setup.opening.post", p(&["journal:post"], false, &[])),
    ("setup.opening.reverse", p(&["journal:post"], false, &[])),
    (
        "setup.template.apply",
        p(&["entity:manage", "journal:post"], false, &[]),
    ),
    (
        "simulation.scenario.apply",
        p(&["journal:post"], false, &[]),
    ),
    (
        "simulation.scenario.open",
        p(&["report:export"], false, &[]),
    ),
    (
        "simulation.scenario.post",
        p(&["report:export"], false, &[]),
    ),
    ("simulation.scenario.run", p(&["report:export"], false, &[])),
    (
        "tax.filing.preferences.save",
        p(&["entity:manage"], false, &["TAX_FILING_PREFERENCES"]),
    ),
    ("tax.gst.draft.save", p(&["entity:manage"], false, &[])),
    (
        "tax.gst.gstr2b.import",
        p(&["entity:manage"], false, &["GSTR2B_STATEMENT"]),
    ),
    (
        "tax.profile.save",
        p(&["entity:manage"], false, &["TAX_PROFILE_DRAFT"]),
    ),
    (
        "tax.registration.assign_series",
        p(&["entity:manage"], false, &["DOCUMENT_SERIES"]),
    ),
    (
        "tax.registration.disable",
        p(&["entity:manage"], false, &["TAX_REGISTRATION"]),
    ),
    (
        "tax.registration.enable",
        p(&["entity:manage"], false, &["TAX_REGISTRATION"]),
    ),
    (
        "tax.registration.save_details",
        p(&["entity:manage"], false, &["TAX_REGISTRATION"]),
    ),
    (
        "tax.registration.set_default",
        p(&["entity:manage"], false, &["TAX_REGISTRATION"]),
    ),
    (
        "tax.registration.set_scheme",
        p(&["entity:manage"], false, &["TAX_REGISTRATION"]),
    ),
    (
        "tax.registration.upgrade",
        p(&["entity:manage"], false, &["TAX_REGISTRATION"]),
    ),
    (
        "tax.return.mark_filed",
        p(&["entity:manage"], false, &["TAX_RETURN_FILING"]),
    ),
    (
        "tax.return.prepare",
        p(&["report:export"], false, &["TAX_RETURN_VERSION"]),
    ),
    (
        "tax.return.review",
        p(&["entity:manage"], false, &["TAX_RETURN_REVIEW"]),
    ),
    (
        "tax.return.settle",
        p(
            &["journal:post"],
            false,
            &["TAX_SETTLEMENT", "BOOK_JOURNAL"],
        ),
    ),
    (
        "tax.return.settlement.reverse",
        p(
            &["journal:post"],
            false,
            &["TAX_SETTLEMENT", "BOOK_JOURNAL"],
        ),
    ),
    (
        "tax.withholding.party_profile.save",
        p(&["party:write"], false, &["PARTY_WITHHOLDING_PROFILE"]),
    ),
    ("temporal.account_activity", p(&["audit:read"], false, &[])),
    ("temporal.journal_lines", p(&["audit:read"], false, &[])),
    (
        "temporal.snapshot.capture",
        p(&["report:export"], false, &["TEMPORAL_MANIFEST"]),
    ),
    (
        "treasury.assumptions.register",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "treasury.assumptions.withdraw",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "treasury.cash_accounts.declare",
        p(&["policy:manage"], false, &[]),
    ),
    ("treasury.forecast.run", p(&["report:export"], false, &[])),
    (
        "treasury.scenario.evaluate",
        p(
            &["report:export"],
            false,
            &["SCENARIO_DETERMINISTIC_OVERLAY"],
        ),
    ),
    (
        "treasury.suggestions.apply",
        p(&["payment:prepare"], false, &[]),
    ),
    (
        "treasury.suggestions.propose",
        p(&["payment:prepare"], false, &[]),
    ),
    (
        "workflow.approval.decide",
        p(&[], false, &["APPROVAL_STEP"]),
    ),
    (
        "workflow.approval.request",
        p(&[], false, &["APPROVAL", "WORK_ITEM"]),
    ),
    ("workflow.approval.revoke", p(&[], false, &[])),
    ("workflow.approvals.expire_overdue", p(&[], false, &[])),
    ("workflow.dead_letter.resolve", p(&[], false, &[])),
    ("workflow.execute", p(&[], false, &[])),
    ("workflow.inbox.mark_seen", p(&[], false, &[])),
    (
        "workflow.policy.activate",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "workflow.policy.apply_preset",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "workflow.policy.evaluate",
        p(&["policy:manage"], false, &["POLICY_DECISION"]),
    ),
    (
        "workflow.policy.upsert_set",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "workflow.preview.create",
        p(&[], false, &["ACTION_PREVIEW"]),
    ),
    ("workflow.previews.expire_overdue", p(&[], false, &[])),
    ("workflow.workitem.claim", p(&[], false, &[])),
    ("workflow.workitem.claim_next", p(&[], false, &[])),
    ("workflow.workitem.create", p(&[], false, &["WORK_ITEM"])),
    ("workflow.workitem.transition", p(&[], false, &[])),
    (
        "workflow.workitems.sync_dead_letters",
        p(&[], false, &["WORK_ITEM"]),
    ),
    // System maintenance only: no route mounts it (finance::identity::defaults).
    (
        "workspace.defaults.apply",
        p(&["policy:manage"], false, &[]),
    ),
    (
        "x04.simulation/1",
        p(&["audit:read", "report:export"], false, &[]),
    ),
];

/// Every operation in the table.
pub fn operations() -> impl Iterator<Item = &'static str> {
    POLICIES.iter().map(|(operation, _)| *operation)
}

/// The policy for `operation`, or `None` when the operation is not
/// mapped — unmapped commands are rejected at the boundary.
pub fn policy_for(operation: &str) -> Option<&'static OperationPolicy> {
    POLICIES
        .binary_search_by(|(op, _)| op.cmp(&operation))
        .ok()
        .map(|i| &POLICIES[i].1)
}

/// Every capability string the operation registry can gate on — derived
/// from [`POLICIES`] so the set can never drift from the table. Used by the
/// dev/local admin-token issuers (single-user environments where the owner
/// is the tenant admin) so a new command capability is automatically
/// exercisable there. Never a production grant.
pub fn all_capabilities() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = POLICIES
        .iter()
        .flat_map(|(_, policy)| policy.capabilities.iter().copied())
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Saying where a vendor's money goes needs a person: no API key may do it,
/// whatever it holds.
pub const PAYEE_OPERATIONS: &[&str] = &[
    "banking.account.store_details",
    "commercial.bank_detail.store",
    "commercial.beneficiary.register",
    "commercial.beneficiary.revise",
];

/// The service-boundary authorization check (LM-PAR-02) — run inside
/// [`uow::execute`] before any transaction opens: unmapped operations,
/// missing capabilities, wrong contract versions, and mandatory-claim
/// violations all fail closed and are audited as AUTHZ denials. The
/// caller cannot disable claim requirements; a denial here never
/// consumes a claim or writes an effect.
pub fn authorize(
    envelope: &super::envelope::CommandEnvelope,
    ctx: &crate::finance::authorization::ResolvedExecutionContext,
) -> Result<(), super::error::CommandError> {
    let operation = envelope.operation();
    let Some(policy) = policy_for(&operation) else {
        return Err(super::error::CommandError::forbidden(format!(
            "unmapped_operation:{operation}"
        )));
    };
    if envelope.contract_version != policy.contract_version {
        return Err(super::error::CommandError::forbidden(format!(
            "contract_version_unsupported:{operation}"
        )));
    }
    // Releasing money and saying where it goes need a person. The route refuses
    // a key first; this holds for any path that reaches the unit of work.
    if ctx.is_api_key()
        && (crate::finance::copilot::act_gate::is_floor_operation(&operation)
            || PAYEE_OPERATIONS.contains(&operation.as_str()))
    {
        return Err(super::error::CommandError::forbidden("person_required"));
    }
    // A bound approval replaces the manual-invocation gates for the
    // operations that accept one (`approval_bound`): the UoW verifies the
    // artifact itself in-tx before any handler runs (state, scope,
    // unconsumed, bound-digest == the envelope's normalized digest), so a
    // forged or unrelated approval still fails closed. A bare claim never
    // satisfies the capability gate: claim minting is not capability-
    // gated, so it cannot stand in for a capability.
    let approval_bound = policy.approval_bound && envelope.approval_id.is_some();
    if !approval_bound {
        if !policy.capabilities.is_empty()
            && !policy
                .capabilities
                .iter()
                .any(|cap| ctx.has_capability(cap))
        {
            return Err(super::error::CommandError::forbidden(format!(
                "capability:{}",
                policy.capabilities.join("|")
            )));
        }
        if policy.claim_required && envelope.claim_id.is_none() {
            return Err(super::error::CommandError::forbidden(format!(
                "claim_required:{operation}"
            )));
        }
    }
    Ok(())
}

/// In-tx revalidation of the bound approval — the second half of the
/// approval-bound grant (§8.2, LM-PAR-02). Called inside the tenant UoW
/// for every envelope carrying `approval_id`; only `approval_bound`
/// operations substitute the approval for their manual-invocation
/// gates, so other ops return early (their `approval_id` is provenance).
///
/// This is the integrity half of the check — the artifact must exist,
/// scope to this entity/book, and have been minted against exactly this
/// invocation's normalized digest. A fabricated or unrelated approval
/// fails closed here. Lifecycle checks (pending/rejected/expired/
/// consumed, observed-facts drift) stay with the handler's own
/// `verify_binding`, which records the denial as a durable DENIED
/// receipt instead of aborting — the `FOR UPDATE` row lock taken here
/// serializes that consumption race at the row.
pub async fn verify_bound_approval(
    tx: &sea_orm::DatabaseTransaction,
    ctx: &crate::finance::authorization::ResolvedExecutionContext,
    operation: &str,
    approval_id: uuid::Uuid,
    expected_digest: &str,
) -> Result<(), super::error::CommandError> {
    use super::error::CommandError;
    let Some(policy) = policy_for(operation) else {
        return Err(CommandError::forbidden(format!(
            "unmapped_operation:{operation}"
        )));
    };
    if !policy.approval_bound {
        return Ok(());
    }
    use sea_orm::ConnectionTrait;
    let row = tx
        .query_one(sea_orm::Statement::from_sql_and_values(
            sea_orm::DatabaseBackend::Postgres,
            "SELECT entity_id, book_id, bound_digest \
             FROM approvals WHERE approval_id = $1::uuid FOR UPDATE",
            [approval_id.to_string().into()],
        ))
        .await
        .map_err(CommandError::from)?;
    let Some(row) = row else {
        return Err(CommandError::forbidden("approval_ref_invalid"));
    };
    let entity: uuid::Uuid = row.try_get("", "entity_id").map_err(CommandError::from)?;
    let book: Option<uuid::Uuid> = row.try_get("", "book_id").map_err(CommandError::from)?;
    if entity != ctx.entity_id() || book != ctx.book_id() {
        return Err(CommandError::forbidden("approval_scope_mismatch"));
    }
    let bound_digest: String = row
        .try_get("", "bound_digest")
        .map_err(CommandError::from)?;
    if bound_digest != expected_digest {
        return Err(CommandError::forbidden("approval_digest_mismatch"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `policy_for` binary-searches the table: any unsorted or duplicated
    /// key silently mis-binds an operation — pin the ordering invariant.
    #[test]
    fn registry_is_strictly_sorted_and_unique() {
        let mut prev = "";
        for (op, _) in POLICIES {
            assert!(op > &prev, "registry out of order at {op}");
            prev = op;
        }
    }

    /// Every registered operation resolves and carries the contract the
    /// kernel enforces (version 1 + a declared claim policy).
    #[test]
    fn every_operation_resolves_its_policy() {
        assert!(POLICIES.len() >= 300);
        for (op, policy) in POLICIES {
            assert_eq!(policy_for(op).map(|p| p.contract_version), Some(1));
            assert!(policy.contract_version >= 1);
        }
    }

    /// The manual-posting operation is the one the plan pins: capability
    /// `journal:post` plus a mandatory claim (LM-PAR-02), with the
    /// approval-bound path as the constrained alternative grant.
    #[test]
    fn journal_post_requires_capability_and_claim() {
        let policy = policy_for("journal.post").expect("journal.post mapped");
        assert!(policy.capabilities.contains(&"journal:post"));
        assert!(policy.claim_required);
        assert!(policy.approval_bound);
    }

    /// The reversal is a person's adjustment: `journal:adjust` plus a mandatory
    /// claim, and no approval-bound path (an approval can never stand in for the
    /// capability).
    #[test]
    fn journal_reverse_requires_adjust_and_a_claim_and_is_not_approval_bound() {
        let policy = policy_for("journal.reverse").expect("journal.reverse mapped");
        assert_eq!(policy.capabilities, &["journal:adjust"]);
        assert!(policy.claim_required);
        assert!(!policy.approval_bound);
    }
}
