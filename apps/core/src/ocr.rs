//! Document text extraction. Embedded PDF text works in every build; the
//! optional `ocr` feature adds image OCR, a bundled pure-Rust PDF renderer and
//! lexical DOCX/XLSX source extraction. UTF-8 text works in every build.
//!
//! Pure-local OCR powered by `ocrs`/`rten`: downloaded media bytes decode via
//! the `image` crate, run through the bundled detection+recognition models,
//! and the extracted text is cached as a tenant-scoped sidecar object
//! (`{tenant}/_extracted/{media_id}.json`) so repeat extraction is a cheap
//! backend read — never a model re-run.
//!
//! Model resolution order:
//! 1. `LEDGERMIND_OCR_MODELS_DIR` — operator-provided `.rten` pair
//!    (`text-detection.rten` + `text-recognition.rten`).
//! 2. Embedded bytes — present when the models were fetched into
//!    `apps/core/models/` before compiling (see `scripts/fetch-ocr-models.sh`
//!    and `build.rs`'s `ledgermind_ocr_models` cfg). Bytes are materialized
//!    once into `<data>/ocr-models/` (rten loads from files).
//! 3. Unavailable → [`OcrError::ModelsUnavailable`] → HTTP 503.
//!
//! Page, pixel, byte and text bounds protect the extraction worker. No system
//! PDF executable or external service is needed for local extraction.

use std::path::Path;
#[cfg(feature = "ocr")]
use std::{path::PathBuf, sync::OnceLock};

use serde::Serialize;

use crate::auth::TenantContext;
use crate::db::DbRegistry;
use crate::media::{self, MediaBackend};

#[cfg(feature = "ocr")]
mod documents;
#[cfg(feature = "ocr")]
pub mod suggestions;

/// The cells of a workbook's first sheet with any, as text, row by row.
#[cfg(feature = "ocr")]
pub(crate) fn first_sheet(bytes: &[u8]) -> Result<Vec<Vec<String>>, OcrError> {
    documents::first_sheet(bytes)
}

/// Operator override for the model directory.
pub const OCR_MODELS_DIR_ENV: &str = "LEDGERMIND_OCR_MODELS_DIR";

#[cfg(feature = "ocr")]
const DETECTION_MODEL: &str = "text-detection.rten";
#[cfg(feature = "ocr")]
const RECOGNITION_MODEL: &str = "text-recognition.rten";

#[cfg(all(feature = "ocr", ledgermind_ocr_models))]
const EMBEDDED_DETECTION: &[u8] = include_bytes!("../models/text-detection.rten");
#[cfg(all(feature = "ocr", ledgermind_ocr_models))]
const EMBEDDED_RECOGNITION: &[u8] = include_bytes!("../models/text-recognition.rten");

/// Extraction failures mapped by callers (`api` → envelope, `tools` → Service).
#[derive(Debug)]
pub enum OcrError {
    /// The stored object is not a supported PDF or image.
    Unsupported(String),
    Invalid(String),
    Limit(String),
    Timeout(String),
    Busy(String),
    Encrypted,
    /// Models are neither bundled nor operator-provided.
    ModelsUnavailable(String),
    /// The media read itself failed (not found / scope denied / storage).
    Media(media::MediaError),
    /// Decode or inference failure.
    Engine(String),
    /// Cache persistence failed.
    Storage(String),
}

impl std::fmt::Display for OcrError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OcrError::Unsupported(m) => write!(f, "unsupported document type: {m}"),
            OcrError::Invalid(m) => write!(f, "invalid document: {m}"),
            OcrError::Limit(m) => write!(f, "document processing limit: {m}"),
            OcrError::Timeout(m) => write!(f, "document processing deadline: {m}"),
            OcrError::Busy(m) => write!(f, "document processor busy: {m}"),
            OcrError::Encrypted => write!(f, "password-protected PDF; upload an unlocked copy"),
            OcrError::ModelsUnavailable(m) => write!(f, "ocr models unavailable: {m}"),
            OcrError::Media(e) => write!(f, "{e}"),
            OcrError::Engine(m) => write!(f, "ocr engine: {m}"),
            OcrError::Storage(m) => write!(f, "ocr cache: {m}"),
        }
    }
}
impl std::error::Error for OcrError {}
impl From<media::MediaError> for OcrError {
    fn from(e: media::MediaError) -> Self {
        OcrError::Media(e)
    }
}

