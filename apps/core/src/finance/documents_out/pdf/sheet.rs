//! An A4 page builder over `lopdf`: text, lines and one logo. All measures are
//! whole thousandths of a point and nothing is dated or random, so the same
//! calls always give the same bytes.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use lopdf::{dictionary, Dictionary, Document, Object, Stream, StringFormat};

use super::super::image::{Picture, Pixels};
use super::font::{self, Weight};
use crate::finance::commands::error::CommandError;

/// One point.
pub const PT: i64 = 1000;
pub const WIDTH: i64 = 595_276;
pub const HEIGHT: i64 = 841_890;
pub const MARGIN: i64 = 48 * PT;
/// Right edge of the text area.
pub const RIGHT: i64 = WIDTH - MARGIN;
/// Lowest point body text may reach; the page foot is below it.
const FLOOR: i64 = 64 * PT;

pub const INK: &str = "0.09 0.10 0.13";
pub const MUTED: &str = "0.40 0.43 0.48";
const HAIRLINE: &str = "0.84 0.86 0.89";
const WASH: &str = "0.96 0.97 0.98";

/// How a run of text looks.
#[derive(Debug, Clone, Copy)]
pub struct Style {
    pub weight: Weight,
    pub size: i64,
    pub ink: &'static str,
}

pub const fn style(weight: Weight, points: i64, ink: &'static str) -> Style {
    Style {
        weight,
        size: points * PT,
        ink,
    }
}

impl Style {
    /// Distance between two lines of this text.
    pub fn leading(&self) -> i64 {
        self.size * 14 / 10
    }

    pub fn width(&self, text: &str) -> i64 {
        self.weight.width(text, self.size)
    }

    /// Break `text` to fit `width`; a word longer than a line is cut.
    pub fn wrap(&self, text: &str, width: i64) -> Vec<String> {
        let mut lines = Vec::new();
        for paragraph in text.lines() {
            let mut line = String::new();
            for word in paragraph.split_whitespace() {
                let joined = if line.is_empty() {
                    word.to_string()
                } else {
                    format!("{line} {word}")
                };
                if self.width(&joined) <= width {
                    line = joined;
                    continue;
                }
                if !line.is_empty() {
                    lines.push(std::mem::take(&mut line));
                }
                for c in word.chars() {
                    line.push(c);
                    if line.chars().count() > 1 && self.width(&line) > width {
                        line.pop();
                        lines.push(std::mem::replace(&mut line, c.to_string()));
                    }
                }
            }
            lines.push(line);
        }
        lines
    }
}

/// `12345` thousandths as `12.345`.
fn num(v: i64) -> String {
    let sign = if v < 0 { "-" } else { "" };
    let v = v.unsigned_abs();
    format!("{sign}{}.{:03}", v / 1000, v % 1000)
}

pub struct Sheet {
    pages: Vec<String>,
    used: BTreeMap<Weight, BTreeMap<u16, char>>,
    logo: Option<Picture>,
    /// Width and height of the page.
    size: (i64, i64),
    /// Right edge of the text area.
    pub right: i64,
    /// The next line's top, measured from the bottom of the page.
    pub y: i64,
}

impl Sheet {
    pub fn new(logo: Option<Picture>) -> Self {
        Self::sized(logo, (WIDTH, HEIGHT))
    }

    /// The page turned on its side, for a wide table.
    pub fn landscape() -> Self {
        Self::sized(None, (HEIGHT, WIDTH))
    }

    fn sized(logo: Option<Picture>, size: (i64, i64)) -> Self {
        Self {
            pages: vec![String::new()],
            used: BTreeMap::new(),
            logo,
            size,
            right: size.0 - MARGIN,
            y: size.1 - MARGIN,
        }
    }

    pub fn page_break(&mut self) {
        self.pages.push(String::new());
        self.y = self.size.1 - MARGIN;
    }

    /// Whether `height` more fits on this page.
    pub fn fits(&self, height: i64) -> bool {
        self.y - height >= FLOOR
    }

    fn page(&mut self) -> &mut String {
        self.pages.last_mut().expect("a sheet has a page")
    }

    fn draw(&mut self, page: usize, x: i64, baseline: i64, style: Style, text: &str) {
        let glyphs = style.weight.glyphs(text);
        if glyphs.is_empty() {
            return;
        }
        let mut hex = String::with_capacity(glyphs.len() * 4);
        let used = self.used.entry(style.weight).or_default();
        for (c, glyph) in glyphs {
            let _ = write!(hex, "{glyph:04X}");
            used.insert(glyph, c);
        }
        let _ = writeln!(
            self.pages[page],
            "BT /F{} {} Tf {} rg 1 0 0 1 {} {} Tm <{hex}> Tj ET",
            style.weight as u8,
            num(style.size),
            style.ink,
            num(x),
            num(baseline),
        );
    }

