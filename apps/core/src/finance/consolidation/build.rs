//! The deterministic consolidation build — pure, in-memory. Every
//! decision a run makes is computed here from already-snapshotted facts,
//! so a replayed command rebuilds byte-identical rows and the whole
//! outcome is reviewable from the manifest + blockers.
//!
//! Money: every translated amount goes through `Money::convert` (HALF_EVEN,
//! `rounding_residual` preserved and disclosed). Journals that stop
//! balancing after translation post the net residual to the group's
//! declared `rounding_account` — or block the source when none exists.
//! Eliminations only ever consume E05's matched correlation identities —
//! never hand-picked pairs.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use rust_decimal::Decimal;
use serde_json::json;
use uuid::Uuid;

use crate::finance::commands::digest::{canonical_json, effect_identity, sha256_hex};
use crate::finance::context::{CurrencyCode, Money};
use crate::finance::fx::types::BoundRate;
use crate::render::format_money;

use super::error::ConsError;
use super::snapshot::SourceSnapshot;
use super::types::*;

/// One consolidation read-model line — `rows::insert_line` persists it.
#[derive(Debug, Clone)]
pub struct ConsLine {
    pub cons_line_id: Uuid,
    pub cons_journal_id: Uuid,
    pub run_id: Uuid,
    pub ordinal: i32,
    pub line_kind: ConsLineKind,
    pub group_account_number: String,
    pub debit: Decimal,
    pub credit: Decimal,
    /// Reporting currency (the cons book's single currency).
    pub currency: String,
    pub source_entity_id: Option<Uuid>,
    pub source_book_id: Option<Uuid>,
    pub source_journal_id: Option<Uuid>,
    pub source_line_id: Option<Uuid>,
    pub source_account_number: Option<String>,
    pub source_debit: Option<Decimal>,
    pub source_credit: Option<Decimal>,
    pub source_currency: Option<String>,
    pub rate_version_id: Option<Uuid>,
    pub rate_id: Option<Uuid>,
    pub detail: serde_json::Value,
}

/// One consolidation journal (SOURCE = one translated subsidiary
/// journal; ELIMINATION = one reviewed elimination fact).
#[derive(Debug)]
pub struct ConsJournalOut {
    pub cons_journal_id: Uuid,
    pub journal_kind: ConsJournalKind,
    pub source_entity_id: Option<Uuid>,
    pub source_book_id: Option<Uuid>,
    pub source_journal_id: Option<Uuid>,
    pub description: String,
    pub lines: Vec<ConsLine>,
}

/// One correlation's disposition.
#[derive(Debug)]
pub struct EliminationOut {
    pub elimination_id: Uuid,
    pub rule_id: Option<Uuid>,
    pub correlation_id: String,
    pub entity_a: Uuid,
    pub entity_b: Uuid,
    pub operation_id_a: Option<Uuid>,
    pub operation_id_b: Option<Uuid>,
    pub cons_journal_id: Option<Uuid>,
    pub status: EliminationStatus,
    pub reason: Option<String>,
    pub amount_reporting: Option<Decimal>,
    pub detail: serde_json::Value,
}

/// What a run will write (inside the single group-plane commit).
#[derive(Debug, Default)]
pub struct RunBuild {
    pub blockers: Vec<serde_json::Value>,
    pub sources: Vec<ConsRunSource>,
    pub journals: Vec<ConsJournalOut>,
    pub eliminations: Vec<EliminationOut>,
    pub manifest_digest: String,
    pub line_count: i32,
}

/// A source we attempted (or refused) to read — the manifest records it
/// either way. Keyed by `member_id` (members whose config already
/// excludes them are never read at all).
#[derive(Debug)]
pub enum SnapshotOutcome {
    /// `resolve_source_plane` denied the read — the recorded grant no
    /// longer proves anything.
    Denied {
        member_id: Uuid,
        tenant_id: Uuid,
        reason: String,
    },
    /// Read succeeded — the observed prefix.
    Read {
        member_id: Uuid,
        tenant_id: Uuid,
        snapshot: Box<SourceSnapshot>,
    },
}

impl SnapshotOutcome {
    pub fn member_id(&self) -> Uuid {
        match self {
            SnapshotOutcome::Denied { member_id, .. } => *member_id,
            SnapshotOutcome::Read { member_id, .. } => *member_id,
        }
    }
}

