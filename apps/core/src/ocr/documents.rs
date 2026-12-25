//! Bounded lexical Office source extraction, called only inside the isolated
//! document process. Formulas, relationships and embedded objects never execute.
use std::collections::BTreeMap;
use std::io::{Cursor, Read};

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

use super::OcrError;

const MAX_TEXT: usize = super::MAX_TEXT_BYTES;
const MAX_XML_PART: u64 = 8 * 1024 * 1024;
const MAX_EXPANDED: u64 = 32 * 1024 * 1024;
/// Most cells [`first_sheet`] makes room for, empty ones included.
const MAX_GRID_CELLS: usize = 1_000_000;
/// Most text it holds: many cells can point at one long shared string.
const MAX_GRID_TEXT: usize = 16 * 1024 * 1024;

fn unsupported(message: &str) -> OcrError {
    OcrError::Unsupported(message.into())
}

fn xml_error() -> OcrError {
    unsupported(
        "This Office document contains unreadable or unsupported XML. Save a fresh DOCX or XLSX copy and retry.",
    )
}

fn attribute(
    reader: &Reader<&[u8]>,
    start: &BytesStart<'_>,
    name: &[u8],
) -> Result<String, OcrError> {
    for attr in crate::xml_limits::attributes(start).ok_or_else(xml_error)? {
        let attr = attr.map_err(|_| xml_error())?;
        if attr.key.as_ref() == name {
            return attr
                .decode_and_unescape_value(reader.decoder())
                .map(|v| v.into_owned())
                .map_err(|_| xml_error());
        }
    }
    Ok(String::new())
}

fn part(archive: &mut zip::ZipArchive<Cursor<&[u8]>>, name: &str) -> Result<String, OcrError> {
    let file = archive
        .by_name(name)
        .map_err(|_| unsupported("This XLSX workbook is missing a required part."))?;
    if file.size() > MAX_XML_PART {
        return Err(unsupported(
            "A workbook sheet is too large. Split the workbook.",
        ));
    }
    let mut text = String::new();
    file.take(MAX_XML_PART + 1)
        .read_to_string(&mut text)
        .map_err(|_| xml_error())?;
    if text.len() as u64 > MAX_XML_PART {
        return Err(unsupported("A workbook sheet is too large."));
    }
    validate_xml(&text)?;
    Ok(text)
}

fn validate_xml(xml: &str) -> Result<(), OcrError> {
    let mut reader = Reader::from_str(xml);
    let mut depth = 0_usize;
    let mut roots = 0_usize;
    loop {
        match reader.read_event().map_err(|_| xml_error())? {
            Event::Start(_) => {
                if depth == 0 {
                    roots += 1;
                }
                depth += 1;
                if depth > 128 {
                    return Err(xml_error());
                }
            }
            Event::Empty(_) => {
                if depth == 0 {
                    roots += 1;
                }
            }
            Event::End(_) => {
                depth = depth.checked_sub(1).ok_or_else(xml_error)?;
            }
            Event::Text(event) if depth == 0 => {
                if !text_event(event)?.trim().is_empty() {
                    return Err(xml_error());
                }
            }
            Event::GeneralRef(event) => push_entity(event.as_ref(), &mut String::new())?,
            Event::DocType(_) => return Err(xml_error()),
            Event::Eof => {
                return if depth == 0 && roots == 1 {
                    Ok(())
                } else {
                    Err(xml_error())
                }
            }
            _ => (),
        }
    }
}

fn text_event(event: quick_xml::events::BytesText<'_>) -> Result<String, OcrError> {
    event
        .xml_content()
        .map(|text| text.into_owned())
        .map_err(|_| xml_error())
}

fn push_entity(name: &[u8], value: &mut String) -> Result<(), OcrError> {
    let name = std::str::from_utf8(name).map_err(|_| xml_error())?;
    let escaped = format!("&{name};");
    value.push_str(&quick_xml::escape::unescape(&escaped).map_err(|_| xml_error())?);
    Ok(())
}

