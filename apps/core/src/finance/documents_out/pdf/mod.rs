//! PDFs for customers: the invoice, quotation, credit note and statement. Each
//! is a pure function of its view (and logo), so the same document always gives
//! the same bytes (requirement 2.4).

mod font;
mod report;
mod sheet;

use serde::Serialize;
use serde_json::Value;

use self::font::Weight::{Regular, Semibold};
pub use self::report::report;
use self::sheet::{style, Sheet, Style, INK, MARGIN, MUTED, PT, RIGHT};
use super::image::Picture;
use super::view::{Bank, Contact, DocumentView, Named, StatementView};
use crate::finance::commands::error::CommandError;

const TITLE: Style = style(Semibold, 20, INK);
const HEAD: Style = style(Semibold, 11, INK);
const BODY: Style = style(Regular, 9, INK);
const STRONG: Style = style(Semibold, 9, INK);
const QUIET: Style = style(Regular, 9, MUTED);
const LABEL: Style = style(Semibold, 8, MUTED);
const TOTAL: Style = style(Semibold, 12, INK);

/// `2026-12-25` as `25 Dec 2026`.
fn day(iso: &str) -> String {
    chrono::NaiveDate::parse_from_str(iso, "%Y-%m-%d")
        .map(|d| d.format("%-d %b %Y").to_string())
        .unwrap_or_else(|_| iso.to_string())
}

/// Refuse text the font cannot draw, naming the characters.
fn check_glyphs(view: &impl Serialize) -> Result<(), CommandError> {
    fn collect<'a>(value: &'a Value, out: &mut Vec<&'a str>) {
        match value {
            Value::String(s) => out.push(s),
            Value::Array(items) => items.iter().for_each(|v| collect(v, out)),
            Value::Object(fields) => fields.values().for_each(|v| collect(v, out)),
            _ => {}
        }
    }
    let value = serde_json::to_value(view).map_err(|_| CommandError::dependency("view_encode"))?;
    let mut texts = Vec::new();
    collect(&value, &mut texts);
    let missing = font::uncovered(texts);
    if missing.is_empty() {
        return Ok(());
    }
    let named: Vec<String> = missing
        .iter()
        .take(20)
        .map(|c| format!("U+{:04X}", *c as u32))
        .collect();
    Err(CommandError::feature_unavailable(&format!(
        "unsupported_glyphs:{}",
        named.join(",")
    )))
}

struct Column<'a> {
    label: &'a str,
    x: i64,
    width: i64,
    right: bool,
}

