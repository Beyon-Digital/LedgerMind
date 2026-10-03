//! Match lifecycle — proposals persist from `generate_candidates`
//! (PROPOSED), the operator confirms/rejects (CONFIRMED/REJECTED), and
//! `commit` drives money through the C05 settlements lane inside this
//! command's transaction (handoff §12.3–§12.4). Undo of a COMMITTED
//! match is `reverse` — reversal via the settlements allocation path
//! (new facts), never a delete.
//!
//! Commit shape per confirmed match:
//! - **produce** — the right members are open items (all `ar:` or all
//!   `ap:`): per bank line, `payments::record` (RECEIPT for credit lines
//!   against AR items, PAYMENT for debit lines against AP items) keyed
//!   `recon:{bank_line_id}` with provider_source `(bank.statement_line,
//!   source_row_key)` — the content-keyed dedupe that makes a re-run of
//!   the same bank fact never double-book; a deduplicated replay then
//!   drives the targets via `payments::apply_unapplied`.
//! - **link** — the right member is one already-posted payment: bind it
//!   (direction/amount/currency verified under lock; a payment carries
//!   at most one committed link).
//!
//! The recorded `difference` stays a residual fact — the service never
//! plugs it. Balancing needs an explicit `recon.adjustment.record`.

use std::collections::BTreeSet;

use chrono::NaiveDate;
use rust_decimal::Decimal;
use sea_orm::{ConnectionTrait, DatabaseTransaction};
use uuid::Uuid;

use super::digest as svc_digest;
use super::error::ReconError;
use super::rowutil::{opt_str, opt_uuid, stmt};
use super::rows;
use super::sessions;
use super::subjects::{self, LockedSubject};
use super::types::*;
use crate::finance::commands::uow::Invocation;
use crate::finance::context::{AccountingDate, CurrencyCode, Money};
use crate::finance::reconciliation::engine::candidates::{
    CandidateSet, MatchAllocation, MatchCandidate, RankKey,
};
use crate::finance::reconciliation::engine::generate::generate_candidates;
use crate::finance::reconciliation::engine::policy::TolerancePolicy;
use crate::finance::reconciliation::engine::types::{MatchRule, ReconciliationSubject, Side, SubjectKind, SubjectRef};
use crate::finance::reconciliation::engine::validate::validate_match;
use crate::finance::settlements::payments;
use crate::finance::settlements::types::{
    PaymentChannel, PaymentKind, PaymentTarget, ProviderSource, RecordSpec, UnappliedApplySpec,
};
use crate::render::format_money;

/// Bound on the right-side slices per generate call (the engine's own
/// caps keep a slice evaluable; the flag reports a truncated pool).
const RIGHT_SLICE_LIMIT: i64 = 2_000;

// ---------------------------------------------------------------------------
// serde-free (de)serialization of the persisted proposal
// ---------------------------------------------------------------------------

/// The policy object persisted on the match — full bounds so commit can
/// reconstruct validation under the exact proposal-time policy.
fn policy_json(policy: &TolerancePolicy) -> serde_json::Value {
    let enabled_rules: Vec<&'static str> = [
        MatchRule::OneToOne,
        MatchRule::PartialOneToOne,
        MatchRule::OneToMany,
        MatchRule::ManyToOne,
        MatchRule::ManyToMany,
    ]
    .into_iter()
    .filter(|r| policy.rule_enabled(*r))
    .map(|r| r.code())
    .collect();
    serde_json::json!({
        "policy_id": policy.policy_id(),
        "policy_version": policy.policy_version(),
        "amount_tolerance": format_money(policy.amount_tolerance()),
        "date_window_days": policy.date_window_days().to_string(),
        "window_size": policy.window_size().to_string(),
        "max_group_size": policy.max_group_size().to_string(),
        "max_candidates_per_anchor": policy.max_candidates_per_anchor().to_string(),
        "max_subset_evaluations": policy.max_subset_evaluations().to_string(),
        "enabled_rules": enabled_rules,
    })
}

fn parse_policy(v: &serde_json::Value) -> Result<TolerancePolicy, ReconError> {
    let g = |k: &str| {
        v.get(k)
            .ok_or_else(|| ReconError::dependency(format!("policy_json:{k}")))
    };
    let num = |k: &str| -> Result<Decimal, ReconError> {
        g(k)?
            .as_str()
            .ok_or_else(|| ReconError::dependency(format!("policy_json:{k}")))?
            .parse::<Decimal>()
            .map_err(|_| ReconError::dependency(format!("policy_json:{k}")))
    };
    let int = |k: &str| -> Result<usize, ReconError> {
        num(k)?
            .to_string()
            .parse::<usize>()
            .map_err(|_| ReconError::dependency(format!("policy_json:{k}")))
    };
    let rules: BTreeSet<MatchRule> = g("enabled_rules")?
        .as_array()
        .ok_or_else(|| ReconError::dependency("policy_json:enabled_rules"))?
        .iter()
        .filter_map(|r| r.as_str().and_then(rule_from_code))
        .collect();
    TolerancePolicy::new(
        g("policy_id")?.as_str().unwrap_or_default(),
        g("policy_version")?.as_str().unwrap_or_default(),
        num("amount_tolerance")?,
        int("date_window_days")? as u32,
        int("window_size")?,
        int("max_group_size")?,
        int("max_candidates_per_anchor")?,
        int("max_subset_evaluations")?,
        rules,
    )
    .map_err(ReconError::from)
}