/// Lexical numeric cell values are preserved exactly. Formulas are never run;
/// cached values are explicitly marked and Excel date serials stay serials.
fn office_archive(bytes: &[u8]) -> Result<zip::ZipArchive<Cursor<&[u8]>>, OcrError> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|_| unsupported("This is not a readable DOCX or XLSX document."))?;
    if archive.len() > 1024 {
        return Err(unsupported(
            "This Office document has too many parts. Split it.",
        ));
    }
    let mut expanded = 0_u64;
    let mut names = std::collections::BTreeSet::new();
    for index in 0..archive.len() {
        let file = archive.by_index(index).map_err(|_| xml_error())?;
        if !names.insert(file.name().to_owned()) {
            return Err(xml_error());
        }
        expanded = expanded.checked_add(file.size()).ok_or_else(xml_error)?;
        if expanded > MAX_EXPANDED {
            return Err(unsupported(
                "This Office document expands beyond 32 MB. Split it.",
            ));
        }
    }
    Ok(archive)
}

/// Durable evidence jobs have no filename, and stored uploads can have a
/// generic ZIP MIME type. Inspect only bounded internal names, never extract
/// archive paths onto the filesystem or trust the filename extension.
pub(super) fn office_content_type(bytes: &[u8]) -> Result<Option<&'static str>, OcrError> {
    let archive = office_archive(bytes)?;
    let workbook = archive.file_names().any(|name| name == "xl/workbook.xml");
    let document = archive.file_names().any(|name| name == "word/document.xml");
    match (workbook, document) {
        (true, false) => Ok(Some(
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        )),
        (false, true) => Ok(Some(
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        )),
        (true, true) => Err(unsupported(
            "This Office archive has ambiguous document types. Save a fresh copy.",
        )),
        (false, false) => Ok(None),
    }
}

/// A sheet's name and its XML.
type Sheet = (String, String);

/// Every sheet's name and XML, and the strings they share.
fn workbook(bytes: &[u8]) -> Result<(Vec<Sheet>, Vec<String>), OcrError> {
    let mut archive = office_archive(bytes)?;
    let workbook = part(&mut archive, "xl/workbook.xml")?;
    let rels = part(&mut archive, "xl/_rels/workbook.xml.rels")?;
    let mut relationships = BTreeMap::new();
    let mut reader = Reader::from_str(&rels);
    loop {
        match reader.read_event().map_err(|_| xml_error())? {
            Event::Empty(start) | Event::Start(start)
                if start.local_name().as_ref() == b"Relationship" =>
            {
                let target = attribute(&reader, &start, b"Target")?;
                if attribute(&reader, &start, b"TargetMode")? == "External" {
                    continue;
                }
                if target.starts_with('/')
                    || target.contains(':')
                    || target.split('/').any(|p| p == ".." || p == ".")
                    || target.contains('\\')
                {
                    return Err(xml_error());
                }
                relationships.insert(attribute(&reader, &start, b"Id")?, format!("xl/{target}"));
            }
            Event::DocType(_) => return Err(xml_error()),
            Event::Eof => break,
            _ => (),
        }
    }
    let mut sheets = Vec::new();
    reader = Reader::from_str(&workbook);
    loop {
        match reader.read_event().map_err(|_| xml_error())? {
            Event::Empty(start) | Event::Start(start)
                if start.local_name().as_ref() == b"sheet" =>
            {
                let id = attribute(&reader, &start, b"r:id")?;
                let path = relationships.get(&id).ok_or_else(xml_error)?.clone();
                sheets.push((attribute(&reader, &start, b"name")?, path));
                if sheets.len() > 32 {
                    return Err(unsupported("Workbooks support up to 32 sheets. Split it."));
                }
            }
            Event::DocType(_) => return Err(xml_error()),
            Event::Eof => break,
            _ => (),
        }
    }
    if sheets.is_empty() {
        return Err(unsupported("This workbook has no readable sheets."));
    }
    let shared = if archive
        .file_names()
        .any(|name| name == "xl/sharedStrings.xml")
    {
        shared_strings(&part(&mut archive, "xl/sharedStrings.xml")?)?
    } else {
        Vec::new()
    };
    let mut read = Vec::with_capacity(sheets.len());
    for (name, path) in sheets {
        read.push((name, part(&mut archive, &path)?));
    }
    Ok((read, shared))
}

