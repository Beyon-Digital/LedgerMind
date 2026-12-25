//! The two embedded faces: measuring, coverage, and a subset that keeps only
//! the glyphs a document uses. Glyph ids are kept, so text is written as ids and
//! the subset needs no character map.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use ttf_parser::{Face, GlyphId, Tag};

/// Inter 4.001, SIL Open Font License 1.1 (`assets/fonts/OFL.txt`).
static REGULAR: &[u8] = include_bytes!("../../../../assets/fonts/Inter-Regular.ttf");
static SEMIBOLD: &[u8] = include_bytes!("../../../../assets/fonts/Inter-SemiBold.ttf");

const DIGITS: [&str; 10] = [
    "zero.tf", "one.tf", "two.tf", "three.tf", "four.tf", "five.tf", "six.tf", "seven.tf",
    "eight.tf", "nine.tf",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Weight {
    Regular,
    Semibold,
}

impl Weight {
    pub const ALL: [Weight; 2] = [Weight::Regular, Weight::Semibold];

    fn bytes(self) -> &'static [u8] {
        match self {
            Weight::Regular => REGULAR,
            Weight::Semibold => SEMIBOLD,
        }
    }

    /// The name in the PDF. The prefix marks a subset.
    pub fn name(self) -> &'static str {
        match self {
            Weight::Regular => "LMINTR+Inter-Regular",
            Weight::Semibold => "LMINTS+Inter-SemiBold",
        }
    }

    pub fn face(self) -> &'static Face<'static> {
        static FACES: [OnceLock<Face<'static>>; 2] = [OnceLock::new(), OnceLock::new()];
        FACES[self as usize]
            .get_or_init(|| Face::parse(self.bytes(), 0).expect("the embedded font parses"))
    }

    fn glyph(self, c: char) -> Option<GlyphId> {
        let face = self.face();
        // Digits of one width, so columns of figures line up.
        if let Some(d) = c.to_digit(10) {
            return face.glyph_index_by_name(DIGITS[d as usize]);
        }
        // A space of any width is a space.
        let c = if c == '\u{a0}' || c == '\u{202f}' {
            ' '
        } else {
            c
        };
        face.glyph_index(c).filter(|g| g.0 != 0)
    }

    /// The glyphs of `text`. Call [`uncovered`] first: a character the face
    /// lacks is left out.
    pub fn glyphs(self, text: &str) -> Vec<(char, u16)> {
        text.chars()
            .filter_map(|c| Some((c, self.glyph(c)?.0)))
            .collect()
    }

    pub fn advance(self, glyph: u16) -> u32 {
        u32::from(
            self.face()
                .glyph_hor_advance(GlyphId(glyph))
                .unwrap_or_default(),
        )
    }

    /// Width of `text` in thousandths of a point at `size` thousandths. Whole
    /// numbers throughout, so a layout cannot depend on the machine.
    pub fn width(self, text: &str, size: i64) -> i64 {
        let units: u32 = self
            .glyphs(text)
            .iter()
            .map(|(_, glyph)| self.advance(*glyph))
            .sum();
        i64::from(units) * size / i64::from(self.face().units_per_em())
    }
}

/// The characters a face cannot draw, in order, each once. White space only
/// separates words, so it always can be.
pub fn uncovered<'a>(texts: impl IntoIterator<Item = &'a str>) -> Vec<char> {
    let distinct: BTreeSet<char> = texts.into_iter().flat_map(str::chars).collect();
    distinct
        .into_iter()
        .filter(|c| !c.is_whitespace() && Weight::ALL.iter().any(|w| w.glyph(*c).is_none()))
        .collect()
}

fn u16_at(data: &[u8], at: usize) -> usize {
    data.get(at..at + 2)
        .map_or(0, |b| usize::from(u16::from_be_bytes([b[0], b[1]])))
}

fn u32_at(data: &[u8], at: usize) -> usize {
    data.get(at..at + 4)
        .map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
}

/// The glyphs a composite glyph is built from.
fn components(glyph: &[u8]) -> Vec<u16> {
    let mut out = Vec::new();
    // A negative contour count marks a composite.
    if glyph.len() < 12 || glyph[0] & 0x80 == 0 {
        return out;
    }
    let mut at = 10;
    loop {
        let flags = u16_at(glyph, at);
        out.push(u16_at(glyph, at + 2) as u16);
        at += 4 + if flags & 0x0001 != 0 { 4 } else { 2 };
        at += match flags {
            f if f & 0x0008 != 0 => 2,
            f if f & 0x0040 != 0 => 4,
            f if f & 0x0080 != 0 => 8,
            _ => 0,
        };
        if flags & 0x0020 == 0 || at + 4 > glyph.len() {
            return out;
        }
    }
}