fn rule_from_code(code: &str) -> Option<MatchRule> {
    match code {
        "ONE_TO_ONE" => Some(MatchRule::OneToOne),
        "PARTIAL_ONE_TO_ONE" => Some(MatchRule::PartialOneToOne),
        "ONE_TO_MANY" => Some(MatchRule::OneToMany),
        "MANY_TO_ONE" => Some(MatchRule::ManyToOne),
        "MANY_TO_MANY" => Some(MatchRule::ManyToMany),
        _ => None,
    }
}

/// One allocation member as persisted (the full pin: allocated amount +
/// observed residual + observed version + booking date).
#[derive(Debug, Clone)]
struct AllocMember {
    subject_ref: SubjectRef,
    side: Side,
    amount: Decimal,
    currency: String,
    observed_residual: Decimal,
    observed_version: i64,
    booking_date: NaiveDate,
    value_date: Option<NaiveDate>,
}

fn allocations_json(candidate: &MatchCandidate) -> serde_json::Value {
    serde_json::json!({
        "allocations": candidate.allocations().iter().map(|a| {
            serde_json::json!({
                "side": a.side().code(),
                "kind": a.subject_ref().kind_token(),
                "id": a.subject_ref().id(),
                "amount": format_money(&a.amount().amount()),
                "currency": a.amount().currency().as_str(),
                "observed_residual": format_money(&a.observed_residual().amount()),
                "observed_version": a.observed_version().to_string(),
            })
        }).collect::<Vec<_>>()
    })
}

fn parse_allocations(v: &serde_json::Value) -> Result<Vec<AllocMember>, ReconError> {
    let bad = || ReconError::dependency("decode:allocations");
    let list = v
        .get("allocations")
        .and_then(|a| a.as_array())
        .ok_or_else(bad)?;
    let mut out = Vec::with_capacity(list.len());
    for a in list {
        let side = match a.get("side").and_then(|s| s.as_str()) {
            Some("left") => Side::Left,
            Some("right") => Side::Right,
            _ => return Err(bad()),
        };
        let kind_tok = a.get("kind").and_then(|s| s.as_str()).ok_or_else(bad)?;
        let id = a.get("id").and_then(|s| s.as_str()).ok_or_else(bad)?;
        let kind = match kind_tok {
            "bank.statement_line" => SubjectKind::BankStatementLine,
            "open_item" => SubjectKind::OpenItem,
            "book.journal_line" => SubjectKind::BookJournalLine,
            t if t.starts_with("other.") => {
                SubjectKind::Other(t.trim_start_matches("other.").to_string())
            }
            _ => return Err(bad()),
        };
        let num = |k: &str| -> Result<Decimal, ReconError> {
            a.get(k)
                .and_then(|x| x.as_str())
                .ok_or_else(bad)?
                .parse::<Decimal>()
                .map_err(|_| bad())
        };
        out.push(AllocMember {
            subject_ref: SubjectRef::new(kind, id.to_string())
                .map_err(ReconError::from)?,
            side,
            amount: num("amount")?,
            currency: a
                .get("currency")
                .and_then(|s| s.as_str())
                .ok_or_else(bad)?
                .to_string(),
            observed_residual: num("observed_residual")?,
            observed_version: a
                .get("observed_version")
                .and_then(|x| x.as_str())
                .ok_or_else(bad)?
                .parse::<i64>()
                .map_err(|_| bad())?,
            // Proposal-time dates aren't digested; zero-pad a stable
            // epoch only for reconstruction (never read back for audit).
            booking_date: NaiveDate::from_ymd_opt(1970, 1, 1)
                .ok_or_else(|| ReconError::dependency("epoch"))?,
            value_date: None,
        });
    }
    Ok(out)
}

/// Rebuild the persisted candidate (allocation pins carried on the row).
/// The reconstructed content-derived id must equal the stored one — a
/// mismatch means the stored proposal corrupted.
fn rebuild_candidate(m: &MatchRow) -> Result<MatchCandidate, ReconError> {
    let members = parse_allocations(&m.allocations)?;
    let mut allocs = Vec::with_capacity(members.len());
    for member in &members {
        // A synthetic subject carrying the proposal-time residual +
        // version — MatchAllocation::new pins them into the digest.
        let cur = CurrencyCode::parse(&member.currency)?;
        let observed = Money::new(member.observed_residual, cur).map_err(ReconError::from)?;
        let subject = ReconciliationSubject::new(
            member.subject_ref.clone(),
            observed,
            observed,
            AccountingDate::from_naive(member.booking_date),
            member.value_date.map(AccountingDate::from_naive),
            vec![],
            vec![],
            member.observed_version,
        )
        .map_err(ReconError::from)?;
        let amount = Money::new(member.amount, cur).map_err(ReconError::from)?;
        allocs.push(
            MatchAllocation::new(&subject, member.side, amount).map_err(ReconError::from)?,
        );
    }
    let rule = rule_from_code(&m.rule)
        .ok_or_else(|| ReconError::dependency(format!("decode:rule:{}", m.rule)))?;
    let cur = CurrencyCode::parse(
        members
            .first()
            .map(|m| m.currency.as_str())
            .unwrap_or("USD"),
    )?;
    let difference = Money::new(m.difference, cur).map_err(ReconError::from)?;
    let candidate = MatchCandidate::new(
        rule,
        &m.policy_id,
        &m.policy_version,
        allocs,
        difference,
        RankKey {
            exact_amount: m.difference.is_zero(),
            shared_tokens: 0,
            date_distance_days: 0,
            member_count: members.len() as u32,
        },
    );
    if candidate.candidate_id() != m.candidate_id {
        return Err(ReconError::dependency(format!(
            "candidate_id_mismatch:{}",
            m.match_id
        )));
    }
    Ok(candidate)
}

