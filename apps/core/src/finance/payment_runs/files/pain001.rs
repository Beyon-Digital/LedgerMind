//! ISO 20022 `pain.001.001.03`, the customer credit transfer initiation.
//!
//! One `PmtInf` block per payment method, single bookings asked for
//! (`BtchBookg` false), amounts in whole minor units. What each element holds is
//! tabled in the spec.

use rust_decimal::Decimal;

use super::{payee, text, Account, Format, Method, PayFile, PayLine};

pub const NAMESPACE: &str = "urn:iso:std:iso:20022:tech:xsd:pain.001.001.03";
const MAX_NAME: usize = 70;
const MAX_REMITTANCE: usize = 140;

/// A minimal writer: elements in call order, text escaped.
struct Xml(String);

impl Xml {
    fn open(&mut self, name: &str) {
        self.0.push_str(&format!("<{name}>"));
    }

    fn close(&mut self, name: &str) {
        self.0.push_str(&format!("</{name}>"));
    }

    fn text(&mut self, name: &str, value: &str) {
        self.open(name);
        self.escaped(value);
        self.close(name);
    }

    fn escaped(&mut self, value: &str) {
        for c in value.chars() {
            match c {
                '&' => self.0.push_str("&amp;"),
                '<' => self.0.push_str("&lt;"),
                '>' => self.0.push_str("&gt;"),
                '"' => self.0.push_str("&quot;"),
                c => self.0.push(c),
            }
        }
    }

    fn inside(&mut self, name: &str, body: impl FnOnce(&mut Self)) {
        self.open(name);
        body(self);
        self.close(name);
    }
}

fn account(xml: &mut Xml, name: &str, account: &Account) {
    xml.inside(name, |x| {
        x.inside("Id", |x| {
            if payee::is_iban(&account.number) {
                x.text("IBAN", &account.number);
            } else {
                x.inside("Othr", |x| x.text("Id", &account.number));
            }
        })
    });
}

/// The bank that holds an account. `None` writes nothing.
fn agent(xml: &mut Xml, name: &str, routing: Option<&str>) {
    let Some(code) = routing else { return };
    xml.inside(name, |x| {
        x.inside("FinInstnId", |x| {
            if payee::is_ifsc(code) {
                x.inside("ClrSysMmbId", |x| {
                    x.inside("ClrSysId", |x| x.text("Cd", "INFSC"));
                    x.text("MmbId", code);
                });
            } else {
                x.text("BIC", code);
            }
        })
    });
}

fn sum(lines: &[&PayLine]) -> Result<Decimal, String> {
    lines
        .iter()
        .try_fold(Decimal::ZERO, |acc, l| acc.checked_add(l.amount))
        .ok_or_else(|| "total_too_large".to_string())
}

