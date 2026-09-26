//! Build-time wiring for the optional local runtime.
//!
//! OCR models: when `apps/core/models/text-detection.rten` and
//! `text-recognition.rten` are present (see `scripts/fetch-ocr-models.sh`),
//! `ledgermind_ocr_models` is set so the `ocr` feature embeds them into the
//! binary. When absent, the `ocr` feature still compiles but extraction
//! returns a descriptive "models not bundled" error instead of failing builds.

fn main() {
    println!("cargo::rustc-check-cfg=cfg(ledgermind_ocr_models)");
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    let detection = std::path::Path::new(&manifest).join("models/text-detection.rten");
    let recognition = std::path::Path::new(&manifest).join("models/text-recognition.rten");
    if detection.exists() && recognition.exists() {
        println!("cargo:rustc-cfg=ledgermind_ocr_models");
    }
    println!("cargo:rerun-if-changed=models/text-detection.rten");
    println!("cargo:rerun-if-changed=models/text-recognition.rten");
}