/// The extraction response — `{object, text, cached, engine}`.
#[derive(Debug, Clone, Serialize)]
pub struct Extraction {
    /// The media object that was extracted.
    pub object: media::MediaObject,
    /// Extracted UTF-8 text (may be empty when the image contains none).
    pub text: String,
    /// True when served from the sidecar cache rather than re-inference.
    pub cached: bool,
    /// Engine identifier for observability.
    pub engine: String,
    pub pages: Vec<ExtractedPage>,
    pub warnings: Vec<String>,
}

/// Cached sidecar payload — enough metadata for a reader to trust/expire it.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct Sidecar {
    engine: String,
    media_id: String,
    checksum_sha256: String,
    text: String,
    extracted_at: String,
    #[serde(default)]
    parser_version: String,
    #[serde(default)]
    pages: Vec<ExtractedPage>,
    #[serde(default)]
    warnings: Vec<String>,
}

fn sidecar_key(tenant_id: &str, media_id: &str) -> String {
    format!("{tenant_id}/_extracted/{media_id}.json")
}

/// Locate the model pair: env dir first, then the materialized embedded
/// pair under `<data>/ocr-models` (written on first use).
#[cfg(feature = "ocr")]
fn model_paths(data_dir: Option<&Path>) -> Result<(PathBuf, PathBuf), OcrError> {
    if let Ok(dir) = std::env::var(OCR_MODELS_DIR_ENV) {
        let det = Path::new(&dir).join(DETECTION_MODEL);
        let rec = Path::new(&dir).join(RECOGNITION_MODEL);
        if det.is_file() && rec.is_file() {
            return Ok((det, rec));
        }
        return Err(OcrError::ModelsUnavailable(format!(
            "{OCR_MODELS_DIR_ENV} set but {DETECTION_MODEL}/{RECOGNITION_MODEL} not found in {dir}"
        )));
    }
    #[cfg(ledgermind_ocr_models)]
    {
        let base = data_dir
            .map(|d| d.join("ocr-models"))
            .unwrap_or_else(|| std::env::temp_dir().join("ledgermind-ocr-models"));
        let det = base.join(DETECTION_MODEL);
        let rec = base.join(RECOGNITION_MODEL);
        if !det.is_file() {
            materialize_model(&base, &det, EMBEDDED_DETECTION)
                .map_err(|e| OcrError::Storage(format!("materialize {DETECTION_MODEL}: {e}")))?;
        }
        if !rec.is_file() {
            materialize_model(&base, &rec, EMBEDDED_RECOGNITION)
                .map_err(|e| OcrError::Storage(format!("materialize {RECOGNITION_MODEL}: {e}")))?;
        }
        Ok((det, rec))
    }
    #[cfg(not(ledgermind_ocr_models))]
    {
        let _ = data_dir;
        Err(OcrError::ModelsUnavailable(
            "ocr models were not bundled at build time; set LEDGERMIND_OCR_MODELS_DIR \
             or run scripts/fetch-ocr-models.sh and rebuild"
                .to_string(),
        ))
    }
}

#[cfg(all(feature = "ocr", ledgermind_ocr_models))]
fn materialize_model(base: &Path, destination: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(base)?;
    let pending = base.join(format!(".model-{}.tmp", uuid::Uuid::new_v4()));
    std::fs::write(&pending, bytes)?;
    match std::fs::rename(&pending, destination) {
        Ok(()) => Ok(()),
        Err(_) if destination.is_file() => {
            let _ = std::fs::remove_file(&pending);
            Ok(())
        }
        Err(error) => {
            let _ = std::fs::remove_file(&pending);
            Err(error)
        }
    }
}

/// `true` when this build + environment can run inference — the status
/// endpoint reports this without constructing the engine.
pub fn available() -> bool {
    #[cfg(feature = "ocr")]
    {
        if let Ok(dir) = std::env::var(OCR_MODELS_DIR_ENV) {
            return Path::new(&dir).join(DETECTION_MODEL).is_file()
                && Path::new(&dir).join(RECOGNITION_MODEL).is_file();
        }
        cfg!(ledgermind_ocr_models)
    }
    #[cfg(not(feature = "ocr"))]
    {
        false
    }
}

/// Log once at process start whether image and scanned-PDF extraction can run,
/// so an image built without the pinned models is visible in the first lines
/// of the log instead of only on the first upload (`OCR_MODELS_UNAVAILABLE`).
pub fn log_boot_status(process: &str) {
    let compiled = cfg!(feature = "ocr");
    if available() {
        tracing::info!(process, ocr_compiled = compiled, "OCR models available");
    } else {
        tracing::warn!(
            process,
            ocr_compiled = compiled,
            "OCR models unavailable: image and scanned-PDF extraction will report OCR_MODELS_UNAVAILABLE"
        );
    }
}

