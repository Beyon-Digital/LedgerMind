//! Build script for the retained gRPC wire surface.
//!
//! Protobuf codegen runs **only** when the non-default `grpc` feature is
//! enabled. On the default build this script does nothing beyond declaring its
//! rerun triggers, so `cargo check --workspace` compiles neither `tonic-build`
//! nor the protobuf compiler and never reads `proto/ledger.proto`.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Declared unconditionally so that enabling the feature later, or editing
    // the frozen contract, invalidates the cached build.
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=proto/ledger.proto");

    if std::env::var_os("CARGO_FEATURE_GRPC").is_none() {
        return Ok(());
    }

    compile_wire_contract()
}

/// Compiles `proto/ledger.proto` into prost message types and tonic service
/// stubs.
///
/// The proto file is consumed exactly as checked in — no include-path rewriting,
/// no field or option overrides — because the contract is frozen and the
/// `default_build_surface` integration test pins its bytes.
#[cfg(feature = "grpc")]
fn compile_wire_contract() -> Result<(), Box<dyn std::error::Error>> {
    // `prost-build` shells out to `protoc`; point it at the vendored binary so
    // the build does not depend on what happens to be installed.
    unsafe {
        std::env::set_var("PROTOC", protoc_bin_vendored::protoc_bin_path()?);
    }

    tonic_build::compile_protos("proto/ledger.proto")?;

    Ok(())
}

#[cfg(not(feature = "grpc"))]
fn compile_wire_contract() -> Result<(), Box<dyn std::error::Error>> {
    // Reached only if Cargo stops passing feature cfgs to build scripts while
    // still setting `CARGO_FEATURE_GRPC`. Failing loudly beats silently
    // skipping codegen and emitting a confusing "file not found" from
    // `include_proto!`.
    Err("the grpc feature is active but its build dependencies were not compiled".into())
}