    /// Text with its top at `y`, starting at `x`.
    pub fn text(&mut self, x: i64, y: i64, style: Style, text: &str) {
        self.draw(self.pages.len() - 1, x, y - style.size, style, text);
    }

    /// Text ending at `right`.
    pub fn text_right(&mut self, right: i64, y: i64, style: Style, text: &str) {
        self.text(right - style.width(text), y, style, text);
    }

    /// Lines from `y` down; returns where the next one would go.
    pub fn block(&mut self, x: i64, mut y: i64, style: Style, lines: &[String]) -> i64 {
        for line in lines {
            self.text(x, y, style, line);
            y -= style.leading();
        }
        y
    }

    pub fn rule(&mut self, x: i64, to: i64, y: i64) {
        let line = format!(
            "{HAIRLINE} RG 0.6 w {} {} m {} {} l S\n",
            num(x),
            num(y),
            num(to),
            num(y)
        );
        self.page().push_str(&line);
    }

    /// A pale band behind a table's headings.
    pub fn band(&mut self, x: i64, to: i64, top: i64, height: i64) {
        let band = format!(
            "{WASH} rg {} {} {} {} re f\n",
            num(x),
            num(top - height),
            num(to - x),
            num(height)
        );
        self.page().push_str(&band);
    }

    /// The logo at the top left of the area, no larger than `max`; returns its
    /// height.
    pub fn logo(&mut self, x: i64, top: i64, max: (i64, i64)) -> i64 {
        let Some(picture) = &self.logo else { return 0 };
        let (w, h) = (i64::from(picture.width), i64::from(picture.height));
        let (width, height) = if max.0 * h <= max.1 * w {
            (max.0, max.0 * h / w)
        } else {
            (max.1 * w / h, max.1)
        };
        let draw = format!(
            "q {} 0 0 {} {} {} cm /Logo Do Q\n",
            num(width),
            num(height),
            num(x),
            num(top - height)
        );
        self.page().push_str(&draw);
        height
    }

    /// The finished file. `foot` is printed at the bottom of every page beside
    /// the page number.
    pub fn finish(mut self, title: &str, foot: &str) -> Result<Vec<u8>, CommandError> {
        let small = style(Weight::Regular, 8, MUTED);
        let count = self.pages.len();
        for page in 0..count {
            let at = 40 * PT;
            let number = format!("Page {} of {count}", page + 1);
            let right = self.right - small.width(&number);
            self.draw(page, right, at, small, &number);
            let room = right - MARGIN - 12 * PT;
            if let Some(line) = small.wrap(foot, room).first() {
                self.draw(page, MARGIN, at, small, line);
            }
        }

        let mut doc = Document::with_version("1.7");
        let mut fonts = Dictionary::new();
        for (weight, used) in &self.used {
            let id = embed(&mut doc, *weight, used);
            fonts.set(format!("F{}", *weight as u8), Object::Reference(id));
        }
        let mut resources = dictionary! { "Font" => fonts };
        if let Some(picture) = self.logo {
            let id = place(&mut doc, picture);
            resources.set("XObject", dictionary! { "Logo" => Object::Reference(id) });
        }
        let resources = doc.add_object(resources);
        let tree = doc.new_object_id();
        let mut kids = Vec::new();
        let points = |v: i64| Object::Integer((v + PT / 2) / PT);
        let (wide, high) = (points(self.size.0), points(self.size.1));
        for content in self.pages {
            let content = packed(&mut doc, Dictionary::new(), content.into_bytes());
            let page = doc.add_object(dictionary! {
                "Type" => "Page", "Parent" => tree, "Contents" => content,
                "Resources" => resources,
                "MediaBox" => vec![0.into(), 0.into(), wide.clone(), high.clone()],
            });
            kids.push(Object::Reference(page));
        }
        doc.set_object(
            tree,
            dictionary! { "Type" => "Pages", "Count" => count as i64, "Kids" => kids },
        );
        let catalog = doc.add_object(dictionary! {
            "Type" => "Catalog", "Pages" => tree,
            "ViewerPreferences" => dictionary! { "DisplayDocTitle" => true },
        });
        let info = doc.add_object(dictionary! {
            "Title" => utf16(title), "Producer" => Object::string_literal("LedgerMind"),
        });
        doc.trailer.set("Root", catalog);
        doc.trailer.set("Info", info);
        let mut out = Vec::new();
        doc.save_to(&mut out)
            .map_err(|_| CommandError::dependency("pdf_write"))?;
        Ok(out)
    }
}

