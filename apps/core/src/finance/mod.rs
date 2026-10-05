//! Finance OS domain modules — the controller wires `pub mod finance;` in
//! `lib.rs` (see `docs/finance-os/proposals/P04/registration.md`).

pub mod assets;
pub mod authorization;
pub mod banking;
pub mod books;
pub mod close;
pub mod commands;
pub mod commercial;
pub mod consolidation;
pub mod context;
pub mod controls;
pub mod copilot;
pub mod evidence;
pub mod expenses;
pub mod extensions;
pub mod fx;
pub mod identity;
pub mod integrations;
pub mod intercompany;
pub mod inventory;
pub mod jobs;
pub mod migration;
pub mod payables;
pub mod posting;
pub mod procurement;
pub mod projects;
pub mod receivables;
pub mod reconciliation;
pub mod reporting;
pub mod revenue;
pub mod settlements;
pub mod simulation;
pub mod temporal;
pub mod treasury;
pub mod v2reads;
pub mod workflow;