// ---------------------------------------------------------------------------
// recon.candidates.generate — persist the engine's proposals
// ---------------------------------------------------------------------------

/// `recon.candidates.generate` handler — bound the session, build the
/// left slice (pending members) + right slice (open items + linkable
/// payments on the session's book), run the engine, persist every
/// emitted candidate as PROPOSED.
pub async fn generate(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &GenerateSpec,
) -> Result<serde_json::Value, ReconError> {
    let session = sessions::require_open_session(tx, spec.session_id).await?;
    sessions::require_entity(&session, inv)?;
    let (by_kind, by_id) = (
        inv.context.principal().kind_str().to_string(),
        inv.context.principal().id(),
    );
    sessions::attach_in_window(
        tx,
        &session,
        Some(inv.command_id),
        Some(&by_kind),
        Some(by_id),
    )
    .await?;
    let session = rows::fetch_session(tx, spec.session_id)
        .await?
        .ok_or_else(|| ReconError::not_found("recon_sessions", spec.session_id))?;

    let left_rows = rows::pending_member_lines(tx, session.session_id).await?;
    let mut left = Vec::with_capacity(left_rows.len());
    for row in &left_rows {
        left.push(subjects::subject_for_bank_line(row)?);
    }

    // Right slice currencies = the session's live currencies (account
    // currency always present — a currency-less window still binds).
    let mut currencies: BTreeSet<String> = left_rows
        .iter()
        .map(|l| l.currency.clone())
        .collect();
    currencies.insert(session.currency.clone());
    let currencies: Vec<String> = currencies.into_iter().collect();
    let horizon = spec.policy.date_window_days() as i64 + 30;
    let (h_start, h_end) = (
        session.window_start - chrono::Duration::days(horizon),
        session.window_end + chrono::Duration::days(horizon),
    );

    let (items, items_truncated) = rows::open_items(
        tx,
        session.entity_id,
        session.book_id,
        &currencies,
        h_start,
        h_end,
        RIGHT_SLICE_LIMIT,
    )
    .await?;
    let (payments_rows, payments_truncated) = rows::linkable_payments(
        tx,
        session.entity_id,
        session.book_id,
        &currencies,
        h_start,
        h_end,
        RIGHT_SLICE_LIMIT,
    )
    .await?;
    let mut right = Vec::with_capacity(items.len() + payments_rows.len());
    for row in &items {
        right.push(subjects::subject_for_open_item(row)?);
    }
    for row in &payments_rows {
        right.push(subjects::subject_for_payment(row)?);
    }

    let set = generate_candidates(&left, &right, &spec.policy)?;
    let policy_v = policy_json(&spec.policy);
    let mut persisted = 0usize;
    let mut replayed = 0usize;
    let mut emitted = Vec::new();
    for candidate in set.candidates().values() {
        let left_ids: Vec<Uuid> = candidate
            .allocations()
            .iter()
            .filter(|a| a.side() == Side::Left)
            .filter_map(|a| {
                if matches!(a.subject_ref().kind(), SubjectKind::BankStatementLine) {
                    a.subject_ref().id().parse::<Uuid>().ok()
                } else {
                    None
                }
            })
            .collect();
        let inserted = rows::insert_match(
            tx,
            svc_digest::match_identity(&session.session_id, candidate.candidate_id()),
            session.entity_id,
            session.session_id,
            candidate.candidate_id(),
            candidate.rule().code(),
            spec.policy.policy_id(),
            spec.policy.policy_version(),
            &policy_v,
            &allocations_json(candidate),
            candidate.difference().amount(),
            &left_ids,
            inv.command_id,
            &by_kind,
            by_id,
        )
        .await?;
        if inserted {
            persisted += 1;
        } else {
            replayed += 1;
        }
        emitted.push(serde_json::json!({
            "candidate_id": candidate.candidate_id(),
            "rule": candidate.rule().code(),
            "difference": format_money(&candidate.difference().amount()),
        }));
    }
    rows::append_session_event(
        tx,
        session.session_id,
        session.entity_id,
        SessionEventKind::ProposalsGenerated,
        &serde_json::json!({
            "emitted": emitted.len().to_string(),
            "persisted": persisted.to_string(),
            "policy_id": spec.policy.policy_id(),
            "policy_version": spec.policy.policy_version(),
            "model_digest": set.model_digest(),
        }),
        Some(inv.command_id),
        Some(&by_kind),
        Some(by_id),
    )
    .await?;
    let checkpoint = sessions::checkpoint(
        tx,
        session.session_id,
        serde_json::json!({
            "candidates": persisted.to_string(),
            "policy": format!("{}:{}", spec.policy.policy_id(), spec.policy.policy_version()),
        }),
    )
    .await?;
    Ok(serde_json::json!({
        "session_id": session.session_id.to_string(),
        "emitted": emitted.len().to_string(),
        "persisted": persisted.to_string(),
        "already_persisted": replayed.to_string(),
        "left_subjects": left.len().to_string(),
        "right_subjects": right.len().to_string(),
        "right_truncated": (items_truncated || payments_truncated).to_string(),
        "model_digest": set.model_digest(),
        "checkpoint": checkpoint,
        "candidates": emitted,
    }))
}

