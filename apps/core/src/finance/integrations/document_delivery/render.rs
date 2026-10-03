//! The deterministic renderer (handoff §7.5/§25): an issued document's
//! frozen snapshot → a delivery-ready, PDF-ready canonical HTML body.
//!
//! Determinism contract: the output is a pure function of
//! `(snapshot canonical JSON, render template, template version,
//! locale)` — no clock, no RNG, no map-order iteration. Fields are read
//! by name, lines render in `ordinal` order, money renders verbatim from
//! the snapshot's canonical strings (never reformatted), and all CSS is
//! inline so no external font/asset lookup can change the bytes. The
//! same snapshot rendered twice is byte-identical; `content_hash`
//! (SHA-256 of the body) is the artifact's evidence address.

use super::digest;
use super::error::DeliveryError;
use super::types::{RENDER_MIME, RENDER_TEMPLATE, RENDER_TEMPLATE_VERSION};

/// The renderer's output — body bytes plus the template facts §7.5
/// stores beside them.
#[derive(Debug, Clone)]
pub struct RenderedArtifact {
    pub body: String,
    pub content_hash: String,
    pub mime_type: String,
    pub render_template: String,
    pub template_version: i32,
    pub locale: String,
}

fn field<'a>(v: &'a serde_json::Value, key: &str) -> Result<&'a serde_json::Value, DeliveryError> {
    v.get(key)
        .ok_or_else(|| DeliveryError::dependency(format!("snapshot_shape:{key}")))
}

fn req_str<'a>(v: &'a serde_json::Value, key: &str) -> Result<&'a str, DeliveryError> {
    field(v, key)?
        .as_str()
        .ok_or_else(|| DeliveryError::dependency(format!("snapshot_shape:{key}")))
}

fn opt_str(v: &serde_json::Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .map(str::to_string)
        .unwrap_or_else(|| "—".to_string())
}

fn req_i64(v: &serde_json::Value, key: &str) -> Result<i64, DeliveryError> {
    field(v, key)?
        .as_i64()
        .ok_or_else(|| DeliveryError::dependency(format!("snapshot_shape:{key}")))
}

/// HTML escaping — deterministic; the snapshot is trusted-but-escaped so
/// descriptions can never break the document structure.
fn escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 8);
    for c in raw.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "INVOICE" => "Invoice",
        "BILL" => "Bill",
        "QUOTE" => "Quote",
        "CREDIT_NOTE" => "Credit note",
        "DEBIT_NOTE" => "Debit note",
        _ => "Document",
    }
}

/// The email subject for a rendered document — deterministic from the
/// same facts.
pub fn subject_for(document_kind: &str, document_number: &str) -> String {
    format!("{} {}", kind_label(document_kind), document_number)
}

fn line_row(line: &serde_json::Value) -> Result<String, DeliveryError> {
    let description = req_str(line, "description")?;
    let quantity = req_str(line, "quantity")?;
    let unit_price = req_str(line, "unit_price")?;
    let net = req_str(line, "net_amount")?;
    let tax = req_str(line, "tax_amount")?;
    let gross = req_str(line, "gross_amount")?;
    let components = field(line, "tax_components")?
        .as_array()
        .ok_or_else(|| DeliveryError::dependency("snapshot_shape:tax_components"))?;
    let mut tax_detail = String::new();
    for comp in components {
        let name = comp
            .get("name")
            .and_then(|x| x.as_str())
            .ok_or_else(|| DeliveryError::dependency("snapshot_shape:tax_component.name"))?;
        let amount = comp
            .get("tax_amount")
            .and_then(|x| x.as_str())
            .ok_or_else(|| DeliveryError::dependency("snapshot_shape:tax_component.tax_amount"))?;
        if !tax_detail.is_empty() {
            tax_detail.push_str(", ");
        }
        tax_detail.push_str(&escape(name));
        tax_detail.push(' ');
        tax_detail.push_str(&escape(amount));
    }
    Ok(format!(
        "<tr><td>{}</td><td class=\"num\">{}</td><td class=\"num\">{}</td>\
         <td class=\"num\">{}</td><td class=\"num\">{}<br/><span class=\"sub\">{}</span></td>\
         <td class=\"num\">{}</td></tr>",
        escape(description),
        escape(quantity),
        escape(unit_price),
        escape(net),
        escape(tax),
        tax_detail,
        escape(gross),
    ))
}