#[cfg(feature = "ocr")]
static ENGINE: OnceLock<ocrs::OcrEngine> = OnceLock::new();

#[cfg(feature = "ocr")]
fn engine(data_dir: Option<&Path>) -> Result<&'static ocrs::OcrEngine, OcrError> {
    // Only a successfully built engine is cached: a transient failure (models
    // not yet materialized, first-boot fs error) must not poison the process
    // until restart.
    if let Some(engine) = ENGINE.get() {
        return Ok(engine);
    }
    let (det, rec) = model_paths(data_dir)?;
    let detection =
        rten::Model::load_file(&det).map_err(|e| OcrError::Engine(format!("load {det:?}: {e}")))?;
    let recognition =
        rten::Model::load_file(&rec).map_err(|e| OcrError::Engine(format!("load {rec:?}: {e}")))?;
    let built = ocrs::OcrEngine::new(ocrs::OcrEngineParams {
        detection_model: Some(detection),
        recognition_model: Some(recognition),
        ..Default::default()
    })
    .map_err(|e| OcrError::Engine(format!("init: {e}")))?;
    Ok(ENGINE.get_or_init(|| built))
}

/// Extract text from a media object's bytes.
///
/// `bytes` must decode as a still image (PNG/JPEG/WebP/BMP/TIFF/GIF per the
/// `image` feature set). Returns `{text, confidence}`-ish payload — ocrs
/// yields plain text; layout detail is a follow-up.
#[cfg(feature = "ocr")]
pub fn extract_image_text(data_dir: Option<&Path>, bytes: &[u8]) -> Result<String, OcrError> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| OcrError::Invalid("image format could not be read".into()))?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(12_000);
    limits.max_image_height = Some(12_000);
    limits.max_alloc = Some(MAX_IMAGE_PIXELS * 4);
    reader.limits(limits);
    let image = reader.decode().map_err(|_| {
        OcrError::Invalid("image could not be decoded within the processing limits".into())
    })?;
    let rgb = image.into_rgb8();
    let (w, h) = rgb.dimensions();
    infer_rgb(data_dir, rgb.as_raw(), w, h)
}

#[cfg(feature = "ocr")]
fn infer_rgb(data_dir: Option<&Path>, rgb: &[u8], w: u32, h: u32) -> Result<String, OcrError> {
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_IMAGE_PIXELS {
        return Err(OcrError::Limit("image exceeds 24 million pixels".into()));
    }
    let engine = engine(data_dir)?;
    let source = ocrs::ImageSource::from_bytes(rgb, (w, h))
        .map_err(|e| OcrError::Engine(format!("image source: {e}")))?;
    let input = engine
        .prepare_input(source)
        .map_err(|e| OcrError::Engine(format!("prepare: {e}")))?;
    engine
        .get_text(&input)
        .map_err(|e| OcrError::Engine(format!("inference: {e}")))
}

/// Extract text for a stored media object — cache-read first, then decode +
/// infer + sidecar-write through the same media backend the bytes came from.
///
/// `data_dir` is the local-runtime root (None outside local mode — models
/// then resolve from `LEDGERMIND_OCR_MODELS_DIR` or the embedded pair
/// materialized under the OS temp dir).
pub async fn extract_media_text(
    registry: &DbRegistry,
    ctx: &TenantContext,
    backend: &MediaBackend,
    media_id: &str,
    data_dir: Option<&Path>,
) -> Result<Extraction, OcrError> {
    extract_media_text_inner(registry, ctx, backend, media_id, data_dir, true).await
}

/// [`extract_media_text`] that never queues for an extraction slot: a cached
/// text is returned, otherwise a busy pool answers `Busy` at once. Used by chat
/// turns, which must not wait behind the media routes. A successful run still
/// writes the sidecar, so the next read is a cache hit.
pub async fn extract_media_text_nowait(
    registry: &DbRegistry,
    ctx: &TenantContext,
    backend: &MediaBackend,
    media_id: &str,
    data_dir: Option<&Path>,
) -> Result<Extraction, OcrError> {
    extract_media_text_inner(registry, ctx, backend, media_id, data_dir, false).await
}