fn utf16(text: &str) -> Object {
    let mut bytes = vec![0xfe, 0xff];
    bytes.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
    Object::String(bytes, StringFormat::Hexadecimal)
}

/// Add a compressed stream.
fn packed(doc: &mut Document, dict: Dictionary, data: Vec<u8>) -> lopdf::ObjectId {
    let mut stream = Stream::new(dict, data);
    // A stream that does not shrink stays as it is, which is still valid.
    let _ = stream.compress();
    doc.add_object(stream)
}

fn embed(doc: &mut Document, weight: Weight, used: &BTreeMap<u16, char>) -> lopdf::ObjectId {
    let face = weight.face();
    let em = i64::from(face.units_per_em());
    let scale = |v: i64| v * 1000 / em;
    let file = font::subset(weight, &used.keys().copied().collect::<BTreeSet<_>>());
    let length = file.len() as i64;
    let file = packed(doc, dictionary! { "Length1" => length }, file);
    let bounds = face.global_bounding_box();
    let descriptor = doc.add_object(dictionary! {
        "Type" => "FontDescriptor", "FontName" => weight.name(), "Flags" => 4,
        "FontBBox" => vec![
            scale(bounds.x_min.into()).into(), scale(bounds.y_min.into()).into(),
            scale(bounds.x_max.into()).into(), scale(bounds.y_max.into()).into(),
        ],
        "ItalicAngle" => 0, "Ascent" => scale(face.ascender().into()),
        "Descent" => scale(face.descender().into()),
        "CapHeight" => scale(face.capital_height().unwrap_or(1490).into()),
        "StemV" => if weight == Weight::Regular { 80 } else { 120 }, "FontFile2" => file,
    });
    let mut widths = Vec::new();
    let mut map = String::from(
        "/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def /CMapType 2 def\n\
         1 begincodespacerange <0000> <FFFF> endcodespacerange\n",
    );
    for chunk in used.iter().collect::<Vec<_>>().chunks(100) {
        let _ = writeln!(map, "{} beginbfchar", chunk.len());
        for (glyph, c) in chunk {
            let mut units = [0u16; 2];
            let _ = write!(map, "<{glyph:04X}> <");
            for unit in c.encode_utf16(&mut units) {
                let _ = write!(map, "{unit:04X}");
            }
            map.push_str(">\n");
        }
        map.push_str("endbfchar\n");
    }
    map.push_str("endcmap CMapName currentdict /CMap defineresource pop end end\n");
    for glyph in used.keys() {
        widths.push(Object::Integer(i64::from(*glyph)));
        widths.push(Object::Array(vec![scale(i64::from(
            weight.advance(*glyph),
        ))
        .into()]));
    }
    let map = packed(doc, Dictionary::new(), map.into_bytes());
    let descendant = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "CIDFontType2", "BaseFont" => weight.name(),
        "CIDSystemInfo" => dictionary! {
            "Registry" => Object::string_literal("Adobe"),
            "Ordering" => Object::string_literal("Identity"), "Supplement" => 0,
        },
        "FontDescriptor" => descriptor, "DW" => 0, "W" => widths, "CIDToGIDMap" => "Identity",
    });
    doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type0", "BaseFont" => weight.name(),
        "Encoding" => "Identity-H", "ToUnicode" => map,
        "DescendantFonts" => vec![Object::Reference(descendant)],
    })
}

fn place(doc: &mut Document, picture: Picture) -> lopdf::ObjectId {
    let image = |space: &str| {
        dictionary! {
            "Type" => "XObject", "Subtype" => "Image", "Width" => i64::from(picture.width),
            "Height" => i64::from(picture.height), "BitsPerComponent" => 8, "ColorSpace" => space,
        }
    };
    let mut dict = image(if picture.channels == 1 {
        "DeviceGray"
    } else {
        "DeviceRGB"
    });
    match picture.data {
        Pixels::Jpeg(bytes) => {
            dict.set("Filter", "DCTDecode");
            doc.add_object(Stream::new(dict, bytes).with_compression(false))
        }
        Pixels::Raw { samples, alpha } => {
            if let Some(alpha) = alpha {
                let mask = packed(doc, image("DeviceGray"), alpha);
                dict.set("SMask", Object::Reference(mask));
            }
            packed(doc, dict, samples)
        }
    }
}
