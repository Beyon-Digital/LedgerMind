//! A small JSON writer for files whose numbers must be exact.
//!
//! `serde_json` keeps a fractional number as a binary float, so an amount could
//! come out as something else than it went in. Here a number is the text of a
//! decimal from the moment it is made, and keys keep the order they were given,
//! so the same document always gives the same bytes.

use rust_decimal::Decimal;

/// A JSON value.
#[derive(Debug, Clone, PartialEq)]
pub enum J {
    Null,
    Str(String),
    /// Decimal digits, written as they are.
    Num(String),
    Arr(Vec<J>),
    Obj(Vec<(&'static str, J)>),
}

impl J {
    pub fn str(s: impl Into<String>) -> J {
        J::Str(s.into())
    }

    /// The text, or null.
    pub fn opt(s: Option<impl Into<String>>) -> J {
        s.map_or(J::Null, |s| J::Str(s.into()))
    }

    pub fn int(v: i64) -> J {
        J::Num(v.to_string())
    }

    /// A decimal with exactly `places` fractional digits. The value must
    /// already be rounded to them: writing never changes an amount.
    pub fn dec(v: Decimal, places: u32) -> J {
        debug_assert_eq!(v, v.round_dp(places), "{v} has more than {places} places");
        let mut v = v;
        v.rescale(places);
        // A zero keeps no sign.
        if v.is_zero() {
            v.set_sign_positive(true);
        }
        J::Num(v.to_string())
    }

    pub fn write(&self) -> String {
        let mut out = String::new();
        self.write_to(&mut out);
        out
    }

    fn write_to(&self, out: &mut String) {
        match self {
            J::Null => out.push_str("null"),
            J::Str(s) => write_str(s, out),
            J::Num(n) => out.push_str(n),
            J::Arr(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.write_to(out);
                }
                out.push(']');
            }
            J::Obj(fields) => {
                out.push('{');
                for (i, (key, value)) in fields.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_str(key, out);
                    out.push(':');
                    value.write_to(out);
                }
                out.push('}');
            }
        }
    }
}

fn write_str(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn values_are_written_compactly_in_order() {
        let value = J::Obj(vec![
            ("b", J::str("a \"quote\"\n")),
            (
                "a",
                J::Arr(vec![J::int(-3), J::Null, J::dec(Decimal::new(15, 1), 2)]),
            ),
        ]);
        assert_eq!(value.write(), r#"{"b":"a \"quote\"\n","a":[-3,null,1.50]}"#);
        assert_eq!(J::dec(-Decimal::ZERO, 2).write(), "0.00");
        assert_eq!(J::opt(None::<String>), J::Null);
    }

    #[test]
    fn this_module_never_names_a_binary_float() {
        let source = include_str!("json_writer.rs");
        let banned = ["f", "64"].concat();
        assert!(!source.contains(&banned));
        assert!(!include_str!("einvoice.rs").contains(&banned));
        assert!(!include_str!("ewaybill.rs").contains(&banned));
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn any_text_reads_back_and_any_amount_keeps_its_digits(
            text in ".{0,40}",
            amount in -1_000_000_000_000i64..1_000_000_000_000,
        ) {
            let amount = Decimal::new(amount, 2);
            let written = J::Obj(vec![("t", J::str(text.clone())), ("n", J::dec(amount, 2))])
                .write();
            let read: serde_json::Value = serde_json::from_str(&written).expect("valid JSON");
            prop_assert_eq!(read["t"].as_str(), Some(text.as_str()));
            let digits = written
                .rsplit_once("\"n\":")
                .and_then(|(_, n)| n.strip_suffix('}'))
                .expect("a number");
            prop_assert_eq!(digits.parse::<Decimal>().expect("decimal"), amount);
        }
    }
}
