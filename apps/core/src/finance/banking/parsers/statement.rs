//! What the balance-carrying statement parsers (`mt940`, `camt053`) share:
//! exact decimal text and the opening-to-closing balance report.
//!
//! Nothing here touches a binary float: amounts are validated as text and
//! summed as `rust_decimal::Decimal`.

use rust_decimal::Decimal;

use super::ParsedRow;
use crate::finance::context::{CurrencyCode, Money};

/// Longest plain decimal text accepted before it is parsed.
const MAX_DECIMAL_TEXT: usize = 40;

/// An exact decimal from plain text: ASCII digits with at most one `.`, no
/// sign, no exponent, no grouping. `None` for anything else.
pub(super) fn plain_decimal(text: &str) -> Option<Decimal> {
    let t = text.trim();
    if t.is_empty() || t.len() > MAX_DECIMAL_TEXT {
        return None;
    }
    let mut dots = 0usize;
    let mut digits = 0usize;
    for b in t.bytes() {
        match b {
            b'0'..=b'9' => digits += 1,
            b'.' => dots += 1,
            _ => return None,
        }
    }
    if digits == 0 || dots > 1 || t.starts_with('.') || t.ends_with('.') {
        return None;
    }
    Decimal::from_str_exact(t).ok()
}

/// `Ok(text)` when `amount` is plain decimal text inside the money domain of
/// `currency` (`NUMERIC(28,4)`), else the row-level reason.
pub(super) fn money_text(amount: &str, currency: &str) -> Result<String, &'static str> {
    let t = amount.trim();
    if plain_decimal(t).is_none() {
        return Err("amount:not_a_decimal");
    }
    let code = CurrencyCode::parse(currency).map_err(|_| "currency:invalid")?;
    Money::parse(t, code).map_err(|_| "amount:out_of_domain")?;
    Ok(t.to_string())
}

/// A signed balance: credit balances are positive, debit balances negative.
pub(super) fn signed(amount: Decimal, credit: bool) -> Decimal {
    if credit {
        amount
    } else {
        -amount
    }
}

/// The line the import record keeps about statement `n` (1-based): whether its
/// rows carry the opening balance to the closing balance.
///
/// * `balance_reconciled:statement<n>`
/// * `balance_mismatch:statement<n>:expected:<closing>:computed:<sum>` (exact
///   decimal text)
/// * `balance_unchecked:statement<n>:<why>` when a balance is missing or a row
///   could not be read (a partial sum would be a false alarm).
pub(super) fn balance_note<'a>(
    n: usize,
    opening: Option<Decimal>,
    closing: Option<Decimal>,
    rows: impl Iterator<Item = &'a ParsedRow>,
) -> String {
    let (Some(opening), Some(closing)) = (opening, closing) else {
        let why = if opening.is_none() {
            "no_opening_balance"
        } else {
            "no_closing_balance"
        };
        return format!("balance_unchecked:statement{n}:{why}");
    };
    let mut computed = opening;
    for row in rows {
        if row.parse_error.is_some() {
            return format!("balance_unchecked:statement{n}:malformed_rows");
        }
        let amount = row.amount.as_deref().and_then(plain_decimal);
        let (Some(amount), Some(direction)) = (amount, row.direction.as_deref()) else {
            return format!("balance_unchecked:statement{n}:malformed_rows");
        };
        let Some(next) = computed.checked_add(signed(amount, direction == "CREDIT")) else {
            return format!("balance_unchecked:statement{n}:sum_out_of_range");
        };
        computed = next;
    }
    if computed == closing {
        format!("balance_reconciled:statement{n}")
    } else {
        // Exact decimal text: rounding to display money could hide the
        // difference being reported.
        format!(
            "balance_mismatch:statement{n}:expected:{}:computed:{}",
            closing.normalize(),
            computed.normalize()
        )
    }
}

/// Join wrapped text: a chunk that fills the format's line width was cut
/// mid-text, so the next chunk continues it; a shorter chunk ended a phrase.
pub(super) fn join_wrapped(chunks: &[&str], width: usize) -> String {
    let mut out = String::new();
    let mut previous_full = false;
    for chunk in chunks {
        let piece = chunk.trim_end_matches(['\r', '\n']);
        if piece.trim().is_empty() {
            previous_full = false;
            continue;
        }
        if !out.is_empty() && !previous_full {
            out.push(' ');
        }
        out.push_str(piece);
        previous_full = piece.chars().count() >= width;
    }
    collapse(&out)
}

/// Trim and collapse every run of white space to one space.
pub(super) fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `None` for blank text.
pub(super) fn non_blank(text: String) -> Option<String> {
    let t = collapse(&text);
    (!t.is_empty()).then_some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(amount: &str, direction: &str) -> ParsedRow {
        let mut r = ParsedRow::empty(1);
        r.amount = Some(amount.to_string());
        r.direction = Some(direction.to_string());
        r
    }

    #[test]
    fn plain_decimals_are_exact_text() {
        assert_eq!(plain_decimal("1234.56"), Some(Decimal::new(123456, 2)));
        assert_eq!(plain_decimal("0.10"), Some(Decimal::new(10, 2)));
        assert_eq!(plain_decimal("7"), Some(Decimal::new(7, 0)));
        for bad in [
            "", " ", "-1", "+1", "1e3", "1,5", "1.2.3", ".5", "5.", "١٢", "NaN", "0x10",
        ] {
            assert_eq!(plain_decimal(bad), None, "{bad}");
        }
        assert_eq!(plain_decimal(&"9".repeat(60)), None);
    }

    #[test]
    fn money_text_keeps_to_the_money_domain() {
        assert_eq!(money_text("125.50", "EUR").as_deref(), Ok("125.50"));
        assert_eq!(money_text("1.23456", "EUR"), Err("amount:out_of_domain"));
        assert_eq!(money_text("12", "eur"), Err("currency:invalid"));
        assert_eq!(money_text("1,5", "EUR"), Err("amount:not_a_decimal"));
    }

    #[test]
    fn the_balance_note_says_what_was_found() {
        let rows = vec![row("100.00", "CREDIT"), row("30.25", "DEBIT")];
        let d = |s: &str| plain_decimal(s);
        assert_eq!(
            balance_note(1, d("10"), d("79.75"), rows.iter()),
            "balance_reconciled:statement1"
        );
        assert_eq!(
            balance_note(2, d("10"), d("80"), rows.iter()),
            "balance_mismatch:statement2:expected:80:computed:79.75"
        );
        assert_eq!(
            balance_note(1, None, d("80"), rows.iter()),
            "balance_unchecked:statement1:no_opening_balance"
        );
        assert_eq!(
            balance_note(1, d("1"), None, rows.iter()),
            "balance_unchecked:statement1:no_closing_balance"
        );
        let mut broken = rows.clone();
        broken[1].parse_error = Some("amount:x".into());
        assert_eq!(
            balance_note(1, d("10"), d("80"), broken.iter()),
            "balance_unchecked:statement1:malformed_rows"
        );
        // A debit opening balance is negative.
        assert_eq!(
            balance_note(
                1,
                d("50").map(|v| signed(v, false)),
                d("19.75"),
                rows.iter()
            ),
            "balance_reconciled:statement1"
        );
    }

    #[test]
    fn wrapped_text_is_rejoined() {
        assert_eq!(join_wrapped(&["abcde", "fgh", "ij"], 5), "abcdefgh ij");
        assert_eq!(join_wrapped(&["ab ", "", " cd"], 5), "ab cd");
        assert_eq!(collapse("  a \t b\n c "), "a b c");
        assert_eq!(non_blank("   ".into()), None);
    }
}