/// The cached text for a media object, if a current sidecar exists. Reads only
/// the sidecar (same checksum and parser-version checks as extraction) and never
/// runs the extractor.
pub async fn cached_media_text(
    registry: &DbRegistry,
    ctx: &TenantContext,
    backend: &MediaBackend,
    media_id: &str,
) -> Result<Option<Extraction>, OcrError> {
    let object = media::get_object(registry, ctx, media_id).await?;
    Ok(read_sidecar(ctx, backend, object).await.ok())
}

/// A current sidecar as an [`Extraction`], or the object back when there is none.
async fn read_sidecar(
    ctx: &TenantContext,
    backend: &MediaBackend,
    object: media::MediaObject,
) -> Result<Extraction, media::MediaObject> {
    // Sidecar read: same tenant-scoped key namespace as the media bytes.
    let cache_key = sidecar_key(&ctx.tenant_id, &object.id);
    if let Ok(Some(cached)) = backend.get(&cache_key, 16 * 1024 * 1024).await {
        if let Ok(sidecar) = serde_json::from_slice::<Sidecar>(&cached) {
            if sidecar.checksum_sha256 == object.checksum_sha256
                && sidecar.media_id == object.id
                && sidecar.parser_version == PARSER_VERSION
            {
                return Ok(Extraction {
                    object,
                    text: sidecar.text,
                    cached: true,
                    engine: sidecar.engine,
                    pages: sidecar.pages,
                    warnings: sidecar.warnings,
                });
            }
        }
    }
    Err(object)
}

async fn extract_media_text_inner(
    registry: &DbRegistry,
    ctx: &TenantContext,
    backend: &MediaBackend,
    media_id: &str,
    data_dir: Option<&Path>,
    wait_for_slot: bool,
) -> Result<Extraction, OcrError> {
    let object = media::get_object(registry, ctx, media_id).await?;
    let object = match read_sidecar(ctx, backend, object).await {
        Ok(hit) => return Ok(hit),
        Err(object) => object,
    };
    let cache_key = sidecar_key(&ctx.tenant_id, &object.id);

    // A caller that must not queue checks for a free slot BEFORE pulling the
    // bytes (up to 25 MiB) from storage; `extract_document_nowait` then makes
    // the authoritative claim.
    if !wait_for_slot && !crate::document_process::has_free_slot() {
        return Err(OcrError::Busy(
            "Document processing is at capacity; try again shortly.".into(),
        ));
    }
    let (object, bytes) = media::download(registry, ctx, backend, media_id).await?;
    let content_type =
        extraction_content_type(&object.content_type, object.original_filename.as_deref());
    let data_dir = data_dir.map(Path::to_path_buf);
    let document = if wait_for_slot {
        crate::document_process::extract_document(data_dir, content_type, bytes).await?
    } else {
        crate::document_process::extract_document_nowait(data_dir, content_type, bytes).await?
    };
    let text = document.text;
    let sidecar = Sidecar {
        engine: document.engine.clone(),
        parser_version: PARSER_VERSION.into(),
        pages: document.pages.clone(),
        warnings: document.warnings.clone(),
        media_id: object.id.clone(),
        checksum_sha256: object.checksum_sha256.clone(),
        text: text.clone(),
        extracted_at: crate::render::format_utc_isoformat(chrono::Utc::now()),
    };
    let payload = serde_json::to_vec(&sidecar).unwrap_or_default();
    // Cache write is best-effort: a storage failure must not lose the text.
    let _ = backend.put(&cache_key, "application/json", &payload).await;

    Ok(Extraction {
        object,
        text,
        cached: false,
        engine: document.engine,
        pages: document.pages,
        warnings: document.warnings,
    })
}

#[cfg(not(feature = "ocr"))]
pub fn extract_image_text(_data_dir: Option<&Path>, _bytes: &[u8]) -> Result<String, OcrError> {
    Err(OcrError::ModelsUnavailable(
        "image extraction is disabled in this build; install an OCR-enabled runtime".into(),
    ))
}