pub(super) fn xlsx_text(bytes: &[u8]) -> Result<String, OcrError> {
    let (sheets, shared) = workbook(bytes)?;
    let mut output = String::from("[Workbook source values. Numeric values are exact source text; dates may be Excel serials. Formula caches are unverified and formulas are not evaluated.]\n");
    let mut cells = 0;
    for (name, xml) in sheets {
        output.push_str(&format!("\n[Sheet: {name}]\n"));
        sheet_text(&xml, &shared, &mut output, &mut cells)?;
    }
    Ok(output)
}

/// A cell address such as `AB12` as a row and column, both from 0.
fn position(address: &str) -> Option<(usize, usize)> {
    let split = address.find(|c: char| c.is_ascii_digit())?;
    let (letters, row) = address.split_at(split);
    let mut column = 0usize;
    for letter in letters.bytes() {
        if !letter.is_ascii_uppercase() || column > 20_000 {
            return None;
        }
        column = column * 26 + usize::from(letter - b'A') + 1;
    }
    Some((
        row.parse::<usize>().ok()?.checked_sub(1)?,
        column.checked_sub(1)?,
    ))
}

/// The cells of the first sheet that has any, as text, row by row. A formula
/// gives the value the workbook stored for it.
pub(super) fn first_sheet(bytes: &[u8]) -> Result<Vec<Vec<String>>, OcrError> {
    let (sheets, shared) = workbook(bytes)?;
    let mut count = 0;
    for (_, xml) in sheets {
        let mut grid: Vec<Vec<String>> = Vec::new();
        let (mut room, mut text) = (0usize, 0usize);
        sheet_cells(&xml, &shared, &mut count, |address, formula, value| {
            if value.is_empty() {
                return match formula {
                    Some(_) => Err(unsupported(
                        "This workbook has formulas without their values.",
                    )),
                    None => Ok(()),
                };
            }
            let (row, column) = position(address).ok_or_else(xml_error)?;
            if row >= 100_000 || column >= 1_000 {
                return Err(unsupported("This sheet is too large. Split it."));
            }
            // Counted before anything is allocated for it.
            let wide = grid.get(row).map_or(0, Vec::len);
            room += (row + 1).saturating_sub(grid.len()) + (column + 1).saturating_sub(wide);
            text += value.len();
            if room > MAX_GRID_CELLS || text > MAX_GRID_TEXT {
                return Err(unsupported("This sheet is too large. Split it."));
            }
            if grid.len() <= row {
                grid.resize_with(row + 1, Vec::new);
            }
            if grid[row].len() <= column {
                grid[row].resize(column + 1, String::new());
            }
            grid[row][column] = value.to_string();
            Ok(())
        })?;
        if !grid.is_empty() {
            return Ok(grid);
        }
    }
    Err(unsupported("This workbook has no readable sheets."))
}

/// Extract literal Word text parts. Relationships and embedded objects are
/// never fetched or executed; macro-bearing documents are rejected.
pub(super) fn docx_text(bytes: &[u8]) -> Result<String, OcrError> {
    let mut archive = office_archive(bytes)?;
    if archive
        .file_names()
        .any(|name| name.to_ascii_lowercase().contains("vbaproject"))
    {
        return Err(unsupported(
            "Macro-enabled Word files are not extracted. Save a macro-free DOCX or PDF copy.",
        ));
    }
    let mut names = archive
        .file_names()
        .filter(|name| {
            matches!(
                *name,
                "word/document.xml" | "word/footnotes.xml" | "word/endnotes.xml"
            ) || (name.starts_with("word/header") || name.starts_with("word/footer"))
                && name.ends_with(".xml")
        })
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if !names.iter().any(|name| name == "word/document.xml") {
        return Err(unsupported("This DOCX is missing its main document."));
    }
    names.sort_by_key(|name| (name != "word/document.xml", name.clone()));
    if names.len() > 32 {
        return Err(unsupported(
            "This Word document has too many text parts. Split it.",
        ));
    }
    let mut output = String::from("[Word source text. Paragraph and table references identify source locations; pagination depends on the original document layout.]\n");
    for name in names {
        output.push_str(&format!("\n[Part: {name}]\n"));
        let xml = part(&mut archive, &name)?;
        word_part(&xml, &mut output)?;
    }
    Ok(output)
}