/// The member was config-excluded or outside its effective window.
fn excluded_source(
    member: &ConsMember,
    tenant_id: Option<Uuid>,
    reason: &'static str,
    cutoff: &crate::finance::context::AccountingDate,
    observed_at: &str,
) -> ConsRunSource {
    ConsRunSource {
        run_id: Uuid::nil(),
        member_id: member.member_id,
        source_entity_id: member.source_entity_id,
        source_tenant_id: tenant_id.or(Some(member.source_tenant_id)),
        source_book_id: member.source_book_id,
        status: if reason == blocker::MEMBER_EXCLUDED {
            SourceStatus::Excluded
        } else {
            SourceStatus::Blocked
        },
        reason: Some(reason.to_string()),
        cutoff_date: *cutoff,
        head_seq: None,
        book_kind: None,
        book_lifecycle: None,
        book_version: None,
        book_currency: None,
        book_policy_version: None,
        entity_config_version: None,
        authorized_membership_id: Some(member.authorized_membership_id),
        authorized_version: Some(member.authorized_version),
        mapping_digest: None,
        journals_read: 0,
        lines_read: 0,
        ic_rows_read: 0,
        observed_at: observed_at.to_string(),
    }
}

fn blocked_source(
    member: &ConsMember,
    tenant_id: Uuid,
    snap: &SourceSnapshot,
    reason: &str,
    cutoff: &crate::finance::context::AccountingDate,
    mapping_digest: &str,
    observed_at: &str,
) -> ConsRunSource {
    ConsRunSource {
        run_id: Uuid::nil(),
        member_id: member.member_id,
        source_entity_id: member.source_entity_id,
        source_tenant_id: Some(tenant_id),
        source_book_id: member.source_book_id,
        status: SourceStatus::Blocked,
        reason: Some(reason.to_string()),
        cutoff_date: *cutoff,
        head_seq: Some(snap.head_before),
        book_kind: Some(snap.book_kind.clone()),
        book_lifecycle: Some(snap.book_lifecycle.clone()),
        book_version: Some(snap.book_version),
        book_currency: Some(snap.functional_currency.clone()),
        book_policy_version: snap.book_policy_version.clone(),
        entity_config_version: Some(snap.entity_config_version),
        authorized_membership_id: Some(member.authorized_membership_id),
        authorized_version: Some(member.authorized_version),
        mapping_digest: Some(mapping_digest.to_string()),
        journals_read: snap.journals.len() as i32,
        lines_read: snap.journals.iter().map(|j| j.lines.len() as i32).sum(),
        ic_rows_read: snap.ic_operations.len() as i32,
        observed_at: observed_at.to_string(),
    }
}

/// sha256 over the canonical manifest material — provenance that survives
/// config drift (the digest names exactly what the run consumed).
fn manifest_digest(sources: &[ConsRunSource]) -> String {
    let material: Vec<serde_json::Value> = sources
        .iter()
        .map(|s| {
            json!({
                "source_entity_id": s.source_entity_id.to_string(),
                "source_book_id": s.source_book_id.to_string(),
                "status": s.status.as_str(),
                "reason": s.reason,
                "cutoff_date": s.cutoff_date.to_db_string(),
                "head_seq": s.head_seq,
                "book_version": s.book_version,
                "book_currency": s.book_currency,
                "book_policy_version": s.book_policy_version,
                "entity_config_version": s.entity_config_version,
                "authorized_membership_id": s.authorized_membership_id.map(|u| u.to_string()),
                "authorized_version": s.authorized_version,
                "mapping_digest": s.mapping_digest,
            })
        })
        .collect();
    sha256_hex(&format!(
        "ledgermind/finance/consolidation/manifest/v1\0{}",
        canonical_json(&serde_json::Value::Array(material))
    ))
}

/// sha256 over this member's ACTIVE mapping set — the manifest pins the
/// mapping material the run applied without versioning machinery.
fn mapping_digest_for(maps: &[(&String, &String)]) -> String {
    let material: Vec<serde_json::Value> = maps
        .iter()
        .map(|(src, dst)| json!({"source": src, "group": dst}))
        .collect();
    sha256_hex(&format!(
        "ledgermind/finance/consolidation/mapping/v1\0{}",
        canonical_json(&serde_json::Value::Array(material))
    ))
}

/// Translate one functional amount into reporting currency through the
/// bound rate. `Err(rate_required)` bubbles to the caller's blocker
/// handling — never a 1:1 fallback.
/// Translated line material: (functional amount, reporting amount, the
/// bound rate provenance when a conversion priced it).
type Translated = (Decimal, Decimal, Option<(Uuid, Uuid)>);