pub fn write(file: &PayFile) -> Result<Vec<u8>, String> {
    payee::check(&file.payer, &file.currency, Format::Pain001)
        .map_err(|e| format!("paying_account:{e}"))?;
    let payer_name = text::latin(&file.payer_name, MAX_NAME);
    if payer_name.is_empty() {
        return Err("payer_name_unreadable".into());
    }
    let lines = file.sorted();
    let total = |lines: &[&PayLine]| -> Result<String, String> {
        text::amount(&sum(lines)?, &file.currency).map_err(str::to_string)
    };
    let sepa = file.currency == "EUR"
        && payee::is_iban(&file.payer.number)
        && lines.iter().all(|l| payee::is_iban(&l.payee.number));

    let mut xml = Xml("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n".to_string());
    xml.0.push_str(&format!(
        "<Document xmlns=\"{NAMESPACE}\"><CstmrCdtTrfInitn>"
    ));
    let control = total(&lines)?;
    xml.inside("GrpHdr", |x| {
        x.text("MsgId", &file.message_id);
        x.text(
            "CreDtTm",
            &file.created_at.format("%Y-%m-%dT%H:%M:%S").to_string(),
        );
        x.text("NbOfTxs", &lines.len().to_string());
        x.text("CtrlSum", &control);
        x.inside("InitgPty", |x| x.text("Nm", &payer_name));
    });

    let mut block = 0;
    for method in [Method::Neft, Method::Rtgs, Method::Transfer] {
        let group: Vec<&PayLine> = lines
            .iter()
            .copied()
            .filter(|l| l.method == method)
            .collect();
        if group.is_empty() {
            continue;
        }
        block += 1;
        let group_total = total(&group)?;
        xml.open("PmtInf");
        xml.text("PmtInfId", &format!("{}-{block}", file.message_id));
        xml.text("PmtMtd", "TRF");
        xml.text("BtchBookg", "false");
        xml.text("NbOfTxs", &group.len().to_string());
        xml.text("CtrlSum", &group_total);
        let service = match method {
            Method::Neft => Some((None, "NURG", Some("NEFT"))),
            Method::Rtgs => Some((Some("HIGH"), "URGP", Some("RTGS"))),
            Method::Transfer => sepa.then_some((None, "SEPA", None)),
        };
        if let Some((priority, level, local)) = service {
            xml.inside("PmtTpInf", |x| {
                if let Some(priority) = priority {
                    x.text("InstrPrty", priority);
                }
                x.inside("SvcLvl", |x| x.text("Cd", level));
                if let Some(local) = local {
                    x.inside("LclInstrm", |x| x.text("Prtry", local));
                }
            });
        }
        xml.text("ReqdExctnDt", &file.pay_date.format("%Y-%m-%d").to_string());
        xml.inside("Dbtr", |x| x.text("Nm", &payer_name));
        account(&mut xml, "DbtrAcct", &file.payer);
        match file.payer.routing.as_deref() {
            Some(code) => agent(&mut xml, "DbtrAgt", Some(code)),
            // The element is mandatory; the schemes agree on this value.
            None => xml.inside("DbtrAgt", |x| {
                x.inside("FinInstnId", |x| {
                    x.inside("Othr", |x| x.text("Id", "NOTPROVIDED"))
                })
            }),
        }
        if sepa {
            xml.text("ChrgBr", "SLEV");
        }
        for line in group {
            let fail = |reason: &str| format!("{}:{reason}", line.line_id);
            payee::check(&line.payee, &file.currency, Format::Pain001).map_err(fail)?;
            let name = text::latin(&line.payee_name, MAX_NAME);
            if name.is_empty() {
                return Err(fail("payee_name_unreadable"));
            }
            let amount = text::amount(&line.amount, &file.currency).map_err(fail)?;
            let remittance = text::latin(&line.remittance, MAX_REMITTANCE);
            xml.open("CdtTrfTxInf");
            xml.inside("PmtId", |x| {
                x.text("InstrId", &line.reference);
                x.text("EndToEndId", &line.reference);
            });
            xml.0.push_str(&format!(
                "<Amt><InstdAmt Ccy=\"{}\">{amount}</InstdAmt></Amt>",
                file.currency
            ));
            agent(&mut xml, "CdtrAgt", line.payee.routing.as_deref());
            xml.inside("Cdtr", |x| x.text("Nm", &name));
            account(&mut xml, "CdtrAcct", &line.payee);
            if !remittance.is_empty() {
                xml.inside("RmtInf", |x| x.text("Ustrd", &remittance));
            }
            xml.close("CdtTrfTxInf");
        }
        xml.close("PmtInf");
    }
    xml.0.push_str("</CstmrCdtTrfInitn></Document>\n");
    Ok(xml.0.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::super::{reference, sample};
    use super::*;
    use crate::finance::banking::xml;

    #[test]
    fn rupee_payments_are_grouped_by_method_with_exact_totals() {
        let doc = xml::parse(&write(&sample()).unwrap()).unwrap();
        assert_eq!(doc.namespaces, vec![NAMESPACE]);
        let body = doc.root.child("CstmrCdtTrfInitn").unwrap();
        assert_eq!(
            body.text_at(&["GrpHdr", "CreDtTm"]),
            Some("2025-12-25T08:06:40")
        );
        assert_eq!(body.text_at(&["GrpHdr", "NbOfTxs"]), Some("2"));
        assert_eq!(body.text_at(&["GrpHdr", "CtrlSum"]), Some("262500.50"));
        let blocks: Vec<_> = body.all("PmtInf").collect();
        assert_eq!(blocks.len(), 2);
        for (block, priority, level, local, sum) in [
            (blocks[0], None, "NURG", "NEFT", "12500.50"),
            (blocks[1], Some("HIGH"), "URGP", "RTGS", "250000.00"),
        ] {
            assert_eq!(block.text_at(&["PmtTpInf", "InstrPrty"]), priority);
            assert_eq!(block.text_at(&["PmtTpInf", "SvcLvl", "Cd"]), Some(level));
            assert_eq!(
                block.text_at(&["PmtTpInf", "LclInstrm", "Prtry"]),
                Some(local)
            );
            assert_eq!(block.text_at(&["CtrlSum"]), Some(sum));
            assert_eq!(block.text_at(&["ReqdExctnDt"]), Some("2026-01-05"));
            let member = ["DbtrAgt", "FinInstnId", "ClrSysMmbId", "MmbId"];
            assert_eq!(block.text_at(&member), Some("ICIC0000001"));
        }
        let tx = blocks[0].child("CdtTrfTxInf").unwrap();
        assert_eq!(tx.text_at(&["Cdtr", "Nm"]), Some("Supply Co"));
        assert_eq!(
            tx.text_at(&["CdtrAcct", "Id", "Othr", "Id"]),
            Some("5010000000001")
        );
        assert_eq!(tx.text_at(&["RmtInf", "Ustrd"]), Some("BIL-1"));
    }

    #[test]
    fn euro_payments_between_ibans_are_sepa() {
        let mut file = sample();
        file.currency = "EUR".into();
        file.payer = Account {
            number: "DE89370400440532013000".into(),
            routing: None,
        };
        file.lines.truncate(1);
        file.lines[0].method = Method::Transfer;
        file.lines[0].payee = Account {
            number: "GB82WEST12345698765432".into(),
            routing: Some("DEUTDEFF".into()),
        };
        let doc = xml::parse(&write(&file).unwrap()).unwrap();
        let block = doc.root.at(&["CstmrCdtTrfInitn", "PmtInf"]).unwrap();
        assert_eq!(block.text_at(&["PmtTpInf", "SvcLvl", "Cd"]), Some("SEPA"));
        assert_eq!(block.text_at(&["ChrgBr"]), Some("SLEV"));
        assert_eq!(
            block.text_at(&["DbtrAcct", "Id", "IBAN"]),
            Some("DE89370400440532013000")
        );
        assert_eq!(
            block.text_at(&["DbtrAgt", "FinInstnId", "Othr", "Id"]),
            Some("NOTPROVIDED")
        );
        assert_eq!(
            block.text_at(&["CdtTrfTxInf", "CdtrAgt", "FinInstnId", "BIC"]),
            Some("DEUTDEFF")
        );
        assert_eq!(
            block.text_at(&["CdtTrfTxInf", "PmtId", "EndToEndId"]),
            Some(reference(file.lines[0].line_id).as_str())
        );
    }

    #[test]
    fn a_line_that_cannot_be_written_names_itself() {
        let mut file = sample();
        file.lines[1].payee.routing = Some("NOPE".into());
        let id = file.lines[1].line_id;
        assert_eq!(write(&file).unwrap_err(), format!("{id}:ifsc_invalid"));
        let mut file = sample();
        file.lines[1].amount = "1.005".parse().unwrap();
        // The total is checked first, so no half-exact file is ever begun.
        assert_eq!(write(&file).unwrap_err(), "not_whole_minor_units");
    }
}