fn word_part(xml: &str, output: &mut String) -> Result<(), OcrError> {
    let mut reader = Reader::from_str(xml);
    let mut tables: Vec<(usize, usize, usize)> = Vec::new();
    let mut table_count = 0;
    let mut paragraph = 0;
    let mut text = String::new();
    let mut in_text = false;
    let mut location = String::new();
    loop {
        match reader.read_event().map_err(|_| xml_error())? {
            Event::Start(start) => match start.local_name().as_ref() {
                b"tbl" => {
                    table_count += 1;
                    tables.push((table_count, 0, 0));
                    if tables.len() > 16 {
                        return Err(xml_error());
                    }
                }
                b"tr" => {
                    if let Some(table) = tables.last_mut() {
                        table.1 += 1;
                        table.2 = 0;
                    }
                }
                b"tc" => {
                    if let Some(table) = tables.last_mut() {
                        table.2 += 1;
                    }
                }
                b"p" => {
                    paragraph += 1;
                    if paragraph > 100_000 {
                        return Err(unsupported("Too many Word paragraphs. Split the document."));
                    }
                    text.clear();
                    location = if let Some((table, row, cell)) = tables.last() {
                        format!("Table {table}, row {row}, cell {cell}, paragraph {paragraph}")
                    } else {
                        format!("Paragraph {paragraph}")
                    };
                }
                b"t" => in_text = true,
                _ => (),
            },
            Event::Empty(start) => match start.local_name().as_ref() {
                b"tab" => text.push('\t'),
                b"br" | b"cr" => text.push('\n'),
                _ => (),
            },
            Event::Text(event) if in_text => text.push_str(&text_event(event)?),
            Event::GeneralRef(event) if in_text => push_entity(event.as_ref(), &mut text)?,
            Event::CData(event) if in_text => {
                text.push_str(&event.decode().map_err(|_| xml_error())?)
            }
            Event::End(end) => match end.local_name().as_ref() {
                b"t" => in_text = false,
                b"p" => {
                    if !text.is_empty() {
                        output.push_str(&format!("[{location}]\n{text}\n"));
                        if output.len() > MAX_TEXT {
                            return Err(unsupported(
                                "Extracted text is too large. Split the document.",
                            ));
                        }
                    }
                }
                b"tbl" => {
                    tables.pop();
                }
                _ => (),
            },
            Event::DocType(_) => return Err(xml_error()),
            Event::Eof => break,
            _ => (),
        }
    }
    Ok(())
}

fn shared_strings(xml: &str) -> Result<Vec<String>, OcrError> {
    let mut reader = Reader::from_str(xml);
    let mut values = Vec::new();
    let mut text = String::new();
    let mut in_text = false;
    loop {
        match reader.read_event().map_err(|_| xml_error())? {
            Event::Start(start) if start.local_name().as_ref() == b"si" => text.clear(),
            Event::Start(start) if start.local_name().as_ref() == b"t" => in_text = true,
            Event::Text(event) if in_text => text.push_str(&text_event(event)?),
            Event::GeneralRef(event) if in_text => push_entity(event.as_ref(), &mut text)?,
            Event::CData(event) if in_text => {
                text.push_str(&event.decode().map_err(|_| xml_error())?)
            }
            Event::End(end) if end.local_name().as_ref() == b"t" => in_text = false,
            Event::End(end) if end.local_name().as_ref() == b"si" => {
                values.push(text.clone());
                if values.len() > 100_000 {
                    return Err(unsupported("Too many workbook strings. Split it."));
                }
            }
            Event::DocType(_) => return Err(xml_error()),
            Event::Eof => break,
            _ => (),
        }
    }
    Ok(values)
}

fn sheet_text(
    xml: &str,
    shared: &[String],
    output: &mut String,
    count: &mut usize,
) -> Result<(), OcrError> {
    sheet_cells(xml, shared, count, |address, formula, value| {
        if let Some(formula) = formula {
            output.push_str(&format!(
                "{address}\t[formula: {formula}; unverified cached value]\t{value}\n"
            ));
        } else if !value.is_empty() {
            output.push_str(&format!("{address}\t{value}\n"));
        }
        if output.len() > MAX_TEXT {
            return Err(unsupported("Extracted text is too large. Split it."));
        }
        Ok(())
    })
}