fn translate(
    amount: Decimal,
    functional: &CurrencyCode,
    reporting: &CurrencyCode,
    rates: &HashMap<String, BoundRate>,
) -> Result<Translated, ConsError> {
    if functional == reporting {
        return Ok((amount, Decimal::ZERO, None));
    }
    let bound = rates
        .get(functional.as_str())
        .ok_or_else(|| ConsError::rate_required(functional.as_str()))?;
    let conv = Money::new(amount, *functional)
        .map_err(ConsError::from)?
        .convert(&bound.rate)
        .map_err(ConsError::from)?;
    Ok((
        conv.functional_amount,
        conv.rounding_residual,
        Some((bound.rate_version_id, bound.rate_id)),
    ))
}

struct Side<'a> {
    row: Option<&'a super::snapshot::IcRow>,
    /// `true` when this side's committed journal is inside the observed
    /// window and not compensated in-window.
    open_in_window: bool,
    committed_journal_in_window: bool,
    amount_functional: Option<Decimal>,
    due_account_number: Option<String>,
    book_currency: Option<String>,
}

/// Build the run. `snapshots` is in member order; `rates` is keyed by
/// source functional currency (already resolved on the group plane).
#[allow(clippy::too_many_arguments)]
pub fn build(
    group: &ConsGroup,
    members: &[ConsMember],
    outcomes: Vec<SnapshotOutcome>,
    mappings: &HashMap<(Uuid, String), String>,
    rules: &[ConsEliminationRule],
    rates: &HashMap<String, BoundRate>,
    cutoff: &crate::finance::context::AccountingDate,
    run_id: Uuid,
    command_id: &Uuid,
) -> Result<RunBuild, ConsError> {
    let reporting = CurrencyCode::parse(&group.reporting_currency)
        .map_err(|_| ConsError::dependency("reporting_currency_decode"))?;
    let mut out = RunBuild::default();
    let member_entities: BTreeSet<Uuid> = members
        .iter()
        .filter(|m| m.status == MemberStatus::Active)
        .map(|m| m.source_entity_id)
        .collect();
    let attempts: HashMap<Uuid, &SnapshotOutcome> =
        outcomes.iter().map(|o| (o.member_id(), o)).collect();

    // ---- per-source: manifest + translated journals --------------------
    // Index snapshots by entity for the IC matching pass. One observation
    // timestamp for the whole run — every manifest row carries it.
    let observed_at = crate::render::format_utc_isoformat(chrono::Utc::now());
    let mut included: HashMap<Uuid, (&ConsMember, &SourceSnapshot, Uuid)> = HashMap::new();
    for member in members.iter().filter(|m| m.status == MemberStatus::Active) {
        if !member.included
            || cutoff < &member.effective_from
            || member.effective_to.is_some_and(|end| *cutoff > end)
        {
            continue; // config-scoped out — handled below, never read.
        }
        match attempts.get(&member.member_id) {
            Some(SnapshotOutcome::Denied {
                tenant_id, reason, ..
            }) => {
                out.blockers.push(json!({
                    "kind": blocker::SOURCE_MISSING,
                    "source_entity_id": member.source_entity_id.to_string(),
                    "detail": reason,
                }));
                let mut s = excluded_source(
                    member,
                    Some(*tenant_id),
                    blocker::SOURCE_MISSING,
                    cutoff,
                    &observed_at,
                );
                s.status = SourceStatus::Missing;
                s.reason = Some(reason.clone());
                out.sources.push(s);
            }
            Some(SnapshotOutcome::Read {
                tenant_id,
                snapshot,
                ..
            }) => {
                included.insert(member.source_entity_id, (member, snapshot, *tenant_id));
            }
            None => {
                // An in-scope member with no read attempt can never be
                // silently skipped — manifest it MISSING.
                out.blockers.push(json!({
                    "kind": blocker::SOURCE_MISSING,
                    "source_entity_id": member.source_entity_id.to_string(),
                }));
                let mut s =
                    excluded_source(member, None, blocker::SOURCE_MISSING, cutoff, &observed_at);
                s.status = SourceStatus::Missing;
                out.sources.push(s);
            }
        }
    }

    for member in members.iter().filter(|m| m.status == MemberStatus::Active) {
        if !member.included {
            out.blockers.push(json!({
                "kind": blocker::MEMBER_EXCLUDED,
                "source_entity_id": member.source_entity_id.to_string(),
            }));
            out.sources.push(excluded_source(
                member,
                None,
                blocker::MEMBER_EXCLUDED,
                cutoff,
                &observed_at,
            ));
            continue;
        }
        if cutoff < &member.effective_from || member.effective_to.is_some_and(|end| *cutoff > end) {
            out.blockers.push(json!({
                "kind": blocker::MEMBER_NOT_EFFECTIVE,
                "source_entity_id": member.source_entity_id.to_string(),
            }));
            out.sources.push(excluded_source(
                member,
                None,
                blocker::MEMBER_NOT_EFFECTIVE,
                cutoff,
                &observed_at,
            ));
            continue;
        }
        let Some((_, snap, tenant_id)) = included.get(&member.source_entity_id) else {
            continue; // Denied — already manifested.
        };
        let maps: Vec<(&String, &String)> = mappings
            .iter()
            .filter(|((entity, _), _)| *entity == member.source_entity_id)
            .map(|((_, src), dst)| (src, dst))
            .collect();
        let mdigest = mapping_digest_for(&maps);

        // Stale: the source's head moved inside or after the snapshot.
        if snap.head_after != snap.head_before {
            out.blockers.push(json!({
                "kind": blocker::SOURCE_STALE,
                "source_entity_id": member.source_entity_id.to_string(),
                "head_before": snap.head_before,
                "head_after": snap.head_after,
            }));
            let mut s = blocked_source(
                member,
                *tenant_id,
                snap,
                blocker::SOURCE_STALE,
                cutoff,
                &mdigest,
                &observed_at,
            );
            s.status = SourceStatus::Stale;
            out.sources.push(s);
            continue;
        }

        // Mapping coverage — every account that posts must map.
        let mut unmapped: BTreeSet<String> = BTreeSet::new();
        for j in &snap.journals {
            for l in &j.lines {
                if !mappings.contains_key(&(member.source_entity_id, l.account_number.clone())) {
                    unmapped.insert(l.account_number.clone());
                }
            }
        }
        if let Some(first) = unmapped.first() {
            out.blockers.push(json!({
                "kind": blocker::UNMAPPED_ACCOUNT,
                "source_entity_id": member.source_entity_id.to_string(),
                "account": first,
                "unmapped_count": unmapped.len(),
            }));
            out.sources.push(blocked_source(
                member,
                *tenant_id,
                snap,
                blocker::UNMAPPED_ACCOUNT,
                cutoff,
                &mdigest,
                &observed_at,
            ));
            continue;
        }

        let functional = CurrencyCode::parse(&snap.functional_currency)
            .map_err(|_| ConsError::dependency("functional_currency_decode"))?;
        if functional != reporting && !rates.contains_key(functional.as_str()) {
            out.blockers.push(json!({
                "kind": blocker::RATE_REQUIRED,
                "source_entity_id": member.source_entity_id.to_string(),
                "pair": format!("{}:{}", functional.as_str(), reporting.as_str()),
            }));
            out.sources.push(blocked_source(
                member,
                *tenant_id,
                snap,
                blocker::RATE_REQUIRED,
                cutoff,
                &mdigest,
                &observed_at,
            ));
            continue;
        }

        // Translate every journal, keeping per-line lineage.
        let mut source_blocked: Option<String> = None;
        let mut emitted: Vec<ConsJournalOut> = Vec::new();
        for (jidx, j) in snap.journals.iter().enumerate() {
            let cons_journal_id = effect_identity(
                command_id,
                &format!("cons-journal:{}:{jidx}", member.source_entity_id),
            );
            let mut lines: Vec<ConsLine> = Vec::with_capacity(j.lines.len() + 1);
            let mut imbalance = Decimal::ZERO;
            for (lidx, l) in j.lines.iter().enumerate() {
                let group_account =
                    mappings[&(member.source_entity_id, l.account_number.clone())].clone();
                let (dr, _, rate_refs) = translate(l.debit, &functional, &reporting, rates)?;
                let (cr, _, _) = translate(l.credit, &functional, &reporting, rates)?;
                imbalance += dr - cr;
                let (rate_version_id, rate_id) = rate_refs.unzip();
                lines.push(ConsLine {
                    cons_line_id: effect_identity(
                        command_id,
                        &format!("cons-line:{}:{jidx}:{lidx}", member.source_entity_id),
                    ),
                    cons_journal_id,
                    run_id,
                    ordinal: l.ordinal,
                    line_kind: ConsLineKind::Translated,
                    group_account_number: group_account,
                    debit: dr,
                    credit: cr,
                    currency: reporting.as_str().to_string(),
                    source_entity_id: Some(member.source_entity_id),
                    source_book_id: Some(member.source_book_id),
                    source_journal_id: Some(j.journal_id),
                    source_line_id: Some(l.line_id),
                    source_account_number: Some(l.account_number.clone()),
                    source_debit: Some(l.debit),
                    source_credit: Some(l.credit),
                    source_currency: Some(snap.functional_currency.clone()),
                    rate_version_id,
                    rate_id,
                    detail: json!({
                        "source_head_seq": j.head_seq,
                        "source_accounting_date": j.accounting_date.to_db_string(),
                    }),
                });
            }
            if imbalance != Decimal::ZERO {
                let Some(rounding) = &group.rounding_account else {
                    source_blocked = Some(blocker::TRANSLATION_RESIDUAL.to_string());
                    break;
                };
                let residual_line = ConsLine {
                    cons_line_id: effect_identity(
                        command_id,
                        &format!("cons-round:{}:{jidx}", member.source_entity_id),
                    ),
                    cons_journal_id,
                    run_id,
                    ordinal: j.lines.len() as i32,
                    line_kind: ConsLineKind::Rounding,
                    group_account_number: rounding.clone(),
                    debit: if imbalance < Decimal::ZERO {
                        -imbalance
                    } else {
                        Decimal::ZERO
                    },
                    credit: if imbalance > Decimal::ZERO {
                        imbalance
                    } else {
                        Decimal::ZERO
                    },
                    currency: reporting.as_str().to_string(),
                    source_entity_id: Some(member.source_entity_id),
                    source_book_id: Some(member.source_book_id),
                    source_journal_id: Some(j.journal_id),
                    source_line_id: None,
                    source_account_number: None,
                    source_debit: None,
                    source_credit: None,
                    source_currency: None,
                    rate_version_id: None,
                    rate_id: None,
                    detail: json!({
                        "rounding_residual": imbalance.to_string(),
                        "rounding_mode": "HALF_EVEN",
                    }),
                };
                lines.push(residual_line);
            }
            emitted.push(ConsJournalOut {
                cons_journal_id,
                journal_kind: ConsJournalKind::Source,
                source_entity_id: Some(member.source_entity_id),
                source_book_id: Some(member.source_book_id),
                source_journal_id: Some(j.journal_id),
                description: format!(
                    "consolidated {} journal {} (head {})",
                    member.source_entity_id, j.journal_id, j.head_seq
                ),
                lines,
            });
        }
        if let Some(reason) = source_blocked {
            for j in emitted.drain(..) {
                out.line_count -= j.lines.len() as i32;
            }
            out.blockers.push(json!({
                "kind": reason,
                "source_entity_id": member.source_entity_id.to_string(),
            }));
            out.sources.push(blocked_source(
                member,
                *tenant_id,
                snap,
                &reason,
                cutoff,
                &mdigest,
                &observed_at,
            ));
            continue;
        }
        let line_n: i32 = emitted.iter().map(|j| j.lines.len() as i32).sum();
        out.line_count += line_n;
        out.journals.extend(emitted);
        out.sources.push(ConsRunSource {
            run_id: Uuid::nil(),
            member_id: member.member_id,
            source_entity_id: member.source_entity_id,
            source_tenant_id: Some(*tenant_id),
            source_book_id: member.source_book_id,
            status: SourceStatus::Included,
            reason: None,
            cutoff_date: *cutoff,
            head_seq: Some(snap.head_before),
            book_kind: Some(snap.book_kind.clone()),
            book_lifecycle: Some(snap.book_lifecycle.clone()),
            book_version: Some(snap.book_version),
            book_currency: Some(snap.functional_currency.clone()),
            book_policy_version: snap.book_policy_version.clone(),
            entity_config_version: Some(snap.entity_config_version),
            authorized_membership_id: Some(member.authorized_membership_id),
            authorized_version: Some(member.authorized_version),
            mapping_digest: Some(mdigest),
            journals_read: snap.journals.len() as i32,
            lines_read: snap.journals.iter().map(|j| j.lines.len() as i32).sum(),
            ic_rows_read: snap.ic_operations.len() as i32,
            observed_at: observed_at.clone(),
        });
    }

    // ---- intercompany matching -----------------------------------------
    // Gather every member-plane ic row keyed by correlation.
    let mut pairs: BTreeMap<String, (Option<Side>, Option<Side>)> = BTreeMap::new();
    for member in members.iter().filter(|m| m.status == MemberStatus::Active) {
        let Some((_, snap, _)) = included.get(&member.source_entity_id) else {
            continue;
        };
        for row in &snap.ic_operations {
            if row.recorded_side == "A" {
                pairs.entry(row.correlation_id.clone()).or_default().0 = Some(Side {
                    row: Some(row),
                    open_in_window: false,
                    committed_journal_in_window: false,
                    amount_functional: None,
                    due_account_number: None,
                    book_currency: Some(snap.functional_currency.clone()),
                });
            } else {
                pairs.entry(row.correlation_id.clone()).or_default().1 = Some(Side {
                    row: Some(row),
                    open_in_window: false,
                    committed_journal_in_window: false,
                    amount_functional: None,
                    due_account_number: None,
                    book_currency: Some(snap.functional_currency.clone()),
                });
            }
        }
    }
    // Compute each side's in-window openness and due amounts.
    for (_member, snap, _) in included.values() {
        for row in &snap.ic_operations {
            let in_window = |id: Option<Uuid>| {
                id.is_some_and(|jid| snap.journals.iter().any(|j| j.journal_id == jid))
            };
            let committed_in = in_window(row.committed_journal_id);
            let compensated_in = in_window(row.compensation_journal_id);
            let open = committed_in && !compensated_in;
            let due_amount = if open {
                let due_from = snap
                    .ic_accounts
                    .iter()
                    .find(|(r, _, _)| r == "INTERCOMPANY_DUE_FROM");
                let due_to = snap
                    .ic_accounts
                    .iter()
                    .find(|(r, _, _)| r == "INTERCOMPANY_DUE_TO");
                let want = if row.recorded_side == "A" {
                    due_from
                } else {
                    due_to
                };
                want.and_then(|(_, _, acct)| {
                    snap.journals
                        .iter()
                        .find(|j| Some(j.journal_id) == row.committed_journal_id)
                        .and_then(|j| {
                            j.lines
                                .iter()
                                .find(|l| {
                                    l.account_number == *acct
                                        && (l.debit > Decimal::ZERO || l.credit > Decimal::ZERO)
                                })
                                .map(|l| l.debit.max(l.credit))
                        })
                })
            } else {
                None
            };
            let entry = pairs.get_mut(&row.correlation_id);
            if let Some((a, b)) = entry {
                let side = if row.recorded_side == "A" { a } else { b };
                if let Some(s) = side.as_mut() {
                    s.open_in_window = open;
                    s.committed_journal_in_window = committed_in;
                    s.amount_functional = due_amount;
                    s.due_account_number = want_account(row, snap);
                }
            }
        }
    }

    let active_rule = rules.iter().find(|r| r.status == RuleStatus::Active);
    for (correlation_id, (a, b)) in &pairs {
        let a_row = a.as_ref().and_then(|s| s.row);
        let b_row = b.as_ref().and_then(|s| s.row);
        // Both endpoints must be group members for this correlation to be
        // in consolidation scope (out-of-group IC stays a real balance).
        let a_entity = a_row
            .map(|r| r.entity_id)
            .or_else(|| b_row.map(|r| r.counterpart_entity_id));
        let b_entity = b_row
            .map(|r| r.entity_id)
            .or_else(|| a_row.map(|r| r.counterpart_entity_id));
        let (Some(ea), Some(eb)) = (a_entity, b_entity) else {
            continue;
        };
        if !member_entities.contains(&ea) || !member_entities.contains(&eb) {
            // Out-of-group link — disclose neutrality when the in-scope
            // side touches this run's window.
            if a.as_ref().map(|s| s.open_in_window).unwrap_or(false)
                || b.as_ref().map(|s| s.open_in_window).unwrap_or(false)
            {
                // fall through to recording below (NEUTRAL)
            } else {
                continue;
            }
            out.eliminations.push(EliminationOut {
                elimination_id: effect_identity(command_id, &format!("cons-elim:{correlation_id}")),
                rule_id: None,
                correlation_id: correlation_id.clone(),
                entity_a: ea,
                entity_b: eb,
                operation_id_a: a_row.map(|r| r.operation_id),
                operation_id_b: b_row.map(|r| r.operation_id),
                cons_journal_id: None,
                status: EliminationStatus::Neutral,
                reason: Some("counterpart_out_of_group".into()),
                amount_reporting: None,
                detail: json!({}),
            });
            continue;
        }
        let a_open = a.as_ref().map(|s| s.open_in_window).unwrap_or(false);
        let b_open = b.as_ref().map(|s| s.open_in_window).unwrap_or(false);
        let a_in = a
            .as_ref()
            .map(|s| s.committed_journal_in_window)
            .unwrap_or(false);
        let b_in = b
            .as_ref()
            .map(|s| s.committed_journal_in_window)
            .unwrap_or(false);

        let entry_for = |status: EliminationStatus,
                         reason: Option<String>,
                         detail: serde_json::Value| {
            EliminationOut {
                elimination_id: effect_identity(command_id, &format!("cons-elim:{correlation_id}")),
                rule_id: None,
                correlation_id: correlation_id.clone(),
                entity_a: ea,
                entity_b: eb,
                operation_id_a: a_row.map(|r| r.operation_id),
                operation_id_b: b_row.map(|r| r.operation_id),
                cons_journal_id: None,
                status,
                reason,
                amount_reporting: None,
                detail,
            }
        };

        match (a_row, b_row) {
            (None, _) | (_, None) if a_in || b_in || a_open || b_open => {
                let reason = if a_row.is_none() || b_row.is_none() {
                    "ic_counterpart_row_missing"
                } else {
                    "ic_unresolved"
                };
                out.blockers.push(json!({
                    "kind": blocker::IC_UNRESOLVED,
                    "correlation_id": correlation_id,
                    "reason": reason,
                }));
                out.eliminations.push(entry_for(
                    EliminationStatus::Unresolved,
                    Some(reason.into()),
                    json!({}),
                ));
            }
            _ => {}
        }
        if a_row.is_none() || b_row.is_none() {
            continue;
        }
        match (a_open, b_open) {
            (true, true) => {
                let Some(rule) = active_rule else {
                    out.blockers.push(json!({
                        "kind": blocker::ELIMINATION_RULE_MISSING,
                        "correlation_id": correlation_id,
                    }));
                    out.eliminations.push(entry_for(
                        EliminationStatus::Unresolved,
                        Some("elimination_rule_missing".into()),
                        json!({}),
                    ));
                    continue;
                };
                let a_amt = a.as_ref().and_then(|s| s.amount_functional);
                let b_amt = b.as_ref().and_then(|s| s.amount_functional);
                let a_fn = CurrencyCode::parse(
                    a.as_ref()
                        .and_then(|s| s.book_currency.clone())
                        .unwrap_or_default()
                        .as_str(),
                )
                .map_err(|_| ConsError::dependency("a_currency_decode"))?;
                let b_fn = CurrencyCode::parse(
                    b.as_ref()
                        .and_then(|s| s.book_currency.clone())
                        .unwrap_or_default()
                        .as_str(),
                )
                .map_err(|_| ConsError::dependency("b_currency_decode"))?;
                match (a_amt, b_amt) {
                    (Some(aa), Some(bb)) => {
                        let (a_rep, _, a_rate) = translate(aa, &a_fn, &reporting, rates)?;
                        let (b_rep, _, b_rate) = translate(bb, &b_fn, &reporting, rates)?;
                        if a_rep != b_rep {
                            out.blockers.push(json!({
                                "kind": blocker::IC_UNRESOLVED,
                                "correlation_id": correlation_id,
                                "reason": "ic_amount_mismatch",
                                "a_reporting": format_money(&a_rep),
                                "b_reporting": format_money(&b_rep),
                            }));
                            let mut e = entry_for(
                                EliminationStatus::Unresolved,
                                Some("ic_amount_mismatch".into()),
                                json!({
                                    "a_reporting": format_money(&a_rep),
                                    "b_reporting": format_money(&b_rep),
                                }),
                            );
                            e.amount_reporting = Some(a_rep.min(b_rep));
                            out.eliminations.push(e);
                            continue;
                        }
                        // Post the elimination journal — DR the group's
                        // due-to, CR the group's due-from, each leg citing
                        // its side's committed journal.
                        let ej = effect_identity(
                            command_id,
                            &format!("cons-elim-journal:{correlation_id}"),
                        );
                        let mut e = entry_for(EliminationStatus::Eliminated, None, json!({}));
                        e.rule_id = Some(rule.rule_id);
                        e.cons_journal_id = Some(ej);
                        e.amount_reporting = Some(a_rep);
                        e.detail = json!({
                            "kind": "IC_DUE_TO_DUE_FROM",
                            "a_reporting": format_money(&a_rep),
                            "b_reporting": format_money(&b_rep),
                        });
                        let (a_rv, a_rid) = a_rate.unzip();
                        let (b_rv, b_rid) = b_rate.unzip();
                        out.journals.push(ConsJournalOut {
                            cons_journal_id: ej,
                            journal_kind: ConsJournalKind::Elimination,
                            source_entity_id: None,
                            source_book_id: None,
                            source_journal_id: None,
                            description: format!(
                                "eliminate intercompany {correlation_id} ({ea} ↔ {eb})"
                            ),
                            lines: vec![
                                ConsLine {
                                    cons_line_id: effect_identity(
                                        command_id,
                                        &format!("cons-elim-line:{correlation_id}:0"),
                                    ),
                                    cons_journal_id: ej,
                                    run_id,
                                    ordinal: 0,
                                    line_kind: ConsLineKind::Elimination,
                                    group_account_number: rule.due_to_group_account.clone(),
                                    debit: b_rep,
                                    credit: Decimal::ZERO,
                                    currency: reporting.as_str().to_string(),
                                    source_entity_id: Some(eb),
                                    source_book_id: b_row.map(|r| r.book_id),
                                    source_journal_id: b_row.and_then(|r| r.committed_journal_id),
                                    source_line_id: None,
                                    source_account_number: b
                                        .as_ref()
                                        .and_then(|s| s.due_account_number.clone()),
                                    source_debit: None,
                                    source_credit: Some(bb),
                                    source_currency: Some(b_fn.as_str().to_string()),
                                    rate_version_id: b_rv,
                                    rate_id: b_rid,
                                    detail: json!({"role": "INTERCOMPANY_DUE_TO", "correlation_id": correlation_id}),
                                },
                                ConsLine {
                                    cons_line_id: effect_identity(
                                        command_id,
                                        &format!("cons-elim-line:{correlation_id}:1"),
                                    ),
                                    cons_journal_id: ej,
                                    run_id,
                                    ordinal: 1,
                                    line_kind: ConsLineKind::Elimination,
                                    group_account_number: rule.due_from_group_account.clone(),
                                    debit: Decimal::ZERO,
                                    credit: a_rep,
                                    currency: reporting.as_str().to_string(),
                                    source_entity_id: Some(ea),
                                    source_book_id: a_row.map(|r| r.book_id),
                                    source_journal_id: a_row.and_then(|r| r.committed_journal_id),
                                    source_line_id: None,
                                    source_account_number: a
                                        .as_ref()
                                        .and_then(|s| s.due_account_number.clone()),
                                    source_debit: Some(aa),
                                    source_credit: None,
                                    source_currency: Some(a_fn.as_str().to_string()),
                                    rate_version_id: a_rv,
                                    rate_id: a_rid,
                                    detail: json!({"role": "INTERCOMPANY_DUE_FROM", "correlation_id": correlation_id}),
                                },
                            ],
                        });
                        out.line_count += 2;
                        out.eliminations.push(e);
                    }
                    _ => {
                        out.blockers.push(json!({
                            "kind": blocker::IC_UNRESOLVED,
                            "correlation_id": correlation_id,
                            "reason": "ic_due_account_unresolved",
                        }));
                        out.eliminations.push(entry_for(
                            EliminationStatus::Unresolved,
                            Some("ic_due_account_unresolved".into()),
                            json!({}),
                        ));
                    }
                }
            }
            (true, false) | (false, true) => {
                out.blockers.push(json!({
                    "kind": blocker::IC_UNRESOLVED,
                    "correlation_id": correlation_id,
                    "reason": "ic_half_open",
                }));
                out.eliminations.push(entry_for(
                    EliminationStatus::Unresolved,
                    Some("ic_half_open".into()),
                    json!({
                        "a_open_in_window": a_open,
                        "b_open_in_window": b_open,
                        "a_state": a_row.map(|r| r.state.clone()),
                        "b_state": b_row.map(|r| r.state.clone()),
                    }),
                ));
            }
            (false, false) => {
                if a_in || b_in {
                    out.eliminations.push(entry_for(
                        EliminationStatus::Neutral,
                        Some("net_zero_in_window".into()),
                        json!({
                            "a_state": a_row.map(|r| r.state.clone()),
                            "b_state": b_row.map(|r| r.state.clone()),
                        }),
                    ));
                }
            }
        }
    }
    out.manifest_digest = manifest_digest(&out.sources);
    Ok(out)
}

fn want_account(row: &super::snapshot::IcRow, snap: &SourceSnapshot) -> Option<String> {
    let role = if row.recorded_side == "A" {
        "INTERCOMPANY_DUE_FROM"
    } else {
        "INTERCOMPANY_DUE_TO"
    };
    snap.ic_accounts
        .iter()
        .find(|(r, _, _)| r == role)
        .map(|(_, _, a)| a.clone())
}