/// Render the frozen snapshot to the canonical delivery body.
/// `snapshot` is the parsed contents of
/// `commercial_document_snapshots.payload` — the immutable issue record;
/// never mutable draft state.
pub fn render_document(
    snapshot: &serde_json::Value,
    locale: &str,
) -> Result<RenderedArtifact, DeliveryError> {
    let document_kind = req_str(snapshot, "document_kind")?;
    let document_number = req_str(snapshot, "document_number")?;
    let issue_date = req_str(snapshot, "issue_date")?;
    let currency = req_str(snapshot, "currency")?;
    let accounting_date = req_str(snapshot, "accounting_date")?;
    let fiscal_year_key = req_str(snapshot, "fiscal_year_key")?;
    let sequence_number = req_i64(snapshot, "sequence_number")?;
    let header_id = req_str(snapshot, "header_id")?;
    let calc_version = req_str(snapshot, "calc_version")?;
    let policy_version = req_str(snapshot, "policy_version")?;
    let due_date = opt_str(snapshot, "due_date");
    let party_id = opt_str(snapshot, "party_id");
    let memo = opt_str(snapshot, "memo");
    let extended_total = req_str(snapshot, "extended_total")?;
    let discount_total = req_str(snapshot, "discount_total")?;
    let net_total = req_str(snapshot, "net_total")?;
    let tax_total = req_str(snapshot, "tax_total")?;
    let gross_total = req_str(snapshot, "gross_total")?;
    let rounding_residual = req_str(snapshot, "rounding_residual")?;

    let lines_v = field(snapshot, "lines")?
        .as_array()
        .ok_or_else(|| DeliveryError::dependency("snapshot_shape:lines"))?;
    if lines_v.is_empty() {
        return Err(DeliveryError::dependency("snapshot_shape:lines_empty"));
    }
    // Canonical line order: ordinal ascending (the snapshot stores them
    // so; sorting defensively keeps the bytes stable if a producer ever
    // emitted a different array order).
    let mut lines: Vec<&serde_json::Value> = lines_v.iter().collect();
    lines.sort_by_key(|l| l.get("ordinal").and_then(|o| o.as_i64()).unwrap_or(0));
    let mut rows = String::new();
    for line in lines {
        rows.push_str(&line_row(line)?);
    }

    let title = format!("{} {}", kind_label(document_kind), escape(document_number));
    let body = format!(
        concat!(
            "<!DOCTYPE html><html lang=\"{locale}\"><head><meta charset=\"utf-8\"/>",
            "<title>{title}</title><style>",
            "body{{font-family:Helvetica,Arial,sans-serif;color:#111;margin:40px;font-size:12px;}}",
            "h1{{font-size:18px;margin:0 0 4px;}}h2{{font-size:13px;margin:24px 0 8px;}}",
            "table{{border-collapse:collapse;width:100%;}}td,th{{border-bottom:1px solid #ddd;",
            "padding:6px 8px;text-align:left;vertical-align:top;}}",
            ".num{{text-align:right;font-variant-numeric:tabular-nums;white-space:nowrap;}}",
            ".sub{{color:#666;font-size:10px;}}.facts td{{border:none;padding:2px 8px 2px 0;}}",
            ".totals td{{border:none;padding:2px 8px;}}.foot{{margin-top:28px;color:#666;",
            "font-size:9px;}}.memo{{margin-top:16px;}}",
            "</style></head><body>",
            "<h1>{title}</h1>",
            "<table class=\"facts\"><tbody>",
            "<tr><td>Document kind</td><td>{kind}</td></tr>",
            "<tr><td>Document number</td><td>{number}</td></tr>",
            "<tr><td>Sequence</td><td>{seq}</td></tr>",
            "<tr><td>Issue date</td><td>{issue}</td></tr>",
            "<tr><td>Due date</td><td>{due}</td></tr>",
            "<tr><td>Accounting date</td><td>{acct}</td></tr>",
            "<tr><td>Fiscal year</td><td>{fy}</td></tr>",
            "<tr><td>Currency</td><td>{ccy}</td></tr>",
            "<tr><td>Party</td><td>{party}</td></tr>",
            "</tbody></table>",
            "<h2>Lines</h2>",
            "<table><thead><tr><th>Description</th><th class=\"num\">Qty</th>",
            "<th class=\"num\">Unit price</th><th class=\"num\">Net</th>",
            "<th class=\"num\">Tax</th><th class=\"num\">Gross</th></tr></thead>",
            "<tbody>{rows}</tbody></table>",
            "<h2>Totals</h2>",
            "<table class=\"totals\"><tbody>",
            "<tr><td>Extended</td><td class=\"num\">{extended}</td></tr>",
            "<tr><td>Discount</td><td class=\"num\">{discount}</td></tr>",
            "<tr><td>Net</td><td class=\"num\">{net}</td></tr>",
            "<tr><td>Tax</td><td class=\"num\">{tax}</td></tr>",
            "<tr><td>Gross</td><td class=\"num\">{gross}</td></tr>",
            "<tr><td>Rounding residual</td><td class=\"num\">{residual}</td></tr>",
            "</tbody></table>",
            "<div class=\"memo\">{memo}</div>",
            "<div class=\"foot\">Snapshot header {header} · calc {calc} · policy {policy} · ",
            "render {template} v{tver}</div>",
            "</body></html>"
        ),
        locale = escape(locale),
        title = title,
        kind = escape(document_kind),
        number = escape(document_number),
        seq = sequence_number,
        issue = escape(issue_date),
        due = escape(&due_date),
        acct = escape(accounting_date),
        fy = escape(fiscal_year_key),
        ccy = escape(currency),
        party = escape(&party_id),
        rows = rows,
        extended = escape(extended_total),
        discount = escape(discount_total),
        net = escape(net_total),
        tax = escape(tax_total),
        gross = escape(gross_total),
        residual = escape(rounding_residual),
        memo = escape(&memo),
        header = escape(header_id),
        calc = escape(calc_version),
        policy = escape(policy_version),
        template = RENDER_TEMPLATE,
        tver = RENDER_TEMPLATE_VERSION,
    );

    Ok(RenderedArtifact {
        content_hash: digest::content_hash(&body),
        body,
        mime_type: RENDER_MIME.to_string(),
        render_template: RENDER_TEMPLATE.to_string(),
        template_version: RENDER_TEMPLATE_VERSION,
        locale: locale.to_string(),
    })
}
