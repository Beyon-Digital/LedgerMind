//! What a tax pack says about returns (`india-gst-returns` requirements 1.4 and
//! 5.2): when each form is due, and which published file format an import or an
//! export follows. Both are data with the official page they were read from, so
//! a change of rule arrives as a new pack version and never as code.

use chrono::{Datelike, Months, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::tax::pack::PackError;

/// The return forms a rule may name.
pub const FORMS: &[&str] = &["GSTR1", "GSTR3B"];
/// The filing frequencies a rule may name.
pub const FREQUENCIES: &[&str] = &["MONTHLY", "QUARTERLY"];
/// The file formats a pack may pin.
pub const FILE_KEYS: &[&str] = &["gstr1-portal-json", "gstr3b-portal-json", "gstr2b-json"];

/// A due day that holds for some states only.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StateGroup {
    pub day: u32,
    /// Two-digit state codes, as a GSTIN begins with them.
    pub states: Vec<String>,
}

/// When one form is due for one filing frequency, over a window of period ends.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DueRule {
    /// One of [`FORMS`].
    pub form: String,
    /// One of [`FREQUENCIES`].
    pub frequency: String,
    /// Months between the last month of the period and the month it is due in.
    pub month_offset: u32,
    /// The due day for every state, or none when it depends on the state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub state_groups: Vec<StateGroup>,
    /// First period end the rule covers; `None` = unbounded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_from: Option<String>,
    /// Last period end the rule covers; `None` = unbounded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_to: Option<String>,
    pub source_ref: String,
    /// The day the source was read, `YYYY-MM-DD`.
    pub accessed_on: String,
}

impl DueRule {
    fn covers(&self, period_end: &str) -> bool {
        self.effective_from
            .as_deref()
            .is_none_or(|from| from <= period_end)
            && self
                .effective_to
                .as_deref()
                .is_none_or(|to| period_end <= to)
    }

    /// The due day for a state, when the rule names one.
    fn day_for(&self, state: &str) -> Option<u32> {
        self.day.or_else(|| {
            self.state_groups
                .iter()
                .find(|g| g.states.iter().any(|s| s == state))
                .map(|g| g.day)
        })
    }
}

/// A published file format, pinned to the version that was read.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReturnFile {
    /// One of [`FILE_KEYS`].
    pub key: String,
    pub schema_version: String,
    pub source_url: String,
    /// SHA-256 of the published schema document, lowercase hex.
    pub sha256: String,
    /// What a person should know before relying on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub accessed_on: String,
}

/// The date a form is due for the period ending on `period_end`, for a
/// registration in `state`. `None` when the pack states no rule: a date is
/// never guessed.
pub fn due_date(
    rules: &[DueRule],
    form: &str,
    frequency: &str,
    period_end: NaiveDate,
    state: &str,
) -> Option<NaiveDate> {
    let end = period_end.format("%Y-%m-%d").to_string();
    let rule = rules
        .iter()
        .find(|r| r.form == form && r.frequency == frequency && r.covers(&end))?;
    let day = rule.day_for(state)?;
    period_end
        .with_day(1)?
        .checked_add_months(Months::new(rule.month_offset))?
        .with_day(day)
}

fn is_date(s: &str) -> bool {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok_and(|d| d.format("%Y-%m-%d").to_string() == s)
}

