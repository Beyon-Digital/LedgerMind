//! `IN_NEFT_RTGS_CSV`: a bulk-upload sheet for Indian NEFT and RTGS payments.
//!
//! Not any one bank's template: the columns nearly every bank's sheet asks for,
//! under plain names, so a person can map them once.

use super::{payee, text, Format, Method, PayFile};

pub const HEADER: [&str; 9] = [
    "Payment Method",
    "Beneficiary Name",
    "Beneficiary Account Number",
    "IFSC",
    "Amount",
    "Pay Date",
    "Debit Account Number",
    "Payment Reference",
    "Remarks",
];
const MAX_NAME: usize = 70;
const MAX_REMARKS: usize = 140;

/// A quoted cell. Text a spreadsheet would run as a formula starts with a
/// space; the character set leaves only these four starts to guard.
fn cell(value: &str) -> String {
    let guard = value.starts_with(['=', '+', '-', '@']);
    format!(
        "\"{}{}\"",
        if guard { " " } else { "" },
        value.replace('"', "\"\"")
    )
}

fn row(cells: &[String]) -> String {
    let mut line = cells.iter().map(|c| cell(c)).collect::<Vec<_>>().join(",");
    line.push_str("\r\n");
    line
}

pub fn write(file: &PayFile) -> Result<Vec<u8>, String> {
    payee::check(&file.payer, &file.currency, Format::NeftRtgsCsv)
        .map_err(|e| format!("paying_account:{e}"))?;
    let pay_date = file.pay_date.format("%d/%m/%Y").to_string();
    let mut out = row(&HEADER.map(str::to_string));
    for line in file.sorted() {
        let fail = |reason: &str| format!("{}:{reason}", line.line_id);
        payee::check(&line.payee, &file.currency, Format::NeftRtgsCsv).map_err(fail)?;
        if line.method == Method::Transfer {
            return Err(fail("method_not_in_format"));
        }
        let name = text::latin(&line.payee_name, MAX_NAME);
        if name.is_empty() {
            return Err(fail("payee_name_unreadable"));
        }
        out.push_str(&row(&[
            line.method.as_str().to_string(),
            name,
            line.payee.number.clone(),
            line.payee.routing.clone().unwrap_or_default(),
            text::amount(&line.amount, &file.currency).map_err(fail)?,
            pay_date.clone(),
            file.payer.number.clone(),
            line.reference.clone(),
            text::latin(&line.remittance, MAX_REMARKS),
        ]));
    }
    Ok(out.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::super::sample;
    use super::*;

    #[test]
    fn the_sheet_is_as_specified() {
        let text = String::from_utf8(write(&sample()).unwrap()).unwrap();
        let expected = concat!(
            "\"Payment Method\",\"Beneficiary Name\",\"Beneficiary Account Number\",\"IFSC\",\"Amount\",",
            "\"Pay Date\",\"Debit Account Number\",\"Payment Reference\",\"Remarks\"\r\n",
            "\"NEFT\",\"Supply Co\",\"5010000000001\",\"HDFC0001234\",\"12500.50\",\"05/01/2026\",",
            "\"00112233445566\",\"LM0000000000000001\",\"BIL-1\"\r\n",
            "\"RTGS\",\"Harbour Properties\",\"5010000000002\",\"HDFC0001234\",\"250000.00\",\"05/01/2026\",",
            "\"00112233445566\",\"LM0000000000000002\",\"BIL-2\"\r\n",
        );
        assert_eq!(text, expected);
    }

    #[test]
    fn formulas_are_guarded_and_bad_lines_are_named() {
        let mut file = sample();
        file.lines[0].payee_name = "+cmd|calc".into();
        let text = String::from_utf8(write(&file).unwrap()).unwrap();
        assert!(text.contains("\" +cmd calc\""), "{text}");
        file.lines[0].payee_name = "राम".into();
        let id = file.lines[0].line_id;
        assert_eq!(
            write(&file).unwrap_err(),
            format!("{id}:payee_name_unreadable")
        );
        let mut file = sample();
        file.payer.routing = None;
        assert_eq!(write(&file).unwrap_err(), "paying_account:ifsc_invalid");
    }
}
