//! The email a customer gets. The gateway takes one body and no attachment,
//! sender name or reply address, so the body says who it is from, how to reply
//! and where to open the document.

use super::view::DocumentView;

/// Where the worker puts the link as it sends (see `links`).
pub const LINK: &str = "{{document-link}}";
/// Added to the link for the page that stops reminders.
pub const STOP_PATH: &str = "/stop";
const MAX_SUBJECT: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub subject: String,
    pub html: String,
}

/// How firmly a reminder is worded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Friendly,
    Firm,
    Final,
}

impl Tone {
    pub fn as_str(self) -> &'static str {
        match self {
            Tone::Friendly => "FRIENDLY",
            Tone::Firm => "FIRM",
            Tone::Final => "FINAL",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        [Tone::Friendly, Tone::Firm, Tone::Final]
            .into_iter()
            .find(|t| t.as_str() == raw)
    }
}

/// What a reminder says is owed, as printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owed {
    pub amount: String,
    pub due_date: String,
    pub tone: Tone,
}

/// Text made safe for HTML. Braces go too, so no name can stand in for the link.
fn escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 8);
    for c in raw.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '{' => out.push_str("&#123;"),
            '}' => out.push_str("&#125;"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

fn subject(raw: &str) -> String {
    raw.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_SUBJECT)
        .collect()
}

fn noun(kind: &str) -> &'static str {
    match kind {
        "QUOTE" => "quotation",
        "CREDIT_NOTE" => "credit note",
        _ => "invoice",
    }
}

fn day(iso: &str) -> String {
    chrono::NaiveDate::parse_from_str(iso, "%Y-%m-%d")
        .map(|d| d.format("%-d %B %Y").to_string())
        .unwrap_or_else(|_| iso.to_string())
}

/// `sentences` and `stop` are ours; everything else is escaped here.
fn page(view: &DocumentView, sentences: &[String], stop: bool) -> String {
    let p = |text: &str| format!("<p style=\"margin:0 0 16px\">{}</p>", escape(text));
    let mut body = String::from(
        "<!DOCTYPE html><html><body style=\"margin:0;padding:24px;\
         font:16px/1.5 Arial,Helvetica,sans-serif;color:#17191f\">",
    );
    body.push_str(&p(&format!("Hello {},", view.buyer.name)));
    for sentence in sentences {
        body.push_str(&p(sentence));
    }
    body.push_str(&format!(
        "<p style=\"margin:0 0 16px\"><a href=\"{LINK}\">Open the {}</a></p>",
        noun(&view.kind)
    ));
    body.push_str(&p(&view.seller.name));
    let reply = match &view.seller.email {
        Some(email) => format!("To reply, write to {email}."),
        None => format!("To reply, contact {}.", view.seller.name),
    };
    body.push_str(&p(&reply));
    if let Some(note) = &view.footer_note {
        body.push_str(&p(note));
    }
    if stop {
        body.push_str(&format!(
            "<p style=\"margin:0;font-size:13px\"><a href=\"{LINK}{STOP_PATH}\">\
             Stop payment reminders</a></p>"
        ));
    }
    body.push_str("</body></html>");
    body
}

/// The email that sends a document.
pub fn document(view: &DocumentView) -> Message {
    let noun = noun(&view.kind);
    let mut sentence = format!(
        "Here is {noun} {} for {} {}",
        view.number, view.currency, view.total
    );
    match (view.kind.as_str(), &view.due_date) {
        ("INVOICE", Some(due)) => sentence.push_str(&format!(", due on {}", day(due))),
        ("QUOTE", Some(until)) => sentence.push_str(&format!(", valid until {}", day(until))),
        _ => {}
    }
    sentence.push('.');
    Message {
        subject: subject(&format!(
            "{} {} from {}",
            view.title, view.number, view.seller.name
        )),
        html: page(view, &[sentence], false),
    }
}

