//! AUTO-GENERATED — HC04 typed v2 surface (generator output; do not edit by hand).
#![allow(clippy::all)]
#![allow(unused_imports)]
#![allow(dead_code)]
use crate::api::v2::wire::{domain_err, DomainErr};

domain_err!(
    crate::finance::accounts::error::AccountsError,
    crate::finance::assets::error::AssetsError,
    crate::finance::authorization::error::AuthorizationError,
    crate::finance::banking::error::BankingError,
    crate::finance::close::error::CloseError,
    crate::finance::commands::error::CommandError,
    crate::finance::commercial::documents::error::DocumentError,
    crate::finance::commercial::master_data::error::MasterDataError,
    crate::finance::consolidation::error::ConsError,
    crate::finance::context::error::ContextError,
    crate::finance::controls::ControlError,
    crate::finance::copilot::enterprise::EnterpriseError,
    crate::finance::copilot::sme::error::SmeToolError,
    crate::finance::evidence::error::EvidenceError,
    crate::finance::expenses::error::ExpenseError,
    crate::finance::extensions::ExtensionError,
    crate::finance::fx::error::FxError,
    crate::finance::integrations::document_delivery::error::DeliveryError,
    crate::finance::integrations::payments::error::ProviderError,
    crate::finance::intercompany::error::IcError,
    crate::finance::inventory::error::InventoryError,
    crate::finance::jobs::error::JobsError,
    crate::finance::migration::error::MigrationError,
    crate::finance::payables::error::PayableError,
    crate::finance::posting::error::PostingError,
    crate::finance::procurement::error::ProcurementError,
    crate::finance::projects::error::ProjectsError,
    crate::finance::receivables::error::ReceivableError,
    crate::finance::reconciliation::service::error::ReconError,
    crate::finance::reporting::sme::error::SmeReportError,
    crate::finance::revenue::error::RevenueError,
    crate::finance::sales::error::SalesError,
    crate::finance::settlements::error::SettlementError,
    crate::finance::simulation::SimulationError,
    crate::finance::temporal::TemporalError,
    crate::finance::treasury::error::TreasuryError,
    crate::finance::workflow::error::WorkflowError
);

// BooksError keeps `next_action` as a private field with no accessor
// (see patches/hc04-shared-books-error-accessor.patch): until that lands
// the envelope reports the code-derived retry class.
impl DomainErr for crate::finance::books::error::BooksError {
    fn code(&self) -> String {
        self.code().to_string()
    }
    fn reason(&self) -> String {
        self.reason().to_string()
    }
    fn next_action(&self) -> String {
        "retry_or_escalate".to_string()
    }
}

impl DomainErr for crate::finance::identity::types::IdentityError {
    fn code(&self) -> String {
        self.code.as_str().to_string()
    }
    fn reason(&self) -> String {
        self.detail.clone()
    }
    fn next_action(&self) -> String {
        "verify the identity payload and retry".into()
    }
}