pub const PARSER_VERSION: &str = "document-text-v3";
pub const MAX_DOCUMENT_BYTES: usize = 25 * 1024 * 1024;
pub const MAX_DOCUMENT_PAGES: usize = 100;
pub const MAX_IMAGE_PIXELS: u64 = 24_000_000;
pub const MAX_TEXT_BYTES: usize = 512 * 1024;
const MAX_PROCESSING_SECONDS: u64 = 100;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ExtractedPage {
    /// One-based page number, suitable for source citations.
    pub page: usize,
    pub text: String,
    pub method: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DocumentText {
    pub text: String,
    pub pages: Vec<ExtractedPage>,
    pub warnings: Vec<String>,
    pub engine: String,
}

/// Native pickers and older vault uploads may have a generic MIME type.
/// A filename can choose a bounded parser, never a file path or executable.
fn extraction_content_type(content_type: &str, filename: Option<&str>) -> String {
    let base = content_type.split(';').next().unwrap_or("").trim();
    if !matches!(
        base.to_ascii_lowercase().as_str(),
        "" | "application/octet-stream" | "application/zip"
    ) {
        return content_type.to_owned();
    }
    let filename = filename.unwrap_or("").to_ascii_lowercase();
    let inferred = if filename.ends_with(".xlsx") {
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
    } else if filename.ends_with(".docx") {
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
    } else if filename.ends_with(".pdf") {
        "application/pdf"
    } else if filename.ends_with(".csv") || filename.ends_with(".txt") {
        "text/plain"
    } else if filename.ends_with(".json") {
        "application/json"
    } else {
        content_type
    };
    inferred.to_owned()
}

fn source_document(text: String, engine: &str, warning: &str) -> Result<DocumentText, OcrError> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(OcrError::Limit(
            "maximum extracted text is 512 KiB; split this document".into(),
        ));
    }
    Ok(finish_document(
        vec![ExtractedPage {
            page: 1,
            text,
            method: "source_text".into(),
        }],
        vec![warning.into()],
        engine,
    ))
}

/// Pure byte-level entrypoint shared by the media delegate and durable
/// evidence jobs. Financial parsing never runs on the async runtime threads.
pub fn extract_document_bytes(
    data_dir: Option<&Path>,
    content_type: &str,
    bytes: &[u8],
) -> Result<DocumentText, OcrError> {
    if bytes.len() > MAX_DOCUMENT_BYTES {
        return Err(OcrError::Limit("maximum document size is 25 MiB".into()));
    }
    let content_type = content_type.split(';').next().unwrap_or("").trim();
    if content_type.eq_ignore_ascii_case("application/pdf") || bytes.starts_with(b"%PDF-") {
        return extract_pdf(data_dir, bytes);
    }
    let content_type = content_type.to_ascii_lowercase();
    if content_type.starts_with("text/")
        || matches!(
            content_type.as_str(),
            "application/json" | "application/csv"
        )
    {
        if bytes.len() > MAX_TEXT_BYTES {
            return Err(OcrError::Limit(
                "maximum extracted text is 512 KiB; split this document".into(),
            ));
        }
        let text = std::str::from_utf8(bytes)
            .map_err(|_| OcrError::Invalid("save the document as UTF-8 text and retry".into()))?
            .to_owned();
        return source_document(text, "utf8-v1", "Source text requires review; extraction does not verify dates, amounts or eligibility.");
    }
    #[cfg(feature = "ocr")]
    let office_type = if matches!(
        content_type.as_str(),
        "application/octet-stream" | "application/zip"
    ) && bytes.starts_with(b"PK")
    {
        documents::office_content_type(bytes)?
    } else {
        None
    };
    #[cfg(feature = "ocr")]
    match office_type.unwrap_or(content_type.as_str()) {
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => {
            return source_document(documents::xlsx_text(bytes)?, "xlsx-lexical-v1", "Sheet and cell references identify source values; formula caches are unverified and formulas are never evaluated.");
        }
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => {
            return source_document(documents::docx_text(bytes)?, "docx-text-v1", "Paragraph and table references identify source locations; the page number is a text part, not the original document pagination.");
        }
        _ => (),
    }
    if !content_type.to_ascii_lowercase().starts_with("image/") && !supported_image_signature(bytes)
    {
        return Err(OcrError::Unsupported(
            "upload a PDF, supported image or UTF-8 text; OCR-enabled builds also support DOCX and XLSX".into(),
        ));
    }
    let text = extract_image_text(data_dir, bytes)?;
    if text.len() > MAX_TEXT_BYTES {
        return Err(OcrError::Limit("maximum extracted text is 512 KiB".into()));
    }
    Ok(finish_document(
        vec![ExtractedPage {
            page: 1,
            text,
            method: "ocr".into(),
        }],
        vec![],
        "ocrs",
    ))
}