/// Walk a sheet's cells: address, formula if it has one, and stored value.
fn sheet_cells(
    xml: &str,
    shared: &[String],
    count: &mut usize,
    mut cell: impl FnMut(&str, Option<&str>, &str) -> Result<(), OcrError>,
) -> Result<(), OcrError> {
    let mut reader = Reader::from_str(xml);
    let mut address = String::new();
    let mut kind = String::new();
    let mut value = String::new();
    let mut formula = String::new();
    let mut has_formula = false;
    let mut capture = "";
    loop {
        match reader.read_event().map_err(|_| xml_error())? {
            Event::Start(start) if start.local_name().as_ref() == b"c" => {
                address = attribute(&reader, &start, b"r")?;
                kind = attribute(&reader, &start, b"t")?;
                value.clear();
                formula.clear();
                has_formula = false;
            }
            Event::Start(start)
                if start.local_name().as_ref() == b"v" || start.local_name().as_ref() == b"t" =>
            {
                capture = "value"
            }
            Event::Start(start) if start.local_name().as_ref() == b"f" => {
                has_formula = true;
                capture = "formula";
            }
            Event::Empty(start) if start.local_name().as_ref() == b"f" => has_formula = true,
            Event::Text(event) if capture == "value" => value.push_str(&text_event(event)?),
            Event::Text(event) if capture == "formula" => formula.push_str(&text_event(event)?),
            Event::GeneralRef(event) if capture == "value" => {
                push_entity(event.as_ref(), &mut value)?
            }
            Event::GeneralRef(event) if capture == "formula" => {
                push_entity(event.as_ref(), &mut formula)?
            }
            Event::CData(event) if capture == "value" => {
                value.push_str(&event.decode().map_err(|_| xml_error())?)
            }
            Event::End(end) if matches!(end.local_name().as_ref(), b"v" | b"t" | b"f") => {
                capture = ""
            }
            Event::End(end) if end.local_name().as_ref() == b"c" => {
                *count += 1;
                if *count > 100_000 {
                    return Err(unsupported("Too many workbook cells. Split it."));
                }
                if kind == "s" {
                    value = shared
                        .get(value.parse::<usize>().map_err(|_| xml_error())?)
                        .ok_or_else(xml_error)?
                        .clone();
                }
                cell(&address, has_formula.then_some(formula.as_str()), &value)?;
            }
            Event::DocType(_) => return Err(xml_error()),
            Event::Eof => break,
            _ => (),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    fn workbook(sheet: &str, shared: &str, target: &str) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, value) in [
            ("xl/workbook.xml", "<workbook xmlns:r=\"r\"><sheets><sheet name=\"Purchases\" r:id=\"r1\"/></sheets></workbook>".to_string()),
            ("xl/_rels/workbook.xml.rels", format!("<Relationships><Relationship Id=\"r1\" Target=\"{target}\"/></Relationships>")),
            ("xl/sharedStrings.xml", shared.into()),
            ("xl/worksheets/sheet1.xml", sheet.into()),
        ] {
            writer.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            writer.write_all(value.as_bytes()).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }
    fn word(xml: &str, macros: bool) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .start_file(
                "word/document.xml",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
        writer.write_all(xml.as_bytes()).unwrap();
        if macros {
            writer
                .start_file(
                    "word/vbaProject.bin",
                    zip::write::SimpleFileOptions::default(),
                )
                .unwrap();
            writer.write_all(b"never execute").unwrap();
        }
        writer.finish().unwrap().into_inner()
    }
    #[test]
    fn word_keeps_paragraph_table_and_exact_source_text() {
        let bytes = word("<w:document xmlns:w=\"word\"><w:body><w:p><w:r><w:t>Invoice &amp; source</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>9007199254740993.1250</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:body></w:document>", false);
        let text = docx_text(&bytes).unwrap();
        assert!(text.contains("[Paragraph 1]\nInvoice & source"));
        assert!(text.contains("[Table 1, row 1, cell 1, paragraph 2]\n9007199254740993.1250"));
        let document = super::super::extract_document_bytes(
            None,
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            &bytes,
        )
        .unwrap();
        assert_eq!(document.text, text);
        assert_eq!(document.engine, "docx-text-v1");
        assert_eq!(document.pages[0].method, "source_text");
        let generic =
            super::super::extract_document_bytes(None, "application/octet-stream", &bytes).unwrap();
        assert_eq!(generic.text, document.text);
        assert_eq!(generic.engine, document.engine);
    }
    #[test]
    fn word_rejects_malformed_xml_entities_and_macros() {
        assert!(docx_text(&word("<document><p>", false)).is_err());
        assert!(docx_text(&word(
            "<!DOCTYPE x [<!ENTITY secret SYSTEM 'file:///etc/passwd'>]><document/>",
            false
        ))
        .is_err());
        assert!(docx_text(&word("<document/>", true)).is_err());
    }
    #[test]
    fn workbook_keeps_exact_values_and_marks_formula_caches() {
        let bytes = workbook("<worksheet><sheetData><row><c r=\"A1\" t=\"s\"><v>0</v></c><c r=\"B1\"><v>9007199254740993.1250</v></c><c r=\"C1\"><f>B1*0.18</f><v>1621295865853378.7625</v></c></row></sheetData></worksheet>", "<sst><si><t>ACME &amp; Co</t></si></sst>", "worksheets/sheet1.xml");
        let text = xlsx_text(&bytes).unwrap();
        assert!(text.contains("A1\tACME & Co"));
        assert!(text.contains("B1\t9007199254740993.1250"));
        assert!(text.contains("unverified cached value]\t1621295865853378.7625"));
        let document = super::super::extract_document_bytes(
            None,
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            &bytes,
        )
        .unwrap();
        assert_eq!(document.text, text);
        assert_eq!(document.engine, "xlsx-lexical-v1");
        assert!(document
            .warnings
            .iter()
            .any(|warning| warning.contains("formula caches")));
        let generic =
            super::super::extract_document_bytes(None, "application/zip", &bytes).unwrap();
        assert_eq!(generic.text, document.text);
        assert_eq!(generic.engine, document.engine);
    }
    #[test]
    fn a_tag_with_too_many_attributes_is_refused_at_once() {
        let many: String = (0..400_000).map(|n| format!(" a{n}=\"\"")).collect();
        let sheet = format!("<worksheet><sheetData><c{many}><v>1</v></c></sheetData></worksheet>");
        let bytes = workbook(&sheet, "<sst/>", "worksheets/sheet1.xml");
        let begun = std::time::Instant::now();
        assert!(first_sheet(&bytes).is_err() && xlsx_text(&bytes).is_err());
        assert!(begun.elapsed() < std::time::Duration::from_secs(20));
    }
    #[test]
    fn a_sheet_is_refused_before_it_takes_more_room_than_it_may() {
        let sheet =
            |cells: String| format!("<worksheet><sheetData>{cells}</sheetData></worksheet>");
        let target = "worksheets/sheet1.xml";
        // Few cells, far to the right: the room they need is what counts.
        let far: String = (1..=2_000)
            .map(|row| format!("<c r=\"ALK{row}\"><v>1</v></c>"))
            .collect();
        assert!(first_sheet(&workbook(&sheet(far), "<sst/>", target)).is_err());
        // Many cells that share one long text.
        let shared = format!("<sst><si><t>{}</t></si></sst>", "x".repeat(1024 * 1024));
        let same: String = (1..=20)
            .map(|row| format!("<c r=\"A{row}\" t=\"s\"><v>0</v></c>"))
            .collect();
        assert!(first_sheet(&workbook(&sheet(same), &shared, target)).is_err());
        // An ordinary sheet with a gap keeps its shape.
        let plain = "<c r=\"A1\"><v>1</v></c><c r=\"C3\"><v>2</v></c>".to_string();
        let grid = first_sheet(&workbook(&sheet(plain), "<sst/>", target)).unwrap();
        assert_eq!(grid, vec![vec!["1"], vec![], vec!["", "", "2"]]);
    }
    #[test]
    fn workbook_rejects_traversal_entities_and_bad_shared_indices() {
        let sheet = "<worksheet><c r=\"A1\" t=\"s\"><v>3</v></c></worksheet>";
        assert!(xlsx_text(&workbook(sheet, "<sst/>", "../secret")).is_err());
        assert!(xlsx_text(&workbook(
            sheet,
            "<!DOCTYPE x [<!ENTITY secret SYSTEM 'file:///etc/passwd'>]><sst/>",
            "worksheets/sheet1.xml"
        ))
        .is_err());
        assert!(xlsx_text(&workbook(sheet, "<sst/>", "worksheets/sheet1.xml")).is_err());
        assert!(xlsx_text(b"not a zip").is_err());
    }
}
