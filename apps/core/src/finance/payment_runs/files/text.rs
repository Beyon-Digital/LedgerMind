//! Text and amounts as payment files carry them.

use rust_decimal::Decimal;

use crate::finance::context::CurrencyCode;
use crate::render::format_money;

/// ISO 20022 amounts hold 18 digits in all.
const MAX_AMOUNT_DIGITS: usize = 18;

/// The unaccented letters of a Latin letter; `None` when it has none.
fn plain(c: char) -> Option<&'static str> {
    Some(match c {
        'À'..='Å' | 'Ā' | 'Ă' | 'Ą' => "A",
        'à'..='å' | 'ā' | 'ă' | 'ą' => "a",
        'Æ' => "AE",
        'æ' => "ae",
        'Ç' | 'Ć' | 'Ĉ' | 'Ċ' | 'Č' => "C",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'Ď' | 'Đ' | 'Ð' => "D",
        'ď' | 'đ' | 'ð' => "d",
        'È'..='Ë' | 'Ē' | 'Ĕ' | 'Ė' | 'Ę' | 'Ě' => "E",
        'è'..='ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'Ĝ' | 'Ğ' | 'Ġ' | 'Ģ' => "G",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'Ì'..='Ï' | 'Ĩ' | 'Ī' | 'Ĭ' | 'Į' | 'İ' => "I",
        'ì'..='ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
        'Ĺ' | 'Ļ' | 'Ľ' | 'Ł' => "L",
        'ĺ' | 'ļ' | 'ľ' | 'ł' => "l",
        'Ñ' | 'Ń' | 'Ņ' | 'Ň' => "N",
        'ñ' | 'ń' | 'ņ' | 'ň' => "n",
        'Ò'..='Ö' | 'Ø' | 'Ō' | 'Ŏ' | 'Ő' => "O",
        'ò'..='ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
        'Œ' => "OE",
        'œ' => "oe",
        'Ŕ' | 'Ŗ' | 'Ř' => "R",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'Ś' | 'Ŝ' | 'Ş' | 'Š' | 'Ș' => "S",
        'ś' | 'ŝ' | 'ş' | 'š' | 'ș' => "s",
        'ß' => "ss",
        'Ţ' | 'Ť' | 'Ț' => "T",
        'ţ' | 'ť' | 'ț' => "t",
        'Ù'..='Ü' | 'Ũ' | 'Ū' | 'Ŭ' | 'Ů' | 'Ű' | 'Ų' => "U",
        'ù'..='ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'Ý' | 'Ÿ' => "Y",
        'ý' | 'ÿ' => "y",
        'Ź' | 'Ż' | 'Ž' => "Z",
        'ź' | 'ż' | 'ž' => "z",
        'Þ' => "Th",
        'þ' => "th",
        '\u{2018}' | '\u{2019}' => "'",
        '\u{2010}'..='\u{2015}' => "-",
        _ => return None,
    })
}

/// `text` in the ISO 20022 basic Latin set, at most `max` characters. Accents
/// are dropped, `&` becomes `+`, anything else unknown becomes a space. Slashes
/// are never doubled, first or last (the payment schemes forbid that).
pub fn latin(text: &str, max: usize) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            'A'..='Z' | 'a'..='z' | '0'..='9' => out.push(c),
            '-' | '?' | ':' | '(' | ')' | '.' | ',' | '\'' | '+' => out.push(c),
            '/' if !out.ends_with('/') => out.push(c),
            '/' => {}
            '&' => out.push('+'),
            other => out.push_str(plain(other).unwrap_or(" ")),
        }
    }
    let edge = |c: char| c == '/' || c == ' ';
    let words = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = words.trim_matches(edge).chars().take(max).collect();
    cut.trim_matches(edge).to_string()
}

/// The amount with exactly the currency's minor units, or why it has none.
pub fn amount(value: &Decimal, currency: &str) -> Result<String, &'static str> {
    let units = CurrencyCode::parse(currency)
        .and_then(|c| c.minor_units())
        .map_err(|_| "currency_not_supported")? as usize;
    if *value <= Decimal::ZERO {
        return Err("amount_not_positive");
    }
    // `format_money` pads to four places and would round a fifth: refuse it.
    if value.normalize().scale() > units as u32 {
        return Err("not_whole_minor_units");
    }
    let text = format_money(value);
    let (whole, fraction) = text.split_once('.').ok_or("amount_unreadable")?;
    if whole.len() + units > MAX_AMOUNT_DIGITS {
        return Err("amount_too_large");
    }
    Ok(if units == 0 {
        whole.to_string()
    } else {
        format!("{whole}.{}", &fraction[..units])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_reduced_to_the_bank_character_set() {
        assert_eq!(latin("Müller & Söhne GmbH", 70), "Muller + Sohne GmbH");
        assert_eq!(latin("Łódź Straße Æro", 70), "Lodz Strasse AEro");
        assert_eq!(latin("//A//B/", 70), "A/B");
        assert_eq!(latin("A\t\"quoted\"  <b>", 70), "A quoted b");
        assert_eq!(latin("राम", 70), "");
        assert_eq!(latin("abcd / efgh", 6), "abcd");
    }

    #[test]
    fn amounts_are_exact_or_refused() {
        let d = |s: &str| s.parse::<Decimal>().unwrap();
        assert_eq!(amount(&d("12500.5"), "INR").as_deref(), Ok("12500.50"));
        assert_eq!(amount(&d("7"), "JPY").as_deref(), Ok("7"));
        assert_eq!(amount(&d("7.5"), "JPY"), Err("not_whole_minor_units"));
        assert_eq!(amount(&d("0.001"), "INR"), Err("not_whole_minor_units"));
        assert_eq!(amount(&d("0.0100"), "INR").as_deref(), Ok("0.01"));
        assert_eq!(amount(&d("0"), "INR"), Err("amount_not_positive"));
        assert_eq!(amount(&d("1"), "XXX"), Err("currency_not_supported"));
        assert_eq!(
            amount(&d("12345678901234567"), "INR"),
            Err("amount_too_large")
        );
    }
}
