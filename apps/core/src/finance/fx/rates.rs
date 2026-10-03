//! Stored rate provenance — feed publications and approved manual rates
//! land in `fx_rate_versions`/`fx_rates` as append-only facts; resolution
//! binds the newest version effective on or before the value date (or an
//! explicitly named version) and the bound version id travels onto every
//! conversion it priced. A feed update creates a NEW version — posted
//! rows keep their bound version forever (§14.1).

use sea_orm::DatabaseTransaction;
use uuid::Uuid;

use crate::finance::commands::uow::Invocation;
use crate::finance::context::values::{CurrencyCode, FxRate};
use crate::finance::context::AccountingDate;

use super::digest;
use super::error::FxError;
use super::rows;
use super::types::*;

/// The `source_name` manual rates carry.
pub const MANUAL_SOURCE: &str = "manual";

/// Outcome of `fx.rates.publish` / `fx.rates.manual`.
pub struct PublishOutcome {
    pub version: RateVersion,
    /// `true` when the command key replayed or the natural key converged
    /// (the version already existed with identical material).
    pub converged: bool,
    /// The rate rows now under the version (existing + inserted, in pair
    /// order).
    pub rates: Vec<StoredRate>,
    pub result: serde_json::Value,
}

fn parse_currency(raw: &str, what: &str) -> Result<CurrencyCode, FxError> {
    let normalized = raw.trim().to_uppercase();
    CurrencyCode::parse(&normalized)
        .map_err(|_| FxError::forbidden(format!("{what}:invalid_currency:{normalized}")))
}

fn check_label(raw: &str, what: &str) -> Result<String, FxError> {
    let label = raw.trim();
    if label.is_empty() || label.len() > 63 {
        return Err(FxError::forbidden(format!("{what}:label_length")));
    }
    Ok(label.to_string())
}

/// Validate one published rate line into a `StoredRate` (bounds via
/// `FxRate::new` — scale ≤12, magnitude < 1e4, strictly positive, never
/// a same-currency non-identity).
fn build_rate(
    entity_id: &Uuid,
    version_id: &Uuid,
    command_id: &Uuid,
    line: &RateLine,
) -> Result<StoredRate, FxError> {
    let base = parse_currency(&line.base_currency, "base_currency")?;
    let quote = parse_currency(&line.quote_currency, "quote_currency")?;
    if base == quote {
        return Err(FxError::forbidden("rate:identity_pair"));
    }
    FxRate::new(line.rate, base, quote).map_err(|e| FxError::forbidden(format!("rate:{e:?}")))?;
    Ok(StoredRate {
        rate_id: digest::rate_identity(version_id, base.as_str(), quote.as_str()),
        rate_version_id: *version_id,
        entity_id: *entity_id,
        base_currency: base.as_str().to_string(),
        quote_currency: quote.as_str().to_string(),
        rate: line.rate,
        value_date: line.value_date,
        created_command_id: *command_id,
        created_at: None,
    })
}

