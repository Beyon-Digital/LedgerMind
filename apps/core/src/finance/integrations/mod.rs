//! Finance OS integrations lane — external-facing adapters built on the
//! jobs/outbox substrate (P08). Each submodule is an independently wired
//! work package (see `docs/finance-os/proposals/`).

pub mod document_delivery;
pub mod mail_gateway;
pub mod payments;
