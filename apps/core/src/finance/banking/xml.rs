//! A small, bounded XML element tree for statement files (CAMT.053).
//!
//! Built on `quick-xml`. Names are local names (a namespace prefix is
//! dropped); the namespaces the root declares are kept so the caller can pin
//! the message version. Limits are enforced while reading, and a `DOCTYPE`
//! is refused, so a hostile file cannot expand entities or exhaust memory.
//!
//! This file is not `#[path]`-included by the container tests (they shim it
//! from `core_lib`), because their crate does not depend on `quick-xml`.

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

/// Deepest element nesting accepted.
pub const MAX_DEPTH: usize = 64;
/// Most elements accepted in one document.
pub const MAX_ELEMENTS: usize = 200_000;

/// Why a document was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XmlError {
    NotUtf8,
    Malformed,
    Doctype,
    TooDeep,
    TooLarge,
}

impl XmlError {
    pub fn as_str(self) -> &'static str {
        match self {
            XmlError::NotUtf8 => "not_utf8",
            XmlError::Malformed => "xml_malformed",
            XmlError::Doctype => "doctype_forbidden",
            XmlError::TooDeep => "too_deep",
            XmlError::TooLarge => "too_large",
        }
    }
}

/// One element: its local name, attributes (local names), its own text and
/// its child elements in document order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Element {
    pub name: String,
    pub attributes: Vec<(String, String)>,
    pub text: String,
    pub children: Vec<Element>,
}

impl Element {
    /// The first child named `name`.
    pub fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.name == name)
    }

    /// Every child named `name`, in document order.
    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> + 'a {
        self.children.iter().filter(move |c| c.name == name)
    }

    /// Follow first children along `path`.
    pub fn at(&self, path: &[&str]) -> Option<&Element> {
        path.iter().try_fold(self, |node, name| node.child(name))
    }

    /// The trimmed, non-empty text of the element at `path`.
    pub fn text_at(&self, path: &[&str]) -> Option<&str> {
        self.at(path)
            .map(|e| e.text.trim())
            .filter(|t| !t.is_empty())
    }

    pub fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// A parsed document: the root element and the namespace URIs it declares
/// (`xmlns` and `xmlns:*`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub root: Element,
    pub namespaces: Vec<String>,
}

fn local(name: &[u8]) -> Result<String, XmlError> {
    std::str::from_utf8(name)
        .map(str::to_string)
        .map_err(|_| XmlError::Malformed)
}

fn element(
    start: &BytesStart<'_>,
    namespaces: Option<&mut Vec<String>>,
) -> Result<Element, XmlError> {
    let mut out = Element {
        name: local(start.local_name().as_ref())?,
        ..Element::default()
    };
    let mut declared = Vec::new();
    let attributes = crate::xml_limits::attributes(start).ok_or(XmlError::TooLarge)?;
    for attribute in attributes {
        let attribute = attribute.map_err(|_| XmlError::Malformed)?;
        let value = attribute
            .unescape_value()
            .map_err(|_| XmlError::Malformed)?
            .into_owned();
        let key = attribute.key.as_ref();
        if key == b"xmlns" || key.starts_with(b"xmlns:") {
            declared.push(value);
        } else {
            out.attributes
                .push((local(attribute.key.local_name().as_ref())?, value));
        }
    }
    if let Some(namespaces) = namespaces {
        namespaces.extend(declared);
    }
    Ok(out)
}