// ---------------------------------------------------------------------------
// recon.match.confirm / recon.match.reject — operator lifecycle
// ---------------------------------------------------------------------------

/// Shared pre-commit revalidation used by `confirm` (advisory — drift is
/// reported but the proposal stands until commit re-checks it) and by
/// tests that want the same error the commit path would produce.
fn advisory_revalidate(
    m: &MatchRow,
    current: &[LockedSubject],
) -> Result<(), ReconError> {
    let candidate = rebuild_candidate(m)?;
    let policy = parse_policy(&m.policy)?;
    let mut left = Vec::new();
    let mut right = Vec::new();
    for locked in current {
        match locked {
            LockedSubject::BankLine(_) => left.push(locked.subject()?),
            _ => right.push(locked.subject()?),
        }
    }
    let model = CandidateSet::new(
        &m.policy_id,
        &m.policy_version,
        vec![candidate],
        vec![],
    );
    validate_match(&model, &m.candidate_id, &left, &right, &policy)?;
    Ok(())
}

fn member_refs(m: &MatchRow) -> Result<Vec<SubjectRef>, ReconError> {
    Ok(parse_allocations(&m.allocations)?
        .into_iter()
        .map(|a| a.subject_ref)
        .collect())
}

/// `recon.match.confirm` — PROPOSED → CONFIRMED, after an advisory
/// revalidation under the pinned policy (drift surfaces early instead of
/// at commit).
pub async fn confirm(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &ConfirmSpec,
) -> Result<serde_json::Value, ReconError> {
    let m = rows::lock_match(tx, spec.match_id)
        .await?
        .ok_or_else(|| ReconError::not_found("recon_matches", spec.match_id))?;
    let session = sessions::require_open_session(tx, m.session_id).await?;
    sessions::require_entity(&session, inv)?;
    if m.state != MatchState::Proposed {
        return Err(ReconError::forbidden(format!(
            "match_not_proposed:{}",
            m.state.as_str()
        )));
    }
    if let Some(v) = spec.expected_version {
        if v != m.row_version {
            return Err(ReconError::version_conflict("recon_matches", spec.match_id));
        }
    }
    let locked = subjects::lock_subjects(tx, session.entity_id, &member_refs(&m)?).await?;
    advisory_revalidate(&m, &locked)?;
    let (by_kind, by_id) = (
        inv.context.principal().kind_str().to_string(),
        inv.context.principal().id(),
    );
    rows::confirm_match(
        tx,
        spec.match_id,
        MatchState::Proposed,
        m.row_version,
        inv.command_id,
        &by_kind,
        by_id,
    )
    .await?;
    rows::append_match_event(
        tx,
        spec.match_id,
        m.session_id,
        m.entity_id,
        MatchEventKind::Confirmed,
        &serde_json::json!({}),
        Some(inv.command_id),
        Some(&by_kind),
        Some(by_id),
    )
    .await?;
    Ok(serde_json::json!({
        "match_id": spec.match_id.to_string(),
        "state": "CONFIRMED",
    }))
}

/// `recon.match.reject` — free pre-commit.
pub async fn reject(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &RejectSpec,
) -> Result<serde_json::Value, ReconError> {
    let m = rows::lock_match(tx, spec.match_id)
        .await?
        .ok_or_else(|| ReconError::not_found("recon_matches", spec.match_id))?;
    let session = sessions::require_open_session(tx, m.session_id).await?;
    sessions::require_entity(&session, inv)?;
    match m.state {
        MatchState::Proposed | MatchState::Confirmed => {}
        other => {
            return Err(ReconError::forbidden(format!(
                "match_not_rejectable:{}",
                other.as_str()
            )))
        }
    }
    let (by_kind, by_id) = (
        inv.context.principal().kind_str().to_string(),
        inv.context.principal().id(),
    );
    rows::reject_match(
        tx,
        spec.match_id,
        m.row_version,
        spec.reason.as_deref(),
        inv.command_id,
        &by_kind,
        by_id,
    )
    .await?;
    rows::append_match_event(
        tx,
        spec.match_id,
        m.session_id,
        m.entity_id,
        MatchEventKind::Rejected,
        &serde_json::json!({"reason": spec.reason}),
        Some(inv.command_id),
        Some(&by_kind),
        Some(by_id),
    )
    .await?;
    Ok(serde_json::json!({
        "match_id": spec.match_id.to_string(),
        "state": "REJECTED",
    }))
}

// ---------------------------------------------------------------------------
// recon.match.commit — the money path
// ---------------------------------------------------------------------------

struct MemberSplit {
    left: Vec<LockedSubject>,
    right: Vec<LockedSubject>,
}