fn checksum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0u32, |sum, chunk| {
        let mut word = [0; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}

/// A TrueType file with only the outlines of `used`.
pub fn subset(weight: Weight, used: &BTreeSet<u16>) -> Vec<u8> {
    let raw = weight.face().raw_face();
    let table = |tag: &[u8; 4]| raw.table(Tag::from_bytes(tag)).unwrap_or_default();
    let (loca, glyf) = (table(b"loca"), table(b"glyf"));
    let long = u16_at(table(b"head"), 50) == 1;
    let count = u16_at(table(b"maxp"), 4);
    let outline = |glyph: usize| -> &[u8] {
        let offset = |i: usize| {
            if long {
                u32_at(loca, i * 4)
            } else {
                u16_at(loca, i * 2) * 2
            }
        };
        glyf.get(offset(glyph)..offset(glyph + 1))
            .unwrap_or_default()
    };
    let mut keep = BTreeSet::from([0u16]);
    let mut queue: Vec<u16> = used.iter().copied().collect();
    while let Some(glyph) = queue.pop() {
        if keep.insert(glyph) {
            queue.extend(components(outline(usize::from(glyph))));
        }
    }
    let mut new_glyf = Vec::new();
    let mut new_loca = Vec::with_capacity((count + 1) * 4);
    let mut metrics = table(b"hmtx").to_vec();
    let wide = u16_at(table(b"hhea"), 34);
    for glyph in 0..count {
        new_loca.extend((new_glyf.len() as u32).to_be_bytes());
        if keep.contains(&(glyph as u16)) {
            new_glyf.extend_from_slice(outline(glyph));
            new_glyf.resize(new_glyf.len().next_multiple_of(4), 0);
        } else if glyph + 1 < wide {
            // An unused width is dead weight; zeros compress away.
            if let Some(m) = metrics.get_mut(glyph * 4..glyph * 4 + 4) {
                m.fill(0);
            }
        }
    }
    new_loca.extend((new_glyf.len() as u32).to_be_bytes());
    let mut head = table(b"head").to_vec();
    head[8..12].fill(0);
    head[50..52].copy_from_slice(&1u16.to_be_bytes());
    let tables: BTreeMap<&[u8; 4], Vec<u8>> = [
        (b"cvt ", table(b"cvt ").to_vec()),
        (b"fpgm", table(b"fpgm").to_vec()),
        (b"glyf", new_glyf),
        (b"head", head),
        (b"hhea", table(b"hhea").to_vec()),
        (b"hmtx", metrics),
        (b"loca", new_loca),
        (b"maxp", table(b"maxp").to_vec()),
        (b"prep", table(b"prep").to_vec()),
    ]
    .into_iter()
    .filter(|(_, data)| !data.is_empty())
    .collect();

    let n = tables.len() as u16;
    let power = n.ilog2() as u16;
    let mut out = vec![0, 1, 0, 0];
    for v in [n, 16 << power, power, n * 16 - (16 << power)] {
        out.extend(v.to_be_bytes());
    }
    let mut at = 12 + 16 * tables.len();
    let mut head_at = 0;
    for (tag, data) in &tables {
        if *tag == b"head" {
            head_at = at;
        }
        out.extend(*tag);
        for v in [checksum(data), at as u32, data.len() as u32] {
            out.extend(v.to_be_bytes());
        }
        at += data.len().next_multiple_of(4);
    }
    for data in tables.values() {
        out.extend(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    let adjust = 0xb1b0_afbau32.wrapping_sub(checksum(&out));
    out[head_at + 8..head_at + 12].copy_from_slice(&adjust.to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn figures_share_one_width_and_the_rupee_is_covered() {
        for weight in Weight::ALL {
            let widths: BTreeSet<i64> = ('0'..='9')
                .map(|c| weight.width(&c.to_string(), 10_000))
                .collect();
            assert_eq!(widths.len(), 1);
        }
        assert!(uncovered(["₹1,00,000.00 café Łódź"]).is_empty());
    }

    #[test]
    fn a_subset_still_parses_and_keeps_its_outlines() {
        let used: BTreeSet<u16> = Weight::Regular
            .glyphs("Tax invoice é ₹ 0123")
            .iter()
            .map(|(_, g)| *g)
            .collect();
        let bytes = subset(Weight::Regular, &used);
        assert!(bytes.len() < REGULAR.len() / 5, "{}", bytes.len());
        let mut raw = Vec::new();
        for (file, at) in [(REGULAR, 0), (bytes.as_slice(), 1)] {
            let face = ttf_parser::RawFace::parse(file, 0).unwrap();
            let tables = ttf_parser::RawFaceTables {
                head: face.table(Tag::from_bytes(b"head")).unwrap(),
                hhea: face.table(Tag::from_bytes(b"hhea")).unwrap(),
                maxp: face.table(Tag::from_bytes(b"maxp")).unwrap(),
                hmtx: face.table(Tag::from_bytes(b"hmtx")),
                loca: face.table(Tag::from_bytes(b"loca")),
                glyf: face.table(Tag::from_bytes(b"glyf")),
                ..Default::default()
            };
            let face = Face::from_raw_tables(tables).unwrap();
            raw.push(
                used.iter()
                    .map(|g| {
                        (
                            face.glyph_bounding_box(GlyphId(*g)),
                            face.glyph_hor_advance(GlyphId(*g)),
                        )
                    })
                    .collect::<Vec<_>>(),
            );
            assert_eq!(raw.len(), at + 1);
        }
        assert_eq!(raw[0], raw[1]);
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

        /// Property 8: glyph coverage. Validates: Requirement 2.6.
        #[test]
        fn property_8_exactly_the_missing_characters_are_named(
            text in "[ -~₹éŁ—क-ह漢字\u{1f600}-\u{1f64f}]{0,40}"
        ) {
            let missing = uncovered([text.as_str()]);
            for c in text.chars() {
                let drawn = Weight::ALL.iter().all(|w| w.glyphs(&c.to_string()).len() == 1);
                prop_assert_eq!(!drawn, missing.contains(&c), "{:?}", c);
            }
            prop_assert!(missing.iter().all(|c| text.contains(*c)));
        }
    }
}
