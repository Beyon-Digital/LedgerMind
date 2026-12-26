//! Test support: check a document against the `pain.001` schema fixture.
//!
//! Reads the XSD with the crate's own XML reader and understands exactly the
//! constructs the fixture uses (named types, `sequence`, `choice`, occurrence
//! bounds, one attribute, and the facets below), so the check runs wherever the
//! tests do. `xmllint`, where it is installed, checks the same file and has to
//! agree (`xmllint_agrees_with_this_validator`).

use std::collections::HashMap;

use crate::finance::banking::xml::{self, Element};

const XSD: &[u8] =
    include_bytes!("../../../../tests/fixtures/payment_runs/pain.001.001.03.subset.xsd");

pub struct Schema {
    types: HashMap<String, Element>,
    namespace: String,
    root: (String, String),
}

impl Schema {
    pub fn load() -> Self {
        let doc = xml::parse(XSD).expect("the schema fixture parses");
        let root = doc.root.child("element").expect("a root element");
        let attribute = |e: &Element, n: &str| e.attribute(n).expect(n).to_string();
        Self {
            namespace: attribute(&doc.root, "targetNamespace"),
            root: (attribute(root, "name"), attribute(root, "type")),
            types: doc
                .root
                .children
                .iter()
                .filter(|e| e.name != "element")
                .map(|e| (attribute(e, "name"), e.clone()))
                .collect(),
        }
    }

    /// `Ok` when the document is valid, else the path and what is wrong there.
    pub fn check(&self, document: &[u8]) -> Result<(), String> {
        let doc = xml::parse(document).map_err(|e| e.as_str().to_string())?;
        if doc.namespaces != [self.namespace.clone()] || doc.root.name != self.root.0 {
            return Err("wrong root element or namespace".into());
        }
        self.element(&doc.root, &self.root.1, &doc.root.name)
    }

    fn element(&self, node: &Element, type_name: &str, path: &str) -> Result<(), String> {
        let kind = self
            .types
            .get(type_name)
            .unwrap_or_else(|| panic!("the fixture has no type {type_name}"));
        if kind.name == "simpleType" {
            if !node.children.is_empty() || !node.attributes.is_empty() {
                return Err(format!("{path}: text only"));
            }
            return self.text(&node.text, kind, path);
        }
        if let Some(extension) = kind.at(&["simpleContent", "extension"]) {
            let base = &self.types[extension.attribute("base").unwrap()];
            let wanted = extension.child("attribute").unwrap();
            let name = wanted.attribute("name").unwrap();
            let value = node
                .attribute(name)
                .ok_or_else(|| format!("{path}: no attribute {name}"))?;
            if node.attributes.len() != 1 || !node.children.is_empty() {
                return Err(format!("{path}: unexpected content"));
            }
            self.text(value, &self.types[wanted.attribute("type").unwrap()], path)?;
            return self.text(&node.text, base, path);
        }
        if !node.text.trim().is_empty() || !node.attributes.is_empty() {
            return Err(format!("{path}: elements only"));
        }
        if let Some(choice) = kind.child("choice") {
            let [only] = node.children.as_slice() else {
                return Err(format!("{path}: exactly one of a choice"));
            };
            let found = choice
                .children
                .iter()
                .find(|c| c.attribute("name") == Some(only.name.as_str()))
                .ok_or_else(|| format!("{path}: {} is not a choice", only.name))?;
            return self.child(only, found, path);
        }
        let mut rest = node.children.iter().peekable();
        for wanted in &kind.child("sequence").expect("a sequence").children {
            let name = wanted.attribute("name").unwrap();
            let min: usize = wanted
                .attribute("minOccurs")
                .unwrap_or("1")
                .parse()
                .unwrap();
            let max = match wanted.attribute("maxOccurs").unwrap_or("1") {
                "unbounded" => usize::MAX,
                n => n.parse().unwrap(),
            };
            let mut count = 0;
            while count < max && rest.peek().is_some_and(|c| c.name == name) {
                self.child(rest.next().unwrap(), wanted, path)?;
                count += 1;
            }
            if count < min {
                return Err(format!("{path}: {name} is missing or out of order"));
            }
        }
        match rest.next() {
            Some(extra) => Err(format!("{path}: {} is not expected here", extra.name)),
            None => Ok(()),
        }
    }

    fn child(&self, node: &Element, declared: &Element, path: &str) -> Result<(), String> {
        let type_name = declared.attribute("type").unwrap();
        self.element(node, type_name, &format!("{path}/{}", node.name))
    }