/// Legacy uploads and native pickers can store a generic MIME type. Only
/// known bounded image signatures select the decoder; decoding still verifies
/// the complete format and enforces image allocation/pixel limits.
fn supported_image_signature(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(b"\xff\xd8\xff")
        || (bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"))
        || bytes.starts_with(b"BM")
        || [b"II*\0", b"MM\0*", b"II+\0", b"MM\0+"]
            .iter()
            .any(|magic| bytes.starts_with(*magic))
        || bytes.starts_with(b"GIF87a")
        || bytes.starts_with(b"GIF89a")
}

fn extract_pdf(data_dir: Option<&Path>, bytes: &[u8]) -> Result<DocumentText, OcrError> {
    let started = std::time::Instant::now();
    let doc = pdf_extract::Document::load_mem(bytes).map_err(|error| match error {
        pdf_extract::Error::InvalidPassword | pdf_extract::Error::Decryption(_) => {
            OcrError::Encrypted
        }
        _ => OcrError::Invalid("PDF could not be opened; it may be damaged".into()),
    })?;
    if doc.is_encrypted() {
        return Err(OcrError::Encrypted);
    }
    let page_numbers = doc.get_pages();
    if page_numbers.is_empty() {
        return Err(OcrError::Invalid("PDF contains no pages".into()));
    }
    if page_numbers.len() > MAX_DOCUMENT_PAGES {
        return Err(OcrError::Limit(
            "maximum PDF length is 100 pages; split this file into smaller documents".into(),
        ));
    }
    let mut pages = Vec::with_capacity(page_numbers.len());
    let mut warnings = Vec::new();
    let mut text_bytes = 0;
    for (index, number) in page_numbers.keys().enumerate() {
        if started.elapsed().as_secs() >= MAX_PROCESSING_SECONDS {
            warnings
                .push("Processing time limit reached; remaining pages need manual review.".into());
            break;
        }
        let mut output_text = BoundedText::new(MAX_TEXT_BYTES - text_bytes, started);
        // The library can encounter malformed objects. Isolate parser panics
        // to this document, never to the worker process.
        let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut output = pdf_extract::PlainTextOutput::new(&mut output_text);
            pdf_extract::output_doc_page(&doc, &mut output, *number)
        }));
        if let Some(error) = output_text.failure {
            return Err(error);
        }
        let mut text = output_text.text;
        let embedded_ok = matches!(parsed, Ok(Ok(())))
            && text.trim().chars().filter(|c| c.is_alphanumeric()).count() >= 3;
        let method = if embedded_ok {
            "embedded_text"
        } else {
            text.clear();
            match rasterized_page_text(data_dir, bytes, index) {
                Ok(value) => {
                    text = value;
                    "ocr"
                }
                Err(error) => {
                    warnings.push(format!("Page {}: {error}", index + 1));
                    "unavailable"
                }
            }
        };
        if text_bytes + text.len() > MAX_TEXT_BYTES {
            warnings.push(
                "Extracted text limit reached; remaining content needs manual review.".into(),
            );
            break;
        }
        text_bytes += text.len();
        pages.push(ExtractedPage {
            page: index + 1,
            text,
            method: method.into(),
        });
    }
    if pages.iter().all(|page| page.text.trim().is_empty()) && !available() {
        return Err(OcrError::ModelsUnavailable(
            "this PDF needs image recognition; install an OCR-enabled runtime with its models"
                .into(),
        ));
    }
    let engine = if pages.iter().any(|page| page.method == "ocr") {
        "pdf-extract+ocrs"
    } else {
        "pdf-extract"
    };
    Ok(finish_document(pages, warnings, engine))
}

/// Refuse oversized parser writes before allocating the complete page. The
/// process supervisor also enforces the deadline when a parser never writes.
struct BoundedText {
    text: String,
    max_bytes: usize,
    started: std::time::Instant,
    failure: Option<OcrError>,
}

impl BoundedText {
    fn new(max_bytes: usize, started: std::time::Instant) -> Self {
        Self {
            text: String::new(),
            max_bytes,
            started,
            failure: None,
        }
    }
}

impl std::fmt::Write for BoundedText {
    fn write_str(&mut self, value: &str) -> std::fmt::Result {
        if self.started.elapsed().as_secs() >= MAX_PROCESSING_SECONDS {
            self.failure = Some(OcrError::Timeout(
                "split this document into smaller files and retry".into(),
            ));
            return Err(std::fmt::Error);
        }
        if value.len() > self.max_bytes.saturating_sub(self.text.len()) {
            self.failure = Some(OcrError::Limit(
                "maximum extracted text is 512 KiB; split this document and retry".into(),
            ));
            return Err(std::fmt::Error);
        }
        self.text.push_str(value);
        Ok(())
    }
}

