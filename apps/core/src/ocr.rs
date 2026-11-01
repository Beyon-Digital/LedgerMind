//! On-device document text extraction — `feature = "ocr"`.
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
//! Text PDFs, DOCX, XLSX and UTF-8 text/CSV/JSON are extracted locally. Scanned
//! PDFs use a bounded Poppler rendering step and the same local OCR engine.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::Serialize;

use crate::auth::TenantContext;
use crate::db::DbRegistry;
use crate::media::{self, MediaBackend};

mod documents;
pub mod suggestions;

/// Operator override for the model directory.
pub const OCR_MODELS_DIR_ENV: &str = "LEDGERMIND_OCR_MODELS_DIR";

const DETECTION_MODEL: &str = "text-detection.rten";
const RECOGNITION_MODEL: &str = "text-recognition.rten";

#[cfg(ledgermind_ocr_models)]
const EMBEDDED_DETECTION: &[u8] = include_bytes!("../models/text-detection.rten");
#[cfg(ledgermind_ocr_models)]
const EMBEDDED_RECOGNITION: &[u8] = include_bytes!("../models/text-recognition.rten");

/// Extraction failures mapped by callers (`api` → envelope, `tools` → Service).
#[derive(Debug)]
pub enum OcrError {
    /// Unsupported, unreadable or scanned document.
    Unsupported(String),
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
    pub engine: &'static str,
}

/// Cached sidecar payload — enough metadata for a reader to trust/expire it.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct Sidecar {
    engine: String,
    media_id: String,
    checksum_sha256: String,
    text: String,
    extracted_at: String,
}

fn sidecar_key(tenant_id: &str, media_id: &str) -> String {
    format!("{tenant_id}/_extracted/{media_id}.json")
}

/// Locate the model pair: env dir first, then the materialized embedded
/// pair under `<data>/ocr-models` (written on first use).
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
            std::fs::create_dir_all(&base)
                .and_then(|_| std::fs::write(&det, EMBEDDED_DETECTION))
                .map_err(|e| OcrError::Storage(format!("materialize {DETECTION_MODEL}: {e}")))?;
        }
        if !rec.is_file() {
            std::fs::create_dir_all(&base)
                .and_then(|_| std::fs::write(&rec, EMBEDDED_RECOGNITION))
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

/// `true` when this build + environment can run inference — the status
/// endpoint reports this without constructing the engine.
pub fn available() -> bool {
    model_paths(None).is_ok()
}

static ENGINE: OnceLock<ocrs::OcrEngine> = OnceLock::new();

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
pub fn extract_image_text(data_dir: Option<&Path>, bytes: &[u8]) -> Result<String, OcrError> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| OcrError::Unsupported(format!("not a decodable image: {e}")))?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(100 * 1024 * 1024);
    reader.limits(limits);
    let image = reader
        .decode()
        .map_err(|e| OcrError::Unsupported(format!("not a decodable image: {e}")))?;
    let rgb = image.into_rgb8();
    let (w, h) = rgb.dimensions();
    if w == 0 || h == 0 {
        return Err(OcrError::Unsupported("image has no pixels".to_string()));
    }
    let engine = engine(data_dir)?;
    let source = ocrs::ImageSource::from_bytes(rgb.as_raw(), (w, h))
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
    let object = media::get_object(registry, ctx, media_id).await?;

    // Sidecar read: same tenant-scoped key namespace as the media bytes.
    let cache_key = sidecar_key(&ctx.tenant_id, &object.id);
    if let Ok(Some(cached)) = backend.get(&cache_key, 16 * 1024 * 1024).await {
        if let Ok(sidecar) = serde_json::from_slice::<Sidecar>(&cached) {
            if sidecar.checksum_sha256 == object.checksum_sha256
                && matches!(
                    sidecar.engine.as_str(),
                    "ocrs"
                        | "pdf-extract-0.12.1"
                        | "pdf-text-ocr-v2"
                        | "xlsx-lexical-v1"
                        | "docx-text-v1"
                        | "utf8-v1"
                )
            {
                return Ok(Extraction {
                    object,
                    text: sidecar.text,
                    cached: true,
                    engine: match sidecar.engine.as_str() {
                        "pdf-extract-0.12.1" => "pdf-extract-0.12.1",
                        "pdf-text-ocr-v2" => "pdf-text-ocr-v2",
                        "xlsx-lexical-v1" => "xlsx-lexical-v1",
                        "docx-text-v1" => "docx-text-v1",
                        "utf8-v1" => "utf8-v1",
                        _ => "ocrs",
                    },
                });
            }
        }
    }

    let (object, bytes) = media::download(registry, ctx, backend, media_id).await?;
    let content_type = object.content_type.to_ascii_lowercase();
    let filename = object
        .original_filename
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let engine_name = if content_type == "application/pdf" || filename.ends_with(".pdf") {
        "pdf-text-ocr-v2"
    } else if content_type == "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        || filename.ends_with(".xlsx")
    {
        "xlsx-lexical-v1"
    } else if content_type
        == "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        || filename.ends_with(".docx")
    {
        "docx-text-v1"
    } else if content_type.starts_with("text/")
        || matches!(
            content_type.as_str(),
            "application/json" | "application/csv"
        )
    {
        "utf8-v1"
    } else if content_type.starts_with("image/") {
        "ocrs"
    } else {
        return Err(OcrError::Unsupported("Choose a PDF, DOCX, XLSX, JPEG, PNG, CSV, JSON or UTF-8 text document. Keep other formats in the vault for manual review.".into()));
    };
    if bytes.len() > 10 * 1024 * 1024 {
        return Err(OcrError::Unsupported("Automatic extraction supports documents up to 10 MB. Split the document or review it manually.".into()));
    }
    let text = {
        let data_dir = data_dir.map(|d| d.to_path_buf());
        let bytes = bytes.clone();
        tokio::task::spawn_blocking(move || {
            let result = match engine_name {
                "pdf-text-ocr-v2" => documents::pdf_text(data_dir.as_deref(), &bytes),
                "xlsx-lexical-v1" => documents::xlsx_text(&bytes),
                "docx-text-v1" => documents::docx_text(&bytes),
                "utf8-v1" => String::from_utf8(bytes).map_err(|_| {
                    OcrError::Unsupported("Save this document as UTF-8 text and try again.".into())
                }),
                _ => extract_image_text(data_dir.as_deref(), &bytes),
            }?;
            if result.len() > 1024 * 1024 {
                return Err(OcrError::Unsupported(
                    "Extracted text is too large. Split the document and try again.".into(),
                ));
            }
            Ok(result)
        })
        .await
        .map_err(|_| OcrError::Engine("document extraction task failed".into()))??
    };

    let sidecar = Sidecar {
        engine: engine_name.to_string(),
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
        engine: engine_name,
    })
}
