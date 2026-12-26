//! Files packed as ZIP without compression, and rows written as CSV.
//!
//! The `zip` crate is only in the OCR build, and making it part of every build
//! changes three lock files; an uncompressed archive is a page of code. A part
//! is far below the format's 4 GiB and 65,535-file limits, and adding past
//! them is refused.

use crate::finance::reporting::export::runs_as_formula;

/// An archive being written.
#[derive(Default)]
pub struct Zip {
    out: Vec<u8>,
    central: Vec<u8>,
    count: u16,
}

/// The archive cannot hold another file.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("the archive is full")]
pub struct Full;

const CRC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut n = 0;
    while n < 256 {
        let mut c = n as u32;
        let mut bit = 0;
        while bit < 8 {
            c = if c & 1 == 1 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            bit += 1;
        }
        table[n] = c;
        n += 1;
    }
    table
};

pub fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, byte| {
        CRC_TABLE[usize::from(crc.to_le_bytes()[0] ^ byte)] ^ (crc >> 8)
    })
}

/// Names are UTF-8 (general purpose flag, bit 11).
const UTF8: u16 = 1 << 11;
/// 1 January 1980, the format's first day: archives of the same files are the
/// same bytes.
const FIRST_DAY: u16 = 0x0021;

impl Zip {
    /// The bytes packed so far.
    pub fn len(&self) -> usize {
        self.out.len()
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn add(&mut self, name: &str, bytes: &[u8]) -> Result<(), Full> {
        let offset = u32::try_from(self.out.len()).map_err(|_| Full)?;
        let size = u32::try_from(bytes.len()).map_err(|_| Full)?;
        let name_len = u16::try_from(name.len()).map_err(|_| Full)?;
        self.count = self.count.checked_add(1).ok_or(Full)?;
        // From the version needed to the length of the extra field: the same in
        // both headers.
        let mut common = Vec::with_capacity(26);
        for field in [20u16, UTF8, 0, 0, FIRST_DAY] {
            common.extend(field.to_le_bytes());
        }
        for field in [crc32(bytes), size, size] {
            common.extend(field.to_le_bytes());
        }
        common.extend(name_len.to_le_bytes());
        common.extend(0u16.to_le_bytes());

        self.out.extend(0x0403_4B50u32.to_le_bytes());
        self.out.extend(&common);
        self.out.extend(name.as_bytes());
        self.out.extend(bytes);

        self.central.extend(0x0201_4B50u32.to_le_bytes());
        self.central.extend(20u16.to_le_bytes());
        self.central.extend(&common);
        // Comment length, disk, internal attributes.
        self.central.extend([0u8; 6]);
        // External attributes.
        self.central.extend(0u32.to_le_bytes());
        self.central.extend(offset.to_le_bytes());
        self.central.extend(name.as_bytes());
        Ok(())
    }

    pub fn finish(mut self) -> Result<Vec<u8>, Full> {
        let start = u32::try_from(self.out.len()).map_err(|_| Full)?;
        let size = u32::try_from(self.central.len()).map_err(|_| Full)?;
        self.out.append(&mut self.central);
        self.out.extend(0x0605_4B50u32.to_le_bytes());
        self.out.extend([0u8; 4]);
        self.out.extend(self.count.to_le_bytes());
        self.out.extend(self.count.to_le_bytes());
        self.out.extend(size.to_le_bytes());
        self.out.extend(start.to_le_bytes());
        self.out.extend(0u16.to_le_bytes());
        Ok(self.out)
    }
}

/// One CSV line (RFC 4180). A missing value is an empty field and an empty text
/// is `""`, so the two stay apart.
///
/// Text a spreadsheet would run as a formula gets a `'` in front, as in the
/// report exports, and so does text that starts with one: whoever reads the file
/// back takes one leading `'` off and has every value exactly as stored.
/// Amounts are never touched.
pub fn csv_line<'a>(fields: impl IntoIterator<Item = Option<&'a str>>) -> String {
    let mut line = String::new();
    for (n, field) in fields.into_iter().enumerate() {
        if n > 0 {
            line.push(',');
        }
        let Some(text) = field else { continue };
        let guard = if text.starts_with('\'') || runs_as_formula(text) {
            "'"
        } else {
            ""
        };
        if text.is_empty() || text.contains([',', '"', '\n', '\r']) {
            line.push('"');
            line.push_str(guard);
            line.push_str(&text.replace('"', "\"\""));
            line.push('"');
        } else {
            line.push_str(guard);
            line.push_str(text);
        }
    }
    line.push_str("\r\n");
    line
}