fn split_members(locked: Vec<LockedSubject>, members: &[AllocMember]) -> Result<MemberSplit, ReconError> {
    let mut left = Vec::new();
    let mut right = Vec::new();
    for l in locked {
        let canon = l.canonical();
        let member = members
            .iter()
            .find(|m| m.subject_ref.canonical() == canon)
            .ok_or_else(|| ReconError::dependency("member_not_locked"))?;
        match member.side {
            Side::Left => match l {
                LockedSubject::BankLine(_) => left.push(l),
                _ => return Err(ReconError::forbidden("left_member_not_bank_line")),
            },
            Side::Right => right.push(l),
        }
    }
    Ok(MemberSplit { left, right })
}

/// Allocation amount a member carries in the persisted proposal.
fn member_amount(members: &[AllocMember], canonical: &str) -> Result<Decimal, ReconError> {
    members
        .iter()
        .find(|m| m.subject_ref.canonical() == canonical)
        .map(|m| m.amount.abs())
        .ok_or_else(|| ReconError::dependency("member_amount"))
}

/// Greedy targets: walk right allocations in canonical order, capping
/// each at the line's remaining money — the honest drive of
/// `payments::record` (an over-covered item keeps its residual open; an
/// over-paying line parks the leftover as unapplied advance).
fn targets_for_line(
    right_allocs: &[(Uuid, Decimal)],
    line_amount: Decimal,
) -> Vec<PaymentTarget> {
    let mut remaining = line_amount;
    let mut targets = Vec::new();
    for (item_id, alloc_amount) in right_allocs {
        if remaining <= Decimal::ZERO {
            break;
        }
        let t = (*alloc_amount).min(remaining);
        if t > Decimal::ZERO {
            targets.push(PaymentTarget {
                open_item_id: *item_id,
                amount: t,
            });
            remaining -= t;
        }
    }
    targets
}