impl<'a> pdf_extract::ConvertToFmt for &'a mut BoundedText {
    type Writer = &'a mut BoundedText;
    fn convert(self) -> Self::Writer {
        self
    }
}

#[cfg(feature = "ocr")]
fn rasterized_page_text(
    data_dir: Option<&Path>,
    bytes: &[u8],
    index: usize,
) -> Result<String, OcrError> {
    if !available() {
        return Err(OcrError::ModelsUnavailable(
            "page needs image recognition but OCR models are unavailable".into(),
        ));
    }
    let pdf = hayro::hayro_syntax::Pdf::new(bytes.to_vec())
        .map_err(|_| OcrError::Invalid("scanned PDF could not be rendered".into()))?;
    let page = pdf
        .pages()
        .get(index)
        .ok_or_else(|| OcrError::Invalid("PDF page is missing".into()))?;
    let (width, height) = page.render_dimensions();
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return Err(OcrError::Invalid("PDF page dimensions are invalid".into()));
    }
    // 144 dpi for normal pages; cap oversized artwork before allocation.
    // Floating point here is pixel geometry only, never financial values.
    let scale = 2.0_f32.min(4000.0 / width.max(height));
    let cache = hayro::RenderCache::new();
    let pixmap = hayro::render(
        page,
        &cache,
        &Default::default(),
        &Default::default(),
        &hayro::PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: hayro::vello_cpu::color::palette::css::WHITE,
        },
    );
    let (w, h) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
    let rgb: Vec<u8> = pixmap
        .data_as_u8_slice()
        .chunks_exact(4)
        .flat_map(|rgba| rgba[..3].iter().copied())
        .collect();
    infer_rgb(data_dir, &rgb, w, h)
}

#[cfg(not(feature = "ocr"))]
fn rasterized_page_text(
    _data_dir: Option<&Path>,
    _bytes: &[u8],
    _index: usize,
) -> Result<String, OcrError> {
    Err(OcrError::ModelsUnavailable(
        "scanned PDF extraction is disabled in this build".into(),
    ))
}

