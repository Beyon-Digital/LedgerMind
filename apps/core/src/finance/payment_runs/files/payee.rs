//! Account and routing shapes a payment file accepts.

use super::{Account, Format};

/// `HDFC0001234`: the code of an Indian bank branch.
pub fn is_ifsc(code: &str) -> bool {
    let b = code.as_bytes();
    b.len() == 11
        && b[..4].iter().all(u8::is_ascii_uppercase)
        && b[4] == b'0'
        && b[5..]
            .iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
}

/// `DEUTDEFF` or `DEUTDEFF500`, as `BICIdentifier` defines it.
pub fn is_bic(code: &str) -> bool {
    let b = code.as_bytes();
    let alnum = |c: &u8| c.is_ascii_uppercase() || c.is_ascii_digit();
    (b.len() == 8 || b.len() == 11)
        && b[..6].iter().all(u8::is_ascii_uppercase)
        && (b[6].is_ascii_uppercase() || (b'2'..=b'9').contains(&b[6]))
        && alnum(&b[7])
        && b[7] != b'O'
        && b[8..].iter().all(alnum)
}

/// An IBAN with a correct check number (ISO 13616, modulo 97).
pub fn is_iban(number: &str) -> bool {
    let b = number.as_bytes();
    if !(15..=34).contains(&b.len())
        || !b
            .iter()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        || !b[..2].iter().all(u8::is_ascii_uppercase)
        || !b[2..4].iter().all(u8::is_ascii_digit)
    {
        return false;
    }
    let remainder = b[4..].iter().chain(&b[..4]).fold(0u32, |r, c| {
        if c.is_ascii_digit() {
            (r * 10 + u32::from(c - b'0')) % 97
        } else {
            (r * 100 + u32::from(c - b'A') + 10) % 97
        }
    });
    remainder == 1
}

/// Can this account be written in this file? The reason when it cannot.
pub fn check(account: &Account, currency: &str, format: Format) -> Result<(), &'static str> {
    let routing = account.routing.as_deref();
    if currency == "INR" {
        if !routing.is_some_and(is_ifsc) {
            return Err("ifsc_invalid");
        }
        let digits = account.number.bytes().all(|b| b.is_ascii_digit());
        if !digits || !(5..=20).contains(&account.number.len()) {
            return Err("account_number_invalid");
        }
        return Ok(());
    }
    if format == Format::NeftRtgsCsv {
        return Err("format_is_for_rupees");
    }
    match (is_iban(&account.number), routing) {
        (true, None) => Ok(()),
        (_, Some(code)) if is_bic(code) => Ok(()),
        _ => Err("bic_invalid"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_checked_by_shape() {
        assert!(is_ifsc("HDFC0001234") && is_ifsc("SBIN0ABC12Z"));
        for bad in [
            "HDFC1001234",
            "hdfc0001234",
            "HDFC000123",
            "HDFC00012345",
            "",
        ] {
            assert!(!is_ifsc(bad), "{bad}");
        }
        assert!(is_bic("DEUTDEFF") && is_bic("DEUTDEFF500"));
        for bad in ["DEUTDEF", "DEUTDEFO", "DEUTDE1F", "DEUTDEFF50", "deutdeff"] {
            assert!(!is_bic(bad), "{bad}");
        }
        assert!(is_iban("DE89370400440532013000") && is_iban("GB82WEST12345698765432"));
        for bad in [
            "DE88370400440532013000",
            "DE89",
            "123456789012345",
            "éé89370400440532013",
        ] {
            assert!(!is_iban(bad), "{bad}");
        }
    }

    #[test]
    fn an_account_has_to_suit_the_currency_and_the_format() {
        let account = |number: &str, routing: Option<&str>| Account {
            number: number.into(),
            routing: routing.map(str::to_string),
        };
        let pain = |a: &Account, c: &str| check(a, c, Format::Pain001);
        let inr = account("50100001", Some("HDFC0001234"));
        assert_eq!(pain(&inr, "INR"), Ok(()));
        assert_eq!(check(&inr, "INR", Format::NeftRtgsCsv), Ok(()));
        assert_eq!(pain(&account("50100001", None), "INR"), Err("ifsc_invalid"));
        assert_eq!(
            pain(
                &account("DE89370400440532013000", Some("HDFC0001234")),
                "INR"
            ),
            Err("account_number_invalid")
        );
        let iban = account("DE89370400440532013000", None);
        assert_eq!(pain(&iban, "EUR"), Ok(()));
        assert_eq!(
            check(&iban, "EUR", Format::NeftRtgsCsv),
            Err("format_is_for_rupees")
        );
        assert_eq!(pain(&account("12345678", None), "USD"), Err("bic_invalid"));
        assert_eq!(pain(&account("12345678", Some("BOFAUS3N")), "USD"), Ok(()));
    }
}