/// `recon.match.commit` — lock session → match → members in canonical
/// order, revalidate under the pinned policy, produce/link, fence the
/// lines, supersede siblings, stamp audit.
pub async fn commit(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &CommitSpec,
) -> Result<serde_json::Value, ReconError> {
    let m = rows::lock_match(tx, spec.match_id)
        .await?
        .ok_or_else(|| ReconError::not_found("recon_matches", spec.match_id))?;
    let session = sessions::require_open_session(tx, m.session_id).await?;
    sessions::require_entity(&session, inv)?;
    if m.state != MatchState::Confirmed {
        return Err(ReconError::forbidden(format!(
            "match_not_confirmed:{}",
            m.state.as_str()
        )));
    }
    if let Some(v) = spec.expected_version {
        if v != m.row_version {
            return Err(ReconError::version_conflict("recon_matches", spec.match_id));
        }
    }
    let members = parse_allocations(&m.allocations)?;
    let refs: Vec<SubjectRef> = members.iter().map(|x| x.subject_ref.clone()).collect();
    let locked = subjects::lock_subjects(tx, session.entity_id, &refs).await?;
    let MemberSplit { left, right } = split_members(locked, &members)?;
    if left.is_empty() {
        return Err(ReconError::forbidden("match_has_no_bank_lines"));
    }

    // Membership gate: every left member must be a PENDING line of THIS
    // session — a committed line can never be re-matched (§12.3).
    for l in &left {
        let LockedSubject::BankLine(line) = l else {
            return Err(ReconError::forbidden("left_member_not_bank_line"));
        };
        let sl = rows::fetch_session_line(tx, session.session_id, line.bank_line_id)
            .await?
            .ok_or_else(|| ReconError::forbidden(format!(
                "line_not_in_session:{}",
                line.bank_line_id
            )))?;
        if sl.resolution != LineResolution::Pending {
            return Err(ReconError::forbidden(format!(
                "line_already_resolved:{}",
                line.bank_line_id
            )));
        }
        if line.recon_status != "QUEUED" {
            return Err(ReconError::forbidden(format!(
                "line_already_matched:{}",
                line.bank_line_id
            )));
        }
        if line.bank_account_id != session.bank_account_id {
            return Err(ReconError::forbidden("line_wrong_account"));
        }
    }

    // Full validation under the pinned policy inside the lock set.
    let candidate = rebuild_candidate(&m)?;
    let policy = parse_policy(&m.policy)?;
    let left_subjects: Vec<ReconciliationSubject> = left
        .iter()
        .map(|l| l.subject())
        .collect::<Result<_, _>>()?;
    let right_subjects: Vec<ReconciliationSubject> = right
        .iter()
        .map(|r| r.subject())
        .collect::<Result<_, _>>()?;
    let model = CandidateSet::new(&m.policy_id, &m.policy_version, vec![candidate.clone()], vec![]);
    let validated = validate_match(&model, &m.candidate_id, &left_subjects, &right_subjects, &policy)?;

    // Classify the right side.
    let right_items: Vec<&OpenItemRow> = right
        .iter()
        .filter_map(|r| match r {
            LockedSubject::OpenItem(i) => Some(i),
            _ => None,
        })
        .collect();
    let right_payments: Vec<&PaymentRow> = right
        .iter()
        .filter_map(|r| match r {
            LockedSubject::Payment(p) => Some(p),
            _ => None,
        })
        .collect();
    let produced = if !right_items.is_empty() && right_payments.is_empty() {
        produce_payments(tx, inv, &session, &m, &left, &right_items, &members, spec).await?
    } else if right_items.is_empty() && right_payments.len() == 1 && left.len() == 1 {
        link_payment(tx, inv, &session, &m, &left[0], right_payments[0]).await?
    } else {
        return Err(ReconError::forbidden("match_shape_unsupported"));
    };

    // Consume the bank lines (fenced QUEUED → MATCHED under the locks).
    let mut line_ids = Vec::new();
    for l in &left {
        let LockedSubject::BankLine(line) = l else {
            return Err(ReconError::dependency("left_decode"));
        };
        rows::consume_bank_line(
            tx,
            session.entity_id,
            line.bank_line_id,
            line.row_version,
        )
        .await?;
        rows::resolve_session_line(
            tx,
            session.session_id,
            line.bank_line_id,
            LineResolution::Pending,
            LineResolution::Committed,
            Some(spec.match_id),
            None,
            None,
            None,
            inv.command_id,
        )
        .await?;
        line_ids.push(line.bank_line_id);
    }

    // Supersede every sibling proposal touching a consumed line.
    let superseded = rows::supersede_overlapping(
        tx,
        session.session_id,
        spec.match_id,
        &line_ids,
    )
    .await?;
    let (by_kind, by_id) = (
        inv.context.principal().kind_str().to_string(),
        inv.context.principal().id(),
    );
    for sid in &superseded {
        rows::append_match_event(
            tx,
            *sid,
            session.session_id,
            session.entity_id,
            MatchEventKind::Superseded,
            &serde_json::json!({"by_match_id": spec.match_id.to_string()}),
            Some(inv.command_id),
            Some(&by_kind),
            Some(by_id),
        )
        .await?;
    }

    let linked = produced
        .get("linked_payment_id")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<Uuid>().ok());
    rows::commit_match_row(
        tx,
        spec.match_id,
        m.row_version,
        &produced,
        linked,
        inv.command_id,
        &by_kind,
        by_id,
    )
    .await?;
    rows::append_match_event(
        tx,
        spec.match_id,
        m.session_id,
        m.entity_id,
        MatchEventKind::Committed,
        &serde_json::json!({
            "produced": produced,
            "difference": format_money(&validated.difference().amount()),
            "superseded": superseded.iter().map(|u| u.to_string()).collect::<Vec<_>>(),
        }),
        Some(inv.command_id),
        Some(&by_kind),
        Some(by_id),
    )
    .await?;
    rows::append_session_event(
        tx,
        session.session_id,
        session.entity_id,
        SessionEventKind::MatchCommitted,
        &serde_json::json!({
            "match_id": spec.match_id.to_string(),
            "lines": line_ids.iter().map(|u| u.to_string()).collect::<Vec<_>>(),
        }),
        Some(inv.command_id),
        Some(&by_kind),
        Some(by_id),
    )
    .await?;
    let checkpoint = sessions::checkpoint(
        tx,
        session.session_id,
        serde_json::json!({"committed_match": spec.match_id.to_string()}),
    )
    .await?;
    Ok(serde_json::json!({
        "match_id": spec.match_id.to_string(),
        "state": "COMMITTED",
        "produced": produced,
        "superseded": superseded.iter().map(|u| u.to_string()).collect::<Vec<_>>(),
        "checkpoint": checkpoint,
    }))
}