fn finish_document(
    pages: Vec<ExtractedPage>,
    mut warnings: Vec<String>,
    engine: &str,
) -> DocumentText {
    let text = pages
        .iter()
        .map(|page| page.text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    if text.trim().is_empty() {
        warnings.push(
            "No readable text was found. Check the image quality or enter the details manually."
                .into(),
        );
    }
    DocumentText {
        text,
        pages,
        warnings,
        engine: engine.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_pdf(content: &str) -> Vec<u8> {
        use pdf_extract::{
            content::{Content, Operation},
            dictionary, Object, Stream,
        };
        let mut doc = pdf_extract::Document::with_version("1.5");
        let pages = doc.new_object_id();
        let font = doc.add_object(
            dictionary! {"Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica"},
        );
        let resources = doc.add_object(dictionary! {"Font" => dictionary! {"F1" => font}});
        let contents = Content {
            operations: vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec!["F1".into(), 12.into()]),
                Operation::new("Td", vec![30.into(), 750.into()]),
                Operation::new("Tj", vec![Object::string_literal(content)]),
                Operation::new("ET", vec![]),
            ],
        }
        .encode()
        .unwrap();
        let stream = doc.add_object(Stream::new(dictionary! {}, contents));
        let page =
            doc.add_object(dictionary! {"Type" => "Page", "Parent" => pages, "Contents" => stream});
        doc.objects.insert(pages, dictionary! {"Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1, "Resources" => resources, "MediaBox" => vec![0.into(),0.into(),595.into(),842.into()]}.into());
        let root = doc.add_object(dictionary! {"Type" => "Catalog", "Pages" => pages});
        doc.trailer.set("Root", root);
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        bytes
    }

    #[test]
    fn embedded_pdf_text_has_page_sources_without_ocr() {
        let bytes = text_pdf("Invoice INV-104 Total 1200.00");
        let result = extract_document_bytes(None, "application/pdf", &bytes).unwrap();
        assert!(result.text.contains("INV-104"));
        assert_eq!(result.pages.len(), 1);
        assert_eq!(result.pages[0].page, 1);
        assert_eq!(result.pages[0].method, "embedded_text");
    }

    #[test]
    fn utf8_source_metadata_limits_and_generic_picker_types_are_preserved() {
        let source = b"invoice,total\nINV-1,9007199254740993.1250\n";
        let document = extract_document_bytes(None, "text/csv; charset=utf-8", source).unwrap();
        assert_eq!(document.text.as_bytes(), source);
        assert_eq!(document.pages[0].text.as_bytes(), source);
        assert_eq!(document.pages[0].method, "source_text");
        assert_eq!(document.engine, "utf8-v1");
        assert!(matches!(
            extract_document_bytes(None, "text/plain", &[0xff]),
            Err(OcrError::Invalid(_))
        ));
        assert!(matches!(
            extract_document_bytes(None, "text/plain", &vec![b'a'; MAX_TEXT_BYTES + 1]),
            Err(OcrError::Limit(_))
        ));
        assert_eq!(
            extraction_content_type("application/octet-stream", Some("Receipt.XLSX")),
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        );
        assert_eq!(
            extraction_content_type("application/zip", Some("Invoice.docx")),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        );
        assert_eq!(
            extraction_content_type("application/pdf", Some("wrong.xlsx")),
            "application/pdf"
        );
    }

    #[test]
    fn supported_image_signatures_work_with_generic_stored_mime_types() {
        for bytes in [
            &b"\x89PNG\r\n\x1a\n"[..],
            &b"\xff\xd8\xff"[..],
            &b"RIFF0000WEBP"[..],
            &b"BM"[..],
            &b"II*\0"[..],
            &b"MM\0*"[..],
            &b"GIF87a"[..],
            &b"GIF89a"[..],
        ] {
            assert!(supported_image_signature(bytes));
        }
        assert!(!supported_image_signature(b"ordinary unsupported file"));
        let bytes = include_bytes!("../tests/fixtures/documents/invoice-scan.png");
        #[cfg(not(feature = "ocr"))]
        assert!(matches!(
            extract_document_bytes(None, "application/octet-stream", bytes),
            Err(OcrError::ModelsUnavailable(_))
        ));
        #[cfg(all(feature = "ocr", ledgermind_ocr_models))]
        {
            let document = extract_document_bytes(None, "application/octet-stream", bytes).unwrap();
            assert_eq!(document.pages[0].method, "ocr");
            assert!(document.text.contains("1200"), "{}", document.text);
        }
        #[cfg(all(feature = "ocr", not(ledgermind_ocr_models)))]
        let _ = bytes;
    }

    #[test]
    fn damaged_and_oversized_documents_fail_explicitly() {
        assert!(matches!(
            extract_document_bytes(None, "application/pdf", b"%PDF-corrupt"),
            Err(OcrError::Invalid(_))
        ));
        assert!(matches!(
            extract_document_bytes(None, "application/pdf", &vec![0; MAX_DOCUMENT_BYTES + 1]),
            Err(OcrError::Limit(_))
        ));
        assert!(matches!(
            extract_document_bytes(None, "application/zip", b"bad"),
            Err(OcrError::Unsupported(_))
        ));
    }

    #[cfg(all(feature = "ocr", ledgermind_ocr_models))]
    #[test]
    fn bundled_pdf_renderer_and_ocr_read_a_page_without_a_system_executable() {
        let bytes = text_pdf("INVOICE 104 TOTAL 1200.00");
        let text = rasterized_page_text(None, &bytes, 0).unwrap();
        assert!(text.to_ascii_uppercase().contains("INVOICE"), "{text}");
        assert!(text.contains("1200"), "{text}");
        let scanned = include_bytes!("../tests/fixtures/documents/invoice-scan.pdf");
        let document = extract_document_bytes(None, "application/pdf", scanned).unwrap();
        assert_eq!(document.pages[0].method, "ocr");
        assert!(document.text.contains("1200"), "{}", document.text);
    }

    #[derive(Clone, Default)]
    struct CapturedLog(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for CapturedLog {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn boot_status_log_names_the_process_and_matches_availability() {
        let log = CapturedLog::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        tracing::subscriber::with_default(subscriber, || log_boot_status("core-worker"));
        let line = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
        assert_eq!(line.lines().count(), 1, "{line}");
        assert!(line.contains("process=\"core-worker\""), "{line}");
        if available() {
            assert!(line.contains("INFO") && line.contains("OCR models available"));
        } else {
            assert!(line.contains("WARN") && line.contains("OCR_MODELS_UNAVAILABLE"));
        }
    }

    #[cfg(not(feature = "ocr"))]
    #[test]
    fn image_ocr_has_a_structured_unavailable_result() {
        assert!(!available());
        assert!(matches!(
            extract_document_bytes(None, "image/png", b"fake"),
            Err(OcrError::ModelsUnavailable(_))
        ));
    }
}
