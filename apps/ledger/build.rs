fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Compile the ledger.proto contract into Rust types and gRPC service
    // stubs via prost/tonic-build at build time.
    tonic_build::compile_protos("proto/ledger.proto")?;
    Ok(())
}