/// Produce path — one `payments::record` per bank line (its own C05
/// command + journal inside this tx). Every spec is keyed to the bank
/// fact: `source_ref = recon:{bank_line_id}`, `provider_source =
/// (bank.statement_line, source_row_key)`, evidence = the line's import
/// evidence.
#[allow(clippy::too_many_arguments)]
async fn produce_payments(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    session: &SessionRow,
    m: &MatchRow,
    left: &[LockedSubject],
    right_items: &[&OpenItemRow],
    members: &[AllocMember],
    spec: &CommitSpec,
) -> Result<serde_json::Value, ReconError> {
    // Single party — a payment can only carry one party_id; a proposal
    // spanning parties is a construction error (the engine groups by
    // value, so the lane must split at the party boundary — refuse).
    let ar_side = right_items
        .first()
        .ok_or_else(|| ReconError::dependency("no_right_items"))?
        .ar_side;
    let party = right_items.first().unwrap().party_id;
    for item in right_items {
        if item.ar_side != ar_side {
            return Err(ReconError::forbidden("mixed_ar_ap_match"));
        }
        if item.party_id != party {
            return Err(ReconError::forbidden("mixed_party_match"));
        }
        if item.book_id != session.book_id {
            return Err(ReconError::forbidden("item_wrong_book"));
        }
    }
    // Direction pairing: AR items only settle under credit (money-in)
    // lines; AP items under debit (money-out).
    for l in left {
        let LockedSubject::BankLine(line) = l else {
            return Err(ReconError::dependency("left_decode"));
        };
        if ar_side && line.direction != "CREDIT" {
            return Err(ReconError::forbidden("direction_mismatch:ar_item_debit_line"));
        }
        if !ar_side && line.direction != "DEBIT" {
            return Err(ReconError::forbidden("direction_mismatch:ap_item_credit_line"));
        }
    }
    let account = rows::lock_account(tx, session.entity_id, session.bank_account_id)
        .await?
        .ok_or_else(|| ReconError::not_found("bank_accounts", session.bank_account_id))?;
    let funding = account.funding_account_id()?;

    // Right allocations in canonical order → (item_id, allocated amount).
    let mut right_allocs: Vec<(Uuid, Decimal)> = Vec::new();
    for r in right_items {
        let canon = if r.ar_side {
            subjects::ar_item_ref(r.open_item_id)
        } else {
            subjects::ap_item_ref(r.open_item_id)
        }
        .canonical();
        right_allocs.push((r.open_item_id, member_amount(members, &canon)?));
    }
    right_allocs.sort_by_key(|(id, _)| *id);

    let kind = if ar_side {
        PaymentKind::Receipt
    } else {
        PaymentKind::Payment
    };
    let mut payments_out = Vec::new();
    let mut all_allocations = Vec::new();
    let mut journal_ids = Vec::new();
    let mut any_dedupe = false;
    for l in left {
        let LockedSubject::BankLine(line) = l else {
            return Err(ReconError::dependency("left_decode"));
        };
        let accounting_date = spec
            .accounting_date
            .map(|d| d.naive())
            .or(line.value_date)
            .unwrap_or(line.booking_date);
        let evidence_id = import_evidence(tx, session.entity_id, line.import_id).await?;
        let record_spec = RecordSpec {
            source_ref: svc_digest::produced_source_ref(&line.bank_line_id),
            amount: line.amount,
            currency: line.currency.clone(),
            party_id: party,
            book_id: session.book_id,
            funding_account_id: funding,
            accounting_date: AccountingDate::from_naive(accounting_date),
            channel: PaymentChannel::BankImport,
            evidence_id,
            provider_source: Some(ProviderSource {
                provider: BANK_LINE_PROVIDER.to_string(),
                source_event_id: line.source_row_key.clone(),
            }),
            beneficiary_id: None,
            targets: targets_for_line(&right_allocs, line.amount),
        };
        let outcome = payments::record(tx, &inv.context, inv, kind, &record_spec).await?;
        any_dedupe |= outcome.deduplicated;
        if outcome.deduplicated && !record_spec.targets.is_empty() {
            // The money event already exists (the bank fact committed
            // before — e.g. a reversed match's re-commit). Drive the
            // parked residual onto this match's targets in the same tx.
            let apply = payments::apply_unapplied(
                tx,
                &inv.context,
                inv,
                &UnappliedApplySpec {
                    payment_id: outcome.payment_id,
                    book_id: session.book_id,
                    expected_version: None,
                    targets: record_spec.targets.clone(),
                    accounting_date: AccountingDate::from_naive(accounting_date),
                },
            )
            .await?;
            all_allocations.extend(apply.allocations.iter().copied());
            if let Some(j) = apply.journal_id {
                journal_ids.push(j);
            }
        }
        all_allocations.extend(outcome.allocations.iter().copied());
        if let Some(j) = outcome.journal_id {
            journal_ids.push(j);
        }
        payments_out.push(serde_json::json!({
            "bank_line_id": line.bank_line_id.to_string(),
            "payment_id": outcome.payment_id.to_string(),
            "settlement_id": outcome.settlement_id.map(|s| s.to_string()),
            "journal_id": outcome.journal_id.map(|j| j.to_string()),
            "deduplicated": outcome.deduplicated.to_string(),
        }));
    }
    let _ = m;
    Ok(serde_json::json!({
        "kind": kind.as_str(),
        "payments": payments_out,
        "allocation_ids": all_allocations.iter().map(|u| u.to_string()).collect::<Vec<_>>(),
        "journal_ids": journal_ids.iter().map(|u| u.to_string()).collect::<Vec<_>>(),
        "any_deduplicated": any_dedupe.to_string(),
    }))
}

/// Link path — bind the bank line to an already-posted payment (the
/// payment is the money fact; the line only names it). Verifies the
/// payment's shape under lock + the one-committed-link claim.
async fn link_payment(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    session: &SessionRow,
    m: &MatchRow,
    left: &LockedSubject,
    payment: &PaymentRow,
) -> Result<serde_json::Value, ReconError> {
    let LockedSubject::BankLine(line) = left else {
        return Err(ReconError::dependency("left_decode"));
    };
    if payment.book_id != session.book_id {
        return Err(ReconError::forbidden("payment_wrong_book"));
    }
    if payment.entity_id != session.entity_id {
        return Err(ReconError::forbidden("payment_wrong_entity"));
    }
    if payment.lifecycle != "RECORDED" {
        return Err(ReconError::forbidden("payment_not_recorded"));
    }
    if payment.currency != line.currency {
        return Err(ReconError::forbidden("link_currency_mismatch"));
    }
    let dir_ok = (payment.direction == "IN" && line.direction == "CREDIT")
        || (payment.direction == "OUT" && line.direction == "DEBIT");
    if !dir_ok {
        return Err(ReconError::forbidden("link_direction_mismatch"));
    }
    if rows::committed_link_exists(tx, payment.payment_id).await? {
        return Err(ReconError::forbidden(format!(
            "payment_already_linked:{}",
            payment.payment_id
        )));
    }
    let _ = (inv, m);
    Ok(serde_json::json!({
        "kind": "LINK",
        "linked_payment_id": payment.payment_id.to_string(),
        "payments": [],
        "allocation_ids": [],
        "journal_ids": [],
    }))
}