/// Structural checks of a pack's return data.
pub fn validate(pack: &str, rules: &[DueRule], files: &[ReturnFile]) -> Result<(), PackError> {
    for (i, r) in rules.iter().enumerate() {
        let bad = |what: &str| {
            PackError(format!(
                "pack {pack}: due rule {} {}: {what}",
                r.form, r.frequency
            ))
        };
        if !FORMS.contains(&r.form.as_str()) {
            return Err(bad("unknown form"));
        }
        if !FREQUENCIES.contains(&r.frequency.as_str()) {
            return Err(bad("unknown frequency"));
        }
        if !(1..=12).contains(&r.month_offset) {
            return Err(bad("month_offset must be 1 to 12"));
        }
        if r.day.is_some() != r.state_groups.is_empty() {
            return Err(bad("name one day, or a day per group of states"));
        }
        // Every month has 28 days, so a due date always exists.
        let mut days = r.day.iter().chain(r.state_groups.iter().map(|g| &g.day));
        if days.any(|d| !(1..=28).contains(d)) {
            return Err(bad("the due day must be 1 to 28"));
        }
        let mut states: Vec<&String> = r.state_groups.iter().flat_map(|g| &g.states).collect();
        let named = states.len();
        states.sort();
        states.dedup();
        if states.len() != named
            || states
                .iter()
                .any(|s| s.len() != 2 || !s.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err(bad("states must be distinct two-digit codes"));
        }
        for date in [&r.effective_from, &r.effective_to].into_iter().flatten() {
            if !is_date(date) {
                return Err(bad("the window must be written YYYY-MM-DD"));
            }
        }
        if let (Some(from), Some(to)) = (&r.effective_from, &r.effective_to) {
            if from > to {
                return Err(bad("inverted effective window"));
            }
        }
        let source = r.source_ref.trim();
        if source.is_empty() || source.chars().count() > 256 || !is_date(&r.accessed_on) {
            return Err(bad("a rule needs its source and the day it was read"));
        }
        let open = |d: &Option<String>, unbounded: &str| {
            d.clone().unwrap_or_else(|| unbounded.to_string())
        };
        let overlaps = rules[i + 1..].iter().any(|o| {
            o.form == r.form
                && o.frequency == r.frequency
                && open(&o.effective_from, "0000-00-00") <= open(&r.effective_to, "9999-99-99")
                && open(&r.effective_from, "0000-00-00") <= open(&o.effective_to, "9999-99-99")
        });
        if overlaps {
            return Err(bad("two rules overlap in time"));
        }
    }
    for (i, f) in files.iter().enumerate() {
        let bad = |what: &str| PackError(format!("pack {pack}: return file {}: {what}", f.key));
        if !FILE_KEYS.contains(&f.key.as_str()) {
            return Err(bad("unknown key"));
        }
        if files[i + 1..].iter().any(|o| o.key == f.key) {
            return Err(bad("named twice"));
        }
        if f.schema_version.trim().is_empty() || f.schema_version.len() > 31 {
            return Err(bad("schema_version must be 1 to 31 characters"));
        }
        if !f.source_url.starts_with("https://") || f.source_url.len() > 256 {
            return Err(bad("source_url must be an https address"));
        }
        if f.sha256.len() != 64
            || !f
                .sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(bad("sha256 must be 64 lowercase hex digits"));
        }
        if !is_date(&f.accessed_on) {
            return Err(bad("accessed_on must be written YYYY-MM-DD"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(form: &str, day: u32) -> DueRule {
        DueRule {
            form: form.into(),
            frequency: "MONTHLY".into(),
            month_offset: 1,
            day: Some(day),
            state_groups: vec![],
            effective_from: Some("2021-01-01".into()),
            effective_to: None,
            source_ref: "test".into(),
            accessed_on: "2026-12-25".into(),
        }
    }

    #[test]
    fn a_rule_is_refused_when_it_cannot_give_one_date() {
        assert!(validate("p", &[rule("GSTR1", 11), rule("GSTR3B", 20)], &[]).is_ok());
        assert!(validate("p", &[rule("GSTR1", 11), rule("GSTR1", 12)], &[]).is_err());
        assert!(validate("p", &[rule("GSTR9", 11)], &[]).is_err());
        assert!(validate("p", &[rule("GSTR1", 30)], &[]).is_err());
        let mut both = rule("GSTR1", 11);
        both.state_groups = vec![StateGroup {
            day: 22,
            states: vec!["27".into()],
        }];
        assert!(validate("p", &[both.clone()], &[]).is_err());
        both.day = None;
        assert!(validate("p", &[both.clone()], &[]).is_ok());
        both.state_groups.push(StateGroup {
            day: 24,
            states: vec!["27".into()],
        });
        assert!(validate("p", &[both], &[]).is_err());
    }

    #[test]
    fn a_period_no_rule_covers_has_no_date() {
        let end = NaiveDate::from_ymd_opt(2020, 11, 30).unwrap();
        assert_eq!(
            due_date(&[rule("GSTR1", 11)], "GSTR1", "MONTHLY", end, "27"),
            None
        );
        let end = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
        assert_eq!(
            due_date(&[rule("GSTR1", 11)], "GSTR1", "MONTHLY", end, "27"),
            NaiveDate::from_ymd_opt(2027, 1, 11)
        );
        assert_eq!(
            due_date(&[rule("GSTR1", 11)], "GSTR3B", "MONTHLY", end, "27"),
            None
        );
    }
}