/// Read `content` into an element tree.
pub fn parse(content: &[u8]) -> Result<Document, XmlError> {
    let content = content.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(content);
    let text = std::str::from_utf8(content).map_err(|_| XmlError::NotUtf8)?;
    let mut reader = Reader::from_str(text);
    // Open elements, innermost last.
    let mut stack: Vec<Element> = Vec::new();
    let mut root: Option<Element> = None;
    let mut namespaces: Vec<String> = Vec::new();
    let mut count = 0usize;

    // Attach a finished element to its parent, or make it the root.
    fn close(
        done: Element,
        stack: &mut [Element],
        root: &mut Option<Element>,
    ) -> Result<(), XmlError> {
        match stack.last_mut() {
            Some(parent) => parent.children.push(done),
            None if root.is_none() => *root = Some(done),
            // A second root element.
            None => return Err(XmlError::Malformed),
        }
        Ok(())
    }

    loop {
        match reader.read_event().map_err(|_| XmlError::Malformed)? {
            Event::Start(start) => {
                count += 1;
                if count > MAX_ELEMENTS {
                    return Err(XmlError::TooLarge);
                }
                if stack.len() >= MAX_DEPTH {
                    return Err(XmlError::TooDeep);
                }
                let first = stack.is_empty() && root.is_none();
                stack.push(element(&start, first.then_some(&mut namespaces))?);
            }
            Event::Empty(start) => {
                count += 1;
                if count > MAX_ELEMENTS {
                    return Err(XmlError::TooLarge);
                }
                let first = stack.is_empty() && root.is_none();
                let done = element(&start, first.then_some(&mut namespaces))?;
                close(done, &mut stack, &mut root)?;
            }
            Event::End(_) => {
                let done = stack.pop().ok_or(XmlError::Malformed)?;
                close(done, &mut stack, &mut root)?;
            }
            Event::Text(text) => {
                let text = text.xml_content().map_err(|_| XmlError::Malformed)?;
                match stack.last_mut() {
                    Some(open) => open.text.push_str(&text),
                    None if text.trim().is_empty() => {}
                    None => return Err(XmlError::Malformed),
                }
            }
            Event::CData(data) => {
                let data = data.decode().map_err(|_| XmlError::Malformed)?;
                match stack.last_mut() {
                    Some(open) => open.text.push_str(&data),
                    None => return Err(XmlError::Malformed),
                }
            }
            Event::GeneralRef(reference) => {
                let name =
                    std::str::from_utf8(reference.as_ref()).map_err(|_| XmlError::Malformed)?;
                // Only the predefined entities and character references: a
                // document cannot define its own (no DOCTYPE).
                let resolved = quick_xml::escape::unescape(&format!("&{name};"))
                    .map_err(|_| XmlError::Malformed)?
                    .into_owned();
                match stack.last_mut() {
                    Some(open) => open.text.push_str(&resolved),
                    None => return Err(XmlError::Malformed),
                }
            }
            Event::DocType(_) => return Err(XmlError::Doctype),
            Event::Eof => break,
            // Declaration, comments, processing instructions.
            _ => {}
        }
    }
    if !stack.is_empty() {
        return Err(XmlError::Malformed);
    }
    let root = root.ok_or(XmlError::Malformed)?;
    Ok(Document { root, namespaces })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_document_becomes_a_tree_with_local_names() {
        let doc = parse(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<!-- a comment -->
<n:Document xmlns:n="urn:example:one" xmlns="urn:example:default">
  <n:A Ccy="EUR" n:Kind="x">12.50</n:A>
  <B><C>Tom &amp; Co &#233;<![CDATA[ <raw> ]]></C><C/></B>
</n:Document>"#,
        )
        .expect("parses");
        assert_eq!(doc.root.name, "Document");
        assert_eq!(
            doc.namespaces,
            vec!["urn:example:one", "urn:example:default"]
        );
        let a = doc.root.child("A").unwrap();
        assert_eq!(a.attribute("Ccy"), Some("EUR"));
        assert_eq!(a.attribute("Kind"), Some("x"));
        assert_eq!(a.text, "12.50");
        assert_eq!(doc.root.text_at(&["B", "C"]), Some("Tom & Co é <raw>"));
        assert_eq!(doc.root.at(&["B"]).unwrap().all("C").count(), 2);
        assert_eq!(doc.root.text_at(&["B", "Missing"]), None);
        assert_eq!(doc.root.text_at(&["B"]), None);
    }

    #[test]
    fn hostile_and_broken_documents_are_refused_by_name() {
        let refused = |xml: &str| parse(xml.as_bytes()).unwrap_err();
        assert_eq!(refused(""), XmlError::Malformed);
        assert_eq!(refused("plain text"), XmlError::Malformed);
        assert_eq!(refused("<a><b></a>"), XmlError::Malformed);
        assert_eq!(refused("<a>"), XmlError::Malformed);
        assert_eq!(refused("<a/><b/>"), XmlError::Malformed);
        assert_eq!(refused("<a>&undefined;</a>"), XmlError::Malformed);
        assert_eq!(
            refused("<!DOCTYPE a [<!ENTITY x \"y\">]><a>&x;</a>"),
            XmlError::Doctype
        );
        let deep = format!(
            "{}{}",
            "<a>".repeat(MAX_DEPTH + 1),
            "</a>".repeat(MAX_DEPTH + 1)
        );
        assert_eq!(refused(&deep), XmlError::TooDeep);
        assert_eq!(parse(&[0xFF, 0xFE, b'<']).unwrap_err(), XmlError::NotUtf8);
        let wide = format!("<a>{}</a>", "<b/>".repeat(MAX_ELEMENTS));
        assert_eq!(refused(&wide), XmlError::TooLarge);
    }
}
