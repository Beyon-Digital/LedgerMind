//! Reading a frozen document or statement for display.

use rust_decimal::Decimal;
use sea_orm::DatabaseTransaction;
use serde_json::Value;
use uuid::Uuid;

use super::image::{self, Picture};
use super::view::{DocumentView, StatementView};
use super::{pdf, presentation, profile, statement};
use crate::finance::commands::error::CommandError;
use crate::finance::integrations::document_delivery::intents::load_verified_snapshot;
use crate::render::format_money_printed;

/// A PDF and the name to save it under.
#[derive(Debug)]
pub struct File {
    pub name: String,
    pub bytes: Vec<u8>,
}

impl axum::response::IntoResponse for File {
    fn into_response(self) -> axum::response::Response {
        use axum::http::header;
        let disposition = format!("inline; filename=\"{}\"", self.name);
        (
            [
                (header::CONTENT_TYPE, "application/pdf".to_string()),
                (header::CONTENT_DISPOSITION, disposition),
                (header::CACHE_CONTROL, "no-store".to_string()),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
            ],
            self.bytes,
        )
            .into_response()
    }
}

/// `INV/2026/7` as `INV-2026-7.pdf`: safe in a header and on any disk.
fn file_name(parts: &[&str]) -> String {
    let mut name = String::new();
    for c in parts.join("-").chars() {
        match c {
            c if c.is_ascii_alphanumeric() || c == '.' => name.push(c),
            _ if !name.ends_with('-') && !name.is_empty() => name.push('-'),
            _ => {}
        }
    }
    format!("{}.pdf", name.trim_matches(['-', '.']))
}

/// An issued document as its customer sees it.
pub async fn document(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
) -> Result<DocumentView, CommandError> {
    presentation::require_issued(tx, entity_id, header_id).await?;
    let facts = presentation::frozen(tx, entity_id, header_id)
        .await?
        .ok_or_else(|| CommandError::feature_unavailable("presentation_not_captured"))?;
    let (_, snapshot) = load_verified_snapshot(tx, entity_id, header_id).await?;
    let facts = presentation::with_own_number(tx, header_id, facts["facts"].clone()).await?;
    DocumentView::build(&snapshot, &facts)
}

/// Refuse a document that would show its customer another amount than the one
/// it is owed for. Called as an invoice that collects income tax issues.
pub async fn require_shown_due(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
    due: &Decimal,
) -> Result<(), CommandError> {
    let view = document(tx, entity_id, header_id).await?;
    if view.total != format_money_printed(due, &view.currency) {
        return Err(CommandError::forbidden(
            "document_does_not_show_what_is_due",
        ));
    }
    Ok(())
}

async fn logo(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    sha256: Option<&str>,
) -> Result<Option<Picture>, CommandError> {
    let Some(sha256) = sha256 else {
        return Ok(None);
    };
    Ok(profile::logo(tx, entity_id, sha256)
        .await?
        // It was decoded when it was saved, so this cannot fail in practice.
        .and_then(|(mime, bytes)| image::decode(&mime, &bytes).ok()))
}

pub async fn document_pdf(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    header_id: &Uuid,
) -> Result<File, CommandError> {
    let view = document(tx, entity_id, header_id).await?;
    let logo = logo(tx, entity_id, view.logo_sha256.as_deref()).await?;
    Ok(File {
        name: file_name(&[&view.title, &view.number]),
        bytes: pdf::document(&view, logo)?,
    })
}

pub async fn statement_payload(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    statement_id: &Uuid,
) -> Result<Value, CommandError> {
    statement::get(tx, entity_id, statement_id)
        .await?
        .ok_or_else(|| CommandError::not_found("customer_statement", statement_id))
}

pub async fn statement_pdf(
    tx: &DatabaseTransaction,
    entity_id: &Uuid,
    statement_id: &Uuid,
) -> Result<File, CommandError> {
    let stored = statement_payload(tx, entity_id, statement_id).await?;
    let view = StatementView::build(&stored["payload"])?;
    let logo = logo(tx, entity_id, view.logo_sha256.as_deref()).await?;
    Ok(File {
        name: file_name(&["Statement", &view.from, &view.to]),
        bytes: pdf::statement(&view, logo)?,
    })
}

#[cfg(test)]
mod tests {
    use super::file_name;

    #[test]
    fn a_file_name_cannot_leave_its_header_or_folder() {
        assert_eq!(
            file_name(&["Tax invoice", "INV/2026/7"]),
            "Tax-invoice-INV-2026-7.pdf"
        );
        assert_eq!(file_name(&["Invoice", "\"\r\n../x"]), "Invoice-..-x.pdf");
    }
}
