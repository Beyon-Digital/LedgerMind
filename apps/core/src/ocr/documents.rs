//! Bounded, local document text extraction. Values remain source text: no
//! formula evaluation, currency conversion, accounting interpretation or writes.
use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

use super::{extract_image_text, OcrError};

const MAX_TEXT: usize = 1024 * 1024;
const MAX_XML_PART: u64 = 8 * 1024 * 1024;
const MAX_EXPANDED: u64 = 32 * 1024 * 1024;
const MAX_OCR_PAGES: usize = 20;

fn unsupported(message: &str) -> OcrError {
    OcrError::Unsupported(message.into())
}

/// Text pages retain page boundaries. Empty pages are rendered only when the
/// whole PDF has no usable text; mixed PDFs carry an explicit review notice.
pub(super) fn pdf_text(data_dir: Option<&Path>, bytes: &[u8]) -> Result<String, OcrError> {
    let pages = std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem_by_pages(bytes))
        .map_err(|_| unsupported("This PDF could not be read. Try an unlocked copy."))?
        .map_err(|_| unsupported("This PDF could not be read. Try an unlocked copy."))?;
    if pages.len() > 200 {
        return Err(unsupported(
            "PDF extraction supports up to 200 text pages. Split this document.",
        ));
    }
    if pages.iter().any(|page| !page.trim().is_empty()) {
        let mut text = String::new();
        for (index, page) in pages.iter().enumerate() {
            text.push_str(&format!("\n[Page {}]\n", index + 1));
            if page.trim().is_empty() {
                text.push_str("[No text layer on this page; review the original page image.]\n");
            } else {
                text.push_str(page);
            }
            if text.len() > MAX_TEXT {
                return Err(unsupported(
                    "Extracted text is too large. Split this document.",
                ));
            }
        }
        return Ok(text);
    }
    if pages.is_empty() || pages.len() > MAX_OCR_PAGES {
        return Err(unsupported(
            "Scanned PDF extraction supports 1–20 pages. Split this document.",
        ));
    }
    // Fail before rendering when OCR is not configured. This does not send
    // document data to an external provider.
    let _ = super::engine(data_dir)?;
    let temp = tempfile::Builder::new()
        .prefix("ledgermind-pdf-")
        .tempdir()
        .map_err(|_| OcrError::Storage("Could not create private PDF workspace".into()))?;
    let input = temp.path().join("input.pdf");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&input)
        .map_err(|_| OcrError::Storage("Could not prepare PDF workspace".into()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))
            .map_err(|_| OcrError::Storage("Could not secure PDF workspace".into()))?;
    }
    file.write_all(bytes)
        .map_err(|_| OcrError::Storage("Could not write PDF workspace".into()))?;
    drop(file);
    let prefix = temp.path().join("page");
    let executable = std::env::var_os("LEDGERMIND_PDFTOPPM").unwrap_or_else(|| "pdftoppm".into());
    let mut child = Command::new(executable)
        .args(["-png", "-scale-to", "2400", "-f", "1", "-l", "21", "-q"])
        .arg(&input).arg(&prefix).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().map_err(|_| OcrError::ModelsUnavailable("Scanned PDFs need Poppler's pdftoppm renderer. Install Poppler or set LEDGERMIND_PDFTOPPM, then retry.".into()))?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => {
                return Err(unsupported(
                    "This PDF could not be rendered. Try an unlocked copy.",
                ))
            }
            Ok(None) if started.elapsed() < Duration::from_secs(45) => {
                let size = std::fs::read_dir(temp.path())
                    .ok()
                    .into_iter()
                    .flatten()
                    .filter_map(Result::ok)
                    .filter_map(|entry| entry.metadata().ok())
                    .map(|metadata| metadata.len())
                    .sum::<u64>();
                if size > 64 * 1024 * 1024 {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(unsupported(
                        "Rendered PDF is too large. Split the document.",
                    ));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(unsupported(
                    "PDF rendering timed out. Split the document and retry.",
                ));
            }
        }
    }
    let mut images = std::fs::read_dir(temp.path())
        .map_err(|_| OcrError::Storage("Could not read rendered pages".into()))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "png"))
        .collect::<Vec<_>>();
    images.sort_by_key(|path| {
        path.file_stem()
            .and_then(|stem| stem.to_str())
            .and_then(|stem| stem.rsplit('-').next())
            .and_then(|page| page.parse::<usize>().ok())
            .unwrap_or(usize::MAX)
    });
    if images.len() != pages.len() || images.len() > MAX_OCR_PAGES {
        return Err(unsupported(
            "Rendered page count does not match the PDF. Split or review the original.",
        ));
    }
    let mut text = String::from(
        "[Local OCR: verify all recognized dates and amounts against the original.]\n",
    );
    let mut total_bytes = 0;
    for (index, image) in images.iter().enumerate() {
        let size = std::fs::metadata(image)
            .map_err(|_| OcrError::Storage("Could not read rendered page".into()))?
            .len();
        total_bytes += size;
        if size > 16 * 1024 * 1024 || total_bytes > 64 * 1024 * 1024 {
            return Err(unsupported(
                "Rendered PDF is too large. Split the document.",
            ));
        }
        let bytes = std::fs::read(image)
            .map_err(|_| OcrError::Storage("Could not read rendered page".into()))?;
        text.push_str(&format!("\n[Page {} — OCR]\n", index + 1));
        text.push_str(&extract_image_text(data_dir, &bytes)?);
        if text.len() > MAX_TEXT {
            return Err(unsupported(
                "Extracted text is too large. Split the document.",
            ));
        }
    }
    Ok(text)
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
    for attr in start.attributes() {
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

pub(super) fn xlsx_text(bytes: &[u8]) -> Result<String, OcrError> {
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
    let mut output = String::from("[Workbook source values. Numeric values are exact source text; dates may be Excel serials. Formula caches are unverified and formulas are not evaluated.]\n");
    let mut cells = 0;
    for (name, path) in sheets {
        output.push_str(&format!("\n[Sheet: {name}]\n"));
        let xml = part(&mut archive, &path)?;
        sheet_text(&xml, &shared, &mut output, &mut cells)?;
    }
    Ok(output)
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
                if has_formula {
                    output.push_str(&format!(
                        "{address}\t[formula: {formula}; unverified cached value]\t{value}\n"
                    ));
                } else if !value.is_empty() {
                    output.push_str(&format!("{address}\t{value}\n"));
                }
                if output.len() > MAX_TEXT {
                    return Err(unsupported("Extracted text is too large. Split it."));
                }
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