/// `fx.rates.publish` — a feed drop. Idempotent on the natural key: a
/// convergent replay (same version label, identical lines) returns the
/// stored version; same label with ANY different material is an
/// `IDEMPOTENCY_CONFLICT` — a feed never rewrites a published version.
pub async fn publish(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &RatePublishSpec,
) -> Result<PublishOutcome, FxError> {
    let entity_id = inv.context.entity_id();
    if spec.lines.is_empty() {
        return Err(FxError::forbidden("lines:empty"));
    }
    if spec.lines.len() > 512 {
        return Err(FxError::forbidden("lines:bound:512"));
    }
    let source_name = check_label(&spec.source_name, "source_name")?;
    let version_label = check_label(&spec.version_label, "version_label")?;
    let version_id =
        digest::rate_version_identity(&entity_id, "FEED", &source_name, &version_label);
    let detail = serde_json::json!({
        "note": spec.note,
    });
    let (version, created) = rows::insert_version(
        tx,
        &RateVersion {
            rate_version_id: version_id,
            entity_id,
            source: RateSource::Feed,
            source_name: source_name.clone(),
            version_label: version_label.clone(),
            effective_date: spec.effective_date,
            approved_by_kind: None,
            approved_by_id: None,
            detail,
            created_command_id: inv.command_id,
            created_at: None,
            seq: 0,
        },
    )
    .await?;

    let mut inserted = Vec::with_capacity(spec.lines.len());
    for line in &spec.lines {
        inserted.push(build_rate(&entity_id, &version_id, &inv.command_id, line)?);
    }

    if created {
        for r in &inserted {
            if !rows::insert_rate(tx, r).await? {
                // Two lines in one publication named the same pair —
                // that's a label-level material conflict inside the spec.
                return Err(FxError::forbidden(format!(
                    "rate:duplicate_pair:{}:{}",
                    r.base_currency, r.quote_currency
                )));
            }
        }
        Ok(PublishOutcome {
            result: version_result(&version, inserted.len(), false),
            version,
            converged: false,
            rates: inserted,
        })
    } else {
        // Natural-key converge: every stored row must match the spec
        // material exactly — a divergent line under an existing label is
        // a conflict, never an update.
        let existing = rows::list_rates_in_version(tx, &version.rate_version_id).await?;
        if existing.len() != inserted.len() {
            return Err(FxError::idempotency_conflict(
                "fx_rate_version",
                version_label,
            ));
        }
        for (want, have) in inserted.iter().zip(existing.iter()) {
            if want.base_currency != have.base_currency
                || want.quote_currency != have.quote_currency
                || want.rate != have.rate
                || want.value_date != have.value_date
            {
                return Err(FxError::idempotency_conflict(
                    "fx_rate_version",
                    version_label,
                ));
            }
        }
        Ok(PublishOutcome {
            result: version_result(&version, existing.len(), true),
            version,
            converged: true,
            rates: existing,
        })
    }
}

/// `fx.rates.manual` — one approved manual rate. The caller IS the
/// approver (the capability gate ran at the service layer); the principal
/// is recorded on the version row as provenance.
pub async fn publish_manual(
    tx: &DatabaseTransaction,
    inv: &Invocation,
    spec: &ManualRateSpec,
) -> Result<PublishOutcome, FxError> {
    let entity_id = inv.context.entity_id();
    let version_label = check_label(&spec.version_label, "version_label")?;
    if spec.note.trim().is_empty() {
        return Err(FxError::forbidden("note:empty"));
    }
    let base = parse_currency(&spec.base_currency, "base_currency")?;
    let quote = parse_currency(&spec.quote_currency, "quote_currency")?;
    FxRate::new(spec.rate, base, quote).map_err(|e| FxError::forbidden(format!("rate:{e:?}")))?;

    let approver = inv.context.principal();
    let version_id =
        digest::rate_version_identity(&entity_id, "MANUAL", MANUAL_SOURCE, &version_label);
    let (version, created) = rows::insert_version(
        tx,
        &RateVersion {
            rate_version_id: version_id,
            entity_id,
            source: RateSource::Manual,
            source_name: MANUAL_SOURCE.to_string(),
            version_label: version_label.clone(),
            effective_date: spec.effective_date,
            approved_by_kind: Some(approver.kind_str().to_string()),
            approved_by_id: Some(approver.id()),
            detail: serde_json::json!({ "note": spec.note }),
            created_command_id: inv.command_id,
            created_at: None,
            seq: 0,
        },
    )
    .await?;

    let rate = StoredRate {
        rate_id: digest::rate_identity(&version_id, base.as_str(), quote.as_str()),
        rate_version_id: version_id,
        entity_id,
        base_currency: base.as_str().to_string(),
        quote_currency: quote.as_str().to_string(),
        rate: spec.rate,
        value_date: spec.effective_date,
        created_command_id: inv.command_id,
        created_at: None,
    };

    if created {
        rows::insert_rate(tx, &rate).await?;
        Ok(PublishOutcome {
            result: version_result(&version, 1, false),
            version,
            converged: false,
            rates: vec![rate],
        })
    } else {
        let existing = rows::list_rates_in_version(tx, &version.rate_version_id).await?;
        let matches = existing.len() == 1
            && existing[0].base_currency == rate.base_currency
            && existing[0].quote_currency == rate.quote_currency
            && existing[0].rate == rate.rate
            && existing[0].value_date == rate.value_date;
        if !matches {
            return Err(FxError::idempotency_conflict(
                "fx_rate_version",
                version_label,
            ));
        }
        Ok(PublishOutcome {
            result: version_result(&version, 1, true),
            version,
            converged: true,
            rates: existing,
        })
    }
}