/// Columns filling the text area: `(label, width in points, right aligned)`.
/// The one of width 0 takes the room the rest leave.
fn columns(of: &[(&'static str, i64, bool)]) -> Vec<Column<'static>> {
    let (gap, pad) = (8 * PT, 6 * PT);
    let taken: i64 = of.iter().map(|(_, w, _)| w * PT + gap).sum::<i64>() - gap;
    let mut x = MARGIN + pad;
    of.iter()
        .map(|&(label, width, right)| {
            let width = match width {
                0 => RIGHT - MARGIN - 2 * pad - taken,
                w => w * PT,
            };
            let column = Column {
                label,
                x,
                width,
                right,
            };
            x += width + gap;
            column
        })
        .collect()
}

fn table_head(s: &mut Sheet, columns: &[Column<'_>]) {
    let height = 20 * PT;
    s.band(MARGIN, s.right, s.y, height);
    let y = s.y - 6 * PT;
    for c in columns {
        if c.right {
            s.text_right(c.x + c.width, y, LABEL, c.label);
        } else {
            s.text(c.x, y, LABEL, c.label);
        }
    }
    s.y -= height + 6 * PT;
}

/// One row, moved whole to a new page (with the headings) when it does not fit.
fn table_row(s: &mut Sheet, columns: &[Column<'_>], cells: &[Vec<(Style, String)>]) {
    let wrapped: Vec<Vec<(Style, String)>> = columns
        .iter()
        .zip(cells)
        .map(|(c, cell)| {
            cell.iter()
                .flat_map(|(style, text)| {
                    let lines = style.wrap(text, c.width).into_iter();
                    lines.map(move |line| (*style, line))
                })
                .collect()
        })
        .collect();
    let tallest = wrapped.iter().map(Vec::len).max().unwrap_or(1) as i64;
    let leading = BODY.leading();
    if !s.fits(tallest.min(40) * leading + 6 * PT) {
        s.page_break();
        table_head(s, columns);
    }
    // A very long description runs on over the page.
    for i in 0..tallest as usize {
        if !s.fits(leading) {
            s.page_break();
            table_head(s, columns);
        }
        for (c, cell) in columns.iter().zip(&wrapped) {
            if let Some((style, line)) = cell.get(i) {
                if c.right {
                    s.text_right(c.x + c.width, s.y, *style, line);
                } else {
                    s.text(c.x, s.y, *style, line);
                }
            }
        }
        s.y -= leading;
    }
    s.y -= 4 * PT;
    s.rule(MARGIN, s.right, s.y);
    s.y -= 6 * PT;
}

fn contact_lines(c: &Contact) -> Vec<String> {
    let mut lines: Vec<String> = c.legal_name.iter().cloned().collect();
    lines.extend(c.address_lines.iter().cloned());
    if let Some(id) = &c.tax_id {
        lines.push(format!(
            "{}: {id}",
            c.tax_id_label.as_deref().unwrap_or("Tax ID")
        ));
    }
    lines.extend(c.phone.clone());
    lines.extend(c.email.clone());
    lines
}

/// The sender on the left, the title and facts on the right, then the customer.
fn letterhead(
    s: &mut Sheet,
    title: &str,
    seller: &Contact,
    buyer: &Contact,
    buyer_label: &str,
    facts: &[(&str, String)],
) {
    let half = (RIGHT - MARGIN) / 2;
    let left_width = half - 12 * PT;
    let top = s.y;
    let logo = s.logo(MARGIN, top, (150 * PT, 48 * PT));
    let mut left = if logo > 0 { top - logo - 10 * PT } else { top };
    left = s.block(MARGIN, left, HEAD, &HEAD.wrap(&seller.name, left_width));
    left -= 2 * PT;
    for line in contact_lines(seller) {
        left = s.block(MARGIN, left, QUIET, &QUIET.wrap(&line, left_width));
    }

    s.text_right(RIGHT, top, TITLE, title);
    let mut right = top - TITLE.leading() - 6 * PT;
    let value_width = 150 * PT;
    for (label, value) in facts {
        s.text_right(RIGHT - value_width - 8 * PT, right, QUIET, label);
        for line in STRONG.wrap(value, value_width) {
            s.text_right(RIGHT, right, STRONG, &line);
            right -= BODY.leading();
        }
    }

    s.y = left.min(right) - 16 * PT;
    s.rule(MARGIN, RIGHT, s.y);
    s.y -= 14 * PT;
    s.text(MARGIN, s.y, LABEL, buyer_label);
    s.y -= LABEL.leading() + 2 * PT;
    s.y = s.block(MARGIN, s.y, HEAD, &HEAD.wrap(&buyer.name, left_width));
    for line in contact_lines(buyer) {
        s.y = s.block(MARGIN, s.y, QUIET, &QUIET.wrap(&line, left_width));
    }
    s.y -= 14 * PT;
}

/// A label and an amount at the right of the page.
fn total_row(s: &mut Sheet, label: &str, amount: &str, look: Style) {
    s.text_right(RIGHT - 110 * PT, s.y, look, label);
    s.text_right(RIGHT - 6 * PT, s.y, look, amount);
    s.y -= look.leading() + 2 * PT;
}

/// Keep `lines` lines of body text together.
fn keep(s: &mut Sheet, lines: usize) {
    if !s.fits(lines as i64 * (BODY.leading() + 2 * PT) + 12 * PT) {
        s.page_break();
    }
}

fn note(s: &mut Sheet, label: &str, text: &str) {
    let lines = BODY.wrap(text, RIGHT - MARGIN);
    keep(s, lines.len().min(10) + 2);
    s.y -= 8 * PT;
    s.text(MARGIN, s.y, LABEL, label);
    s.y -= LABEL.leading() + 2 * PT;
    for line in lines {
        if !s.fits(BODY.leading()) {
            s.page_break();
        }
        s.text(MARGIN, s.y, BODY, &line);
        s.y -= BODY.leading();
    }
}

fn how_to_pay(s: &mut Sheet, bank: Option<&Bank>, upi_id: Option<&str>) {
    let mut rows: Vec<(&str, &str)> = Vec::new();
    if let Some(b) = bank {
        rows.extend(b.account_name.as_deref().map(|v| ("Account name", v)));
        rows.push(("Account number", b.account_number.as_str()));
        rows.extend(b.bank_name.as_deref().map(|v| ("Bank", v)));
        rows.extend(b.branch.as_deref().map(|v| ("Branch", v)));
        let code = b.routing_code.as_deref();
        rows.extend(code.map(|v| (b.routing_label.as_str(), v)));
    }
    rows.extend(upi_id.map(|v| ("UPI", v)));
    if rows.is_empty() {
        return;
    }
    keep(s, rows.len() + 2);
    s.y -= 8 * PT;
    s.text(MARGIN, s.y, LABEL, "How to pay");
    s.y -= LABEL.leading() + 2 * PT;
    for (label, value) in rows {
        s.text(MARGIN, s.y, QUIET, label);
        for line in BODY.wrap(value, RIGHT - MARGIN - 100 * PT) {
            s.text(MARGIN + 100 * PT, s.y, BODY, &line);
            s.y -= BODY.leading();
        }
    }
}

fn joined(taxes: &[Named]) -> Vec<(Style, String)> {
    taxes
        .iter()
        .map(|t| (BODY, format!("{}  {}", t.label, t.amount)))
        .collect()
}

/// The PDF of an invoice, quotation or credit note.
pub fn document(view: &DocumentView, logo: Option<Picture>) -> Result<Vec<u8>, CommandError> {
    check_glyphs(view)?;
    let mut s = Sheet::new(logo);
    let mut facts = vec![
        ("Number", view.number.clone()),
        ("Date", day(&view.issue_date)),
    ];
    if let Some(due) = &view.due_date {
        match view.kind.as_str() {
            "INVOICE" => facts.push(("Due", day(due))),
            "QUOTE" => facts.push(("Valid until", day(due))),
            _ => {}
        }
    }
    if let Some(original) = &view.original {
        facts.push(("Against invoice", original.number.clone()));
        let date = original.issue_date.as_deref().map(day);
        facts.extend(date.map(|d| ("Invoice date", d)));
    }
    let place = view.place_of_supply.clone();
    facts.extend(place.map(|p| ("Place of supply", p)));
    let to = if view.kind == "INVOICE" {
        "Bill to"
    } else {
        "To"
    };
    letterhead(&mut s, &view.title, &view.seller, &view.buyer, to, &facts);

    let codes = view.lines.iter().any(|l| l.hsn_sac.is_some());
    let discounts = view.lines.iter().any(|l| l.discount.is_some());
    let taxed = view.lines.iter().any(|l| l.tax_rate.is_some());
    let mut wanted = vec![("Description", 0, false)];
    wanted.extend(codes.then_some(("HSN/SAC", 48, false)));
    wanted.push(("Qty", 52, true));
    wanted.push(("Rate", 62, true));
    wanted.extend(discounts.then_some(("Discount", 56, true)));
    wanted.extend(taxed.then_some(("Tax", 34, true)));
    wanted.push(("Amount", 74, true));
    let table = columns(&wanted);
    table_head(&mut s, &table);
    for l in &view.lines {
        let cell = |text: Option<&String>| vec![(BODY, text.cloned().unwrap_or_default())];
        let quantity = match &l.unit {
            Some(unit) => format!("{} {unit}", l.quantity),
            None => l.quantity.clone(),
        };
        let mut cells = vec![cell(Some(&l.description))];
        cells.extend(codes.then(|| cell(l.hsn_sac.as_ref())));
        cells.push(cell(Some(&quantity)));
        cells.push(cell(Some(&l.unit_price)));
        cells.extend(discounts.then(|| cell(l.discount.as_ref())));
        cells.extend(taxed.then(|| cell(l.tax_rate.as_ref())));
        cells.push(cell(Some(&l.amount)));
        table_row(&mut s, &table, &cells);
    }

    keep(&mut s, view.taxes.len() + 5);
    s.y -= 2 * PT;
    total_row(&mut s, "Subtotal", &view.subtotal, BODY);
    for tax in &view.taxes {
        total_row(&mut s, &tax.label, &tax.amount, BODY);
    }
    if let Some(rounding) = &view.rounding {
        total_row(&mut s, "Rounding", rounding, BODY);
    }
    s.y -= 2 * PT;
    s.rule(RIGHT - 220 * PT, RIGHT, s.y);
    s.y -= 7 * PT;
    let total = format!("Total {}", view.currency);
    total_row(&mut s, &total, &view.total, TOTAL);
    if let Some(exact) = &view.exact_total {
        total_row(&mut s, "Amount in our books", exact, QUIET);
    }
    if view.prices_include_tax {
        s.text_right(
            RIGHT - 6 * PT,
            s.y,
            QUIET,
            "Rates include tax; amounts do not.",
        );
        s.y -= BODY.leading();
    }

    if view.tax_payable_by_recipient {
        let taxes: Vec<String> = view
            .reverse_charge
            .iter()
            .map(|t| format!("{} {}", t.label, t.amount))
            .collect();
        let mut text = "Tax on this supply is payable by the recipient".to_string();
        if !taxes.is_empty() {
            text.push_str(&format!(
                ": {}. It is not part of the total",
                taxes.join(", ")
            ));
        }
        text.push('.');
        note(&mut s, "Reverse charge", &text);
    }
    if view.seller.tax_id_label.as_deref() == Some("GSTIN") && !view.tax_summary.is_empty() {
        keep(&mut s, 5);
        s.y -= 10 * PT;
        let table = columns(&[
            ("HSN/SAC", 0, false),
            ("Taxable value", 90, true),
            ("Tax", 150, true),
        ]);
        table_head(&mut s, &table);
        for g in &view.tax_summary {
            let code = g.hsn_sac.clone().unwrap_or_else(|| "Not on file".into());
            let cells = [
                vec![(BODY, code)],
                vec![(BODY, g.taxable.clone())],
                joined(&g.taxes),
            ];
            table_row(&mut s, &table, &cells);
        }
    }
    if let Some(reason) = &view.reason {
        note(&mut s, "Reason", reason);
    }
    how_to_pay(&mut s, view.bank.as_ref(), view.upi_id.as_deref());
    if let Some(memo) = &view.memo {
        note(&mut s, "Note", memo);
    }
    let title = format!("{} {}", view.title, view.number);
    let foot = view.footer_note.as_deref().unwrap_or(&view.seller.name);
    s.finish(&title, foot)
}

/// The PDF of a statement of account.
pub fn statement(view: &StatementView, logo: Option<Picture>) -> Result<Vec<u8>, CommandError> {
    check_glyphs(view)?;
    let mut s = Sheet::new(logo);
    let facts = [("From", day(&view.from)), ("To", day(&view.to))];
    letterhead(
        &mut s,
        &view.title,
        &view.seller,
        &view.buyer,
        "For",
        &facts,
    );
    if view.sections.is_empty() {
        s.text(
            MARGIN,
            s.y,
            BODY,
            "Nothing was billed or paid in this period.",
        );
        s.y -= BODY.leading();
    }
    for section in &view.sections {
        keep(&mut s, 6);
        let table = columns(&[
            ("Date", 66, false),
            ("Detail", 0, false),
            ("Amount", 90, true),
            ("Balance", 90, true),
        ]);
        table_head(&mut s, &table);
        let mut row = |date: &str, detail: &str, amount: &str, balance: &str| {
            let cells = [day(date).as_str(), detail, amount, balance]
                .map(|text| vec![(BODY, text.to_string())]);
            table_row(&mut s, &table, &cells);
        };
        row(&view.from, "Opening balance", "", &section.opening);
        for l in &section.lines {
            let detail = format!("{} {}", l.detail, l.reference);
            row(&l.date, &detail, &l.amount, &l.balance);
        }
        keep(&mut s, 3);
        let label = format!("Balance {}", section.currency);
        total_row(&mut s, &label, &section.closing, TOTAL);
        if let Some(exact) = &section.exact_closing {
            total_row(&mut s, "Amount in our books", exact, QUIET);
        }
        s.y -= 8 * PT;
    }
    how_to_pay(&mut s, view.bank.as_ref(), view.upi_id.as_deref());
    let title = format!("{} {}", view.title, view.buyer.name);
    let foot = view.footer_note.as_deref().unwrap_or(&view.seller.name);
    s.finish(&title, foot)
}

#[cfg(test)]
mod tests;