/// The email that reminds about an invoice.
pub fn reminder(view: &DocumentView, owed: &Owed, today: &str) -> Message {
    let (number, due) = (&view.number, day(&owed.due_date));
    let amount = format!("{} {}", view.currency, owed.amount);
    // ISO dates sort as text.
    let late = owed.due_date.as_str() < today;
    let fact = if late {
        format!("{amount} is still open on invoice {number}, which was due on {due}.")
    } else {
        format!("{amount} is open on invoice {number}, due on {due}.")
    };
    let ask = match owed.tone {
        Tone::Friendly => "If you have already paid, thank you, and please ignore this email.",
        Tone::Firm => "Please pay it, or reply to tell us when you will.",
        Tone::Final => "Please pay it now, or reply today if something is wrong with the invoice.",
    };
    let subject_line = if late {
        format!(
            "Payment overdue: invoice {number} from {}",
            view.seller.name
        )
    } else {
        format!(
            "Payment reminder: invoice {number} from {}",
            view.seller.name
        )
    };
    Message {
        subject: subject(&subject_line),
        html: page(view, &[fact, ask.to_string()], true),
    }
}

/// The pinned body with the link in place.
pub fn with_link(html: &str, url: &str) -> String {
    html.replace(LINK, &escape(url))
}

#[cfg(test)]
mod tests {
    use super::super::view::Contact;
    use super::*;
    use proptest::prelude::*;

    fn view(kind: &str, text: &[String; 5]) -> DocumentView {
        let [name, buyer, number, note, email] = text.clone();
        DocumentView {
            kind: kind.into(),
            title: "Tax invoice".into(),
            number,
            issue_date: "2026-12-25".into(),
            due_date: Some("2027-01-24".into()),
            currency: "INR".into(),
            seller: Contact {
                name,
                email: Some(email),
                ..Contact::default()
            },
            buyer: Contact {
                name: buyer,
                ..Contact::default()
            },
            place_of_supply: None,
            original: None,
            reason: None,
            lines: vec![],
            prices_include_tax: false,
            subtotal: "1,000.00".into(),
            taxes: vec![],
            rounding: None,
            total: "1,180.00".into(),
            exact_total: None,
            tax_payable_by_recipient: false,
            reverse_charge: vec![],
            tax_summary: vec![],
            memo: None,
            footer_note: Some(note),
            bank: None,
            upi_id: None,
            logo_sha256: None,
        }
    }

    /// The tags of a page, with their attributes.
    fn tags(html: &str) -> Vec<&str> {
        html.split('<')
            .skip(1)
            .map(|t| &t[..t.find('>').expect("a closed tag")])
            .collect()
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

        /// Property 23: escaping. Validates: Requirement 2.10.
        #[test]
        fn property_23_no_data_becomes_markup(
            raw in proptest::array::uniform5(
                "(<script>|</p>|\"|'|&|<a href=x>|\\{\\{document-link\\}\\}|[ -~\u{0}-\u{1f}क₹]){0,12}"
            ),
            kind in prop_oneof![Just("INVOICE"), Just("QUOTE"), Just("CREDIT_NOTE")],
        ) {
            let plain = std::array::from_fn(|i| format!("plain{i}"));
            let owed = Owed {
                amount: "1.00".into(), due_date: "2026-12-01".into(), tone: Tone::Firm,
            };
            let made = |text: &[String; 5]| {
                let v = view(kind, text);
                [document(&v), reminder(&v, &owed, "2026-12-25")]
            };
            for (hostile, safe) in made(&raw).iter().zip(&made(&plain)) {
                prop_assert_eq!(tags(&hostile.html), tags(&safe.html));
                prop_assert_eq!(
                    hostile.html.matches(LINK).count(),
                    safe.html.matches(LINK).count()
                );
                for text in &raw {
                    prop_assert!(hostile.html.contains(&escape(text)));
                }
                prop_assert!(!hostile.subject.chars().any(char::is_control));
                prop_assert!(hostile.subject.chars().count() <= MAX_SUBJECT);
            }
        }
    }

    #[test]
    fn only_a_reminder_offers_to_stop_reminders() {
        let text = ["Aster", "Birch", "INV/7", "Thanks", "a@b.example"].map(String::from);
        let view = view("INVOICE", &text);
        let sent = document(&view);
        assert_eq!(sent.subject, "Tax invoice INV/7 from Aster");
        assert!(sent
            .html
            .contains("for INR 1,180.00, due on 24 January 2027."));
        assert!(!sent.html.contains(STOP_PATH));
        let owed = Owed {
            amount: "500.00".into(),
            due_date: "2026-12-01".into(),
            tone: Tone::Friendly,
        };
        let html = reminder(&view, &owed, "2026-12-25").html;
        let html = with_link(&html, "https://books.example/d/abc");
        assert!(html.contains("href=\"https://books.example/d/abc/stop\""));
        assert!(!html.contains(LINK));
    }
}