fn version_result(v: &RateVersion, count: usize, converged: bool) -> serde_json::Value {
    serde_json::json!({
        "rate_version_id": v.rate_version_id.to_string(),
        "source": v.source.as_str(),
        "source_name": v.source_name,
        "version_label": v.version_label,
        "effective_date": v.effective_date.to_db_string(),
        "rate_count": count,
        "converged": converged,
        "approved_by_id": v.approved_by_id.map(|u| u.to_string()),
    })
}

/// Resolve the rate for `(transaction → functional)` at a value date.
///
/// Order: an explicit `rate_version_id` pins the version exactly (the
/// stored pair must exist — a pinned version without the pair is a
/// `RATE_REQUIRED`, never a fallback). Otherwise the newest version
/// effective on or before `value_date` wins. The stored direction may be
/// `tx→fn` or `fn→tx` — an inverse row inverts exactly via
/// `FxRate::inverse()`.
///
/// `None` means no stored rate exists — callers map it to
/// `RATE_REQUIRED` (block or require an approved manual rate).
pub async fn resolve(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    transaction_currency: &CurrencyCode,
    functional_currency: &CurrencyCode,
    rate_version_id: Option<Uuid>,
    value_date: &AccountingDate,
) -> Result<Option<BoundRate>, FxError> {
    if transaction_currency == functional_currency {
        return Err(FxError::forbidden("resolve:identity_pair"));
    }
    let (base, quote) = (transaction_currency.as_str(), functional_currency.as_str());
    let direct = match rate_version_id {
        Some(v) => rows::get_rate_in_version(tx, &v, base, quote).await?,
        None => rows::resolve_rate(tx, entity_id, base, quote, value_date).await?,
    };
    if let Some(stored) = direct {
        let rate = FxRate::new(stored.rate, *transaction_currency, *functional_currency)
            .map_err(|e| FxError::dependency(format!("stored_rate_decode:{e:?}")))?;
        return Ok(Some(BoundRate {
            rate_version_id: stored.rate_version_id,
            rate_id: stored.rate_id,
            rate,
            direction: crate::finance::context::values::ConversionDirection::BaseToQuote,
            value_date: stored.value_date,
        }));
    }
    let inverse = match rate_version_id {
        Some(v) => rows::get_rate_in_version(tx, &v, quote, base).await?,
        None => rows::resolve_rate(tx, entity_id, quote, base, value_date).await?,
    };
    if let Some(stored) = inverse {
        let stored_rate = FxRate::new(stored.rate, *functional_currency, *transaction_currency)
            .map_err(|e| FxError::dependency(format!("stored_rate_decode:{e:?}")))?;
        let rate = stored_rate
            .inverse()
            .map_err(|e| FxError::dependency(format!("stored_rate_inverse:{e:?}")))?;
        return Ok(Some(BoundRate {
            rate_version_id: stored.rate_version_id,
            rate_id: stored.rate_id,
            rate,
            direction: crate::finance::context::values::ConversionDirection::QuoteToBase,
            value_date: stored.value_date,
        }));
    }
    Ok(None)
}

/// `resolve` + the missing-rate gate: `RATE_REQUIRED` names the pair and
/// the value date, never falls back (§14.1).
pub async fn require_bound(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    transaction_currency: &CurrencyCode,
    functional_currency: &CurrencyCode,
    rate_version_id: Option<Uuid>,
    value_date: &AccountingDate,
) -> Result<BoundRate, FxError> {
    resolve(
        tx,
        entity_id,
        transaction_currency,
        functional_currency,
        rate_version_id,
        value_date,
    )
    .await?
    .ok_or_else(|| {
        FxError::rate_required(format!(
            "{}:{}@{}",
            transaction_currency.as_str(),
            functional_currency.as_str(),
            value_date.to_db_string()
        ))
    })
}
