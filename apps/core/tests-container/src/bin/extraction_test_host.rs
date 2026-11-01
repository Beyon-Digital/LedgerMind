//! Integration-test host for the exact production extraction child protocol.
fn main() {
    std::process::exit(core_lib::document_process::maybe_run_worker().unwrap_or(2));
}