    fn text(&self, value: &str, kind: &Element, path: &str) -> Result<(), String> {
        let rules = kind.child("restriction").expect("a restriction");
        let fail = |why: &str| Err(format!("{path}: {why}: {value:?}"));
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        let (whole, fraction) = value.split_once('.').unwrap_or((value, "0"));
        let base_ok = match rules.attribute("base").unwrap() {
            "xs:string" => true,
            "xs:decimal" => digits(whole) && digits(fraction),
            "xs:date" => chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d").is_ok(),
            "xs:dateTime" => {
                chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S").is_ok()
            }
            "xs:boolean" => matches!(value, "true" | "false" | "1" | "0"),
            other => panic!("the validator does not know {other}"),
        };
        if !base_ok {
            return fail("not of the base type");
        }
        let limit = |e: &Element| e.attribute("value").unwrap().parse::<usize>().unwrap();
        let mut allowed: Option<bool> = None;
        for facet in &rules.children {
            let ok = match facet.name.as_str() {
                "minLength" => value.chars().count() >= limit(facet),
                "maxLength" => value.chars().count() <= limit(facet),
                "pattern" => matches(facet.attribute("value").unwrap(), value),
                "fractionDigits" => fraction.trim_end_matches('0').len() <= limit(facet),
                "totalDigits" => {
                    let whole = whole.trim_start_matches('0').len();
                    whole + fraction.trim_end_matches('0').len() <= limit(facet)
                }
                // Unsigned digits are never below zero, the one bound used.
                "minInclusive" => facet.attribute("value") == Some("0"),
                "enumeration" => {
                    let hit = facet.attribute("value") == Some(value);
                    allowed = Some(allowed.unwrap_or(false) || hit);
                    true
                }
                other => panic!("the validator does not know {other}"),
            };
            if !ok {
                return fail(&facet.name);
            }
        }
        if allowed == Some(false) {
            return fail("enumeration");
        }
        Ok(())
    }
}

/// Alternatives of `[class]{min,max}` runs: all the fixture's patterns are.
fn matches(pattern: &str, value: &str) -> bool {
    pattern.split('|').any(|p| matches_one(p, value.as_bytes()))
}

fn matches_one(mut pattern: &str, value: &[u8]) -> bool {
    let mut at = 0;
    while !pattern.is_empty() {
        let end = pattern.find(']').expect("a character class");
        let class = &pattern.as_bytes()[1..end];
        pattern = &pattern[end + 1..];
        let (mut min, mut max) = (1, 1);
        if let Some(rest) = pattern.strip_prefix('{') {
            let end = rest.find('}').expect("a bound");
            let (low, high) = rest[..end].split_once(',').expect("two bounds");
            (min, max) = (low.parse().unwrap(), high.parse().unwrap());
            pattern = &rest[end + 1..];
        }
        let within = |b: u8| {
            let mut i = 0;
            while i < class.len() {
                if i + 2 < class.len() && class[i + 1] == b'-' {
                    if (class[i]..=class[i + 2]).contains(&b) {
                        return true;
                    }
                    i += 3;
                } else if class[i] == b {
                    return true;
                } else {
                    i += 1;
                }
            }
            false
        };
        let run = value[at..]
            .iter()
            .take(max)
            .take_while(|b| within(**b))
            .count();
        if run < min {
            return false;
        }
        at += run;
    }
    at == value.len()
}

#[cfg(test)]
mod tests {
    use super::super::{pain001, sample};
    use super::*;

    /// The sample file and ways to break it.
    fn cases() -> Vec<(Vec<u8>, bool)> {
        let good = String::from_utf8(pain001::write(&sample()).unwrap()).unwrap();
        let change = |from: &str, to: &str| {
            assert!(good.contains(from), "{from}");
            (good.replacen(from, to, 1).into_bytes(), false)
        };
        vec![
            (good.clone().into_bytes(), true),
            change("<PmtMtd>TRF</PmtMtd>", ""),
            change("<PmtMtd>TRF</PmtMtd>", "<PmtMtd>WIRE</PmtMtd>"),
            change("<NbOfTxs>2</NbOfTxs>", "<NbOfTxs>two</NbOfTxs>"),
            change(" Ccy=\"INR\"", ""),
            change(" Ccy=\"INR\"", " Ccy=\"rupees\""),
            change("2026-01-05", "05/01/2026"),
            change(">12500.50</InstdAmt>", ">12500.123456</InstdAmt>"),
            change("<Cdtr>", "<Extra/><Cdtr>"),
            change("pain.001.001.03", "pain.001.001.09"),
            change(
                "<Nm>Supply Co</Nm>",
                &format!("<Nm>{}</Nm>", "x".repeat(141)),
            ),
        ]
    }

    #[test]
    fn the_validator_accepts_the_sample_and_refuses_broken_ones() {
        let schema = Schema::load();
        for (i, (document, valid)) in cases().into_iter().enumerate() {
            let result = schema.check(&document);
            assert_eq!(result.is_ok(), valid, "case {i}: {result:?}");
        }
        assert!(matches("[A-Z]{2,2}[0-9]{1,3}", "AB12"));
        assert!(!matches("[A-Z]{2,2}[0-9]{1,3}", "AB1234"));
        assert!(matches("[A-NP-Z0-9]", "P") && !matches("[A-NP-Z0-9]", "O"));
    }

    /// An independent validator gives the same verdict on every case.
    #[test]
    fn xmllint_agrees_with_this_validator() {
        let xsd = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/payment_runs/pain.001.001.03.subset.xsd"
        );
        for (i, (document, valid)) in cases().into_iter().enumerate() {
            let path = std::env::temp_dir().join(format!("lm-pain-{}-{i}.xml", std::process::id()));
            std::fs::write(&path, &document).unwrap();
            let run = std::process::Command::new("xmllint")
                .args(["--noout", "--nonet", "--schema", xsd])
                .arg(&path)
                .output();
            let _ = std::fs::remove_file(&path);
            let Ok(run) = run else {
                eprintln!("xmllint is not installed; only the built-in validator ran");
                return;
            };
            let said = String::from_utf8_lossy(&run.stderr);
            assert_eq!(run.status.success(), valid, "case {i}: {said}");
        }
    }
}