/// The import's evidence pointer (the line's provenance) — payments
/// carry it forward as their evidence.
async fn import_evidence(
    tx: &DatabaseTransaction,
    entity_id: Uuid,
    import_id: Uuid,
) -> Result<Option<Uuid>, ReconError> {
    let row = tx
        .query_one(stmt(
            "SELECT evidence_id::text AS v FROM bank_imports \
             WHERE entity_id = $1::uuid AND import_id = $2::uuid",
            vec![entity_id.to_string().into(), import_id.to_string().into()],
        ))
        .await?;
    match row {
        Some(r) => Ok(opt_uuid(opt_str(&r, "v")?, "evidence_id")?),
        None => Ok(None),
    }
}

// ---------------------------------------------------------------------------
// recon.match.reverse — undo is a reversal (new facts), never a delete
// ---------------------------------------------------------------------------

/// `recon.match.reverse` — only a COMMITTED match, only while its session
/// is still OPEN. Reverses every produced allocation through
/// `payments::reverse` (the money event stays recorded — the bank fact
/// happened; the allocation binding was wrong), releases the bank lines,
/// and returns the session membership to PENDING for re-reconciliation.
pub async fn reverse(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &ReverseSpec,
) -> Result<serde_json::Value, ReconError> {
    let m = rows::lock_match(tx, spec.match_id)
        .await?
        .ok_or_else(|| ReconError::not_found("recon_matches", spec.match_id))?;
    let session = sessions::require_open_session(tx, m.session_id).await?;
    sessions::require_entity(&session, inv)?;
    if m.state != MatchState::Committed {
        return Err(ReconError::forbidden(format!(
            "match_not_committed:{}",
            m.state.as_str()
        )));
    }
    if let Some(v) = spec.expected_version {
        if v != m.row_version {
            return Err(ReconError::version_conflict("recon_matches", spec.match_id));
        }
    }
    let produced = m
        .produced
        .clone()
        .ok_or_else(|| ReconError::dependency("committed_without_produced"))?;
    let allocation_ids: Vec<Uuid> = produced
        .get("allocation_ids")
        .and_then(|a| a.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().and_then(|s| s.parse::<Uuid>().ok()))
                .collect()
        })
        .unwrap_or_default();
    let (by_kind, by_id) = (
        inv.context.principal().kind_str().to_string(),
        inv.context.principal().id(),
    );

    // Reverse allocations — every produced allocation unwinds through the
    // settlements path in canonical order (stable lock order).
    let mut reversed_journals = Vec::new();
    for allocation_id in &allocation_ids {
        let outcome = payments::reverse(
            tx,
            &inv.context,
            inv,
            &crate::finance::settlements::types::ReverseSpec {
                allocation_id: *allocation_id,
                book_id: session.book_id,
                accounting_date: spec.accounting_date,
            },
        )
        .await?;
        if let Some(j) = outcome.journal_id {
            reversed_journals.push(j);
        }
    }

    // Release the bank lines + session membership.
    let line_ids = rows::match_left_lines(tx, spec.match_id).await?;
    for line_id in &line_ids {
        let line = rows::fetch_bank_line(tx, session.entity_id, *line_id, true)
            .await?
            .ok_or_else(|| ReconError::not_found("bank_statement_lines", *line_id))?;
        rows::release_bank_line(tx, session.entity_id, *line_id, line.row_version).await?;
        rows::release_session_line(tx, session.session_id, *line_id, spec.match_id, inv.command_id)
            .await?;
    }

    rows::reverse_match_row(
        tx,
        spec.match_id,
        m.row_version,
        inv.command_id,
        &by_kind,
        by_id,
    )
    .await?;
    rows::append_match_event(
        tx,
        spec.match_id,
        m.session_id,
        m.entity_id,
        MatchEventKind::Reversed,
        &serde_json::json!({
            "allocation_ids": allocation_ids.iter().map(|u| u.to_string()).collect::<Vec<_>>(),
            "reversal_journals": reversed_journals.iter().map(|u| u.to_string()).collect::<Vec<_>>(),
            "released_lines": line_ids.iter().map(|u| u.to_string()).collect::<Vec<_>>(),
        }),
        Some(inv.command_id),
        Some(&by_kind),
        Some(by_id),
    )
    .await?;
    rows::append_session_event(
        tx,
        session.session_id,
        session.entity_id,
        SessionEventKind::MatchReversed,
        &serde_json::json!({"match_id": spec.match_id.to_string()}),
        Some(inv.command_id),
        Some(&by_kind),
        Some(by_id),
    )
    .await?;
    let checkpoint = sessions::checkpoint(
        tx,
        session.session_id,
        serde_json::json!({"reversed_match": spec.match_id.to_string()}),
    )
    .await?;
    Ok(serde_json::json!({
        "match_id": spec.match_id.to_string(),
        "state": "REVERSED",
        "reversed_allocations": allocation_ids.len().to_string(),
        "released_lines": line_ids.len().to_string(),
        "checkpoint": checkpoint,
    }))
}


