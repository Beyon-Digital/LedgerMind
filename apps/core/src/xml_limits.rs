//! A bound every XML reader here shares. `quick-xml` refuses a repeated attribute
//! by comparing each with all before it, so one tag with very many of them costs
//! far more than its size: count them, which is cheap, before reading any.

use quick_xml::events::attributes::Attributes;
use quick_xml::events::BytesStart;

/// Most attributes one tag may have. Real Office, bank and Tally files stay well
/// under a hundred.
pub const MAX_ATTRIBUTES: usize = 256;

/// The tag's attributes, or `None` when it has too many.
pub fn attributes<'a>(start: &'a BytesStart<'_>) -> Option<Attributes<'a>> {
    let mut unchecked = start.attributes();
    let count = unchecked
        .with_checks(false)
        .take(MAX_ATTRIBUTES + 1)
        .count();
    (count <= MAX_ATTRIBUTES).then(|| start.attributes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(count: usize) -> String {
        let list: String = (0..count).map(|n| format!(" a{n}=\"\"")).collect();
        format!("x{list}")
    }

    #[test]
    fn a_tag_is_counted_before_its_attributes_are_read() {
        let within = tag(MAX_ATTRIBUTES);
        let start = BytesStart::from_content(within.as_str(), 1);
        assert_eq!(attributes(&start).unwrap().count(), MAX_ATTRIBUTES);
        let above = tag(MAX_ATTRIBUTES + 1);
        assert!(attributes(&BytesStart::from_content(above.as_str(), 1)).is_none());
        // A repeated name is still refused by the reader itself.
        let twice = BytesStart::from_content("x a=\"1\" a=\"2\"", 1);
        assert!(attributes(&twice).unwrap().any(|a| a.is_err()));
    }

    /// Compared with each other, these would take minutes.
    #[test]
    fn a_huge_tag_is_refused_at_once() {
        let huge = tag(400_000);
        let begun = std::time::Instant::now();
        assert!(attributes(&BytesStart::from_content(huge.as_str(), 1)).is_none());
        let xml = format!("<{huge}/>");
        assert!(crate::finance::banking::xml::parse(xml.as_bytes()).is_err());
        let settings = Default::default();
        let open = format!("<ENVELOPE><LEDGER{}></LEDGER></ENVELOPE>", &huge[1..]);
        assert!(crate::finance::client_import::tally::read(open.as_bytes(), &settings).is_err());
        assert!(begun.elapsed() < std::time::Duration::from_secs(20));
    }
}
