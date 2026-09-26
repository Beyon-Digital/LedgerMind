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
//! PDFs are out of scope for v1 — they return [`OcrError::Unsupported`].

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::Serialize;

use crate::auth::TenantContext;
use crate::db::DbRegistry;
use crate::media::{self, MediaBackend};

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
    /// The stored object isn't an image we can decode (PDFs etc.).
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
        return Ok((det, rec));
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

static ENGINE: OnceLock<Result<ocrs::OcrEngine, OcrError>> = OnceLock::new();

fn engine(data_dir: Option<&Path>) -> Result<&'static ocrs::OcrEngine, OcrError> {
    // The models dir resolved once per process; engine construction is the
    // expensive step (model parse + tensor warm-up) so it is cached.
    let resolved = ENGINE.get_or_init(|| {
        model_paths(data_dir).and_then(|(det, rec)| {
            let detection = rten::Model::load_file(&det)
                .map_err(|e| OcrError::Engine(format!("load {det:?}: {e}")))?;
            let recognition = rten::Model::load_file(&rec)
                .map_err(|e| OcrError::Engine(format!("load {rec:?}: {e}")))?;
            ocrs::OcrEngine::new(ocrs::OcrEngineParams {
                detection_model: Some(detection),
                recognition_model: Some(recognition),
                ..Default::default()
            })
            .map_err(|e| OcrError::Engine(format!("init: {e}")))
        })
    });
    resolved.as_ref().map_err(|e| match e {
        OcrError::ModelsUnavailable(m) => OcrError::ModelsUnavailable(m.clone()),
        OcrError::Storage(m) => OcrError::Storage(m.clone()),
        OcrError::Unsupported(m) => OcrError::Unsupported(m.clone()),
        OcrError::Engine(m) => OcrError::Engine(m.clone()),
        OcrError::Media(m) => OcrError::Engine(m.to_string()),
    })
}

/// Extract text from a media object's bytes.
///
/// `bytes` must decode as a still image (PNG/JPEG/WebP/BMP/TIFF/GIF per the
/// `image` feature set). Returns `{text, confidence}`-ish payload — ocrs
/// yields plain text; layout detail is a follow-up.
pub fn extract_image_text(data_dir: Option<&Path>, bytes: &[u8]) -> Result<String, OcrError> {
    let image = image::load_from_memory(bytes)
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
            if sidecar.checksum_sha256 == object.checksum_sha256 {
                return Ok(Extraction {
                    object,
                    text: sidecar.text,
                    cached: true,
                    engine: "ocrs",
                });
            }
        }
    }

    let (object, bytes) = media::download(registry, ctx, backend, media_id).await?;
    let content_type = object.content_type.to_ascii_lowercase();
    if !(content_type.starts_with("image/")) {
        return Err(OcrError::Unsupported(format!(
            "content_type {content_type:?} is not an image; PDF support is not in this build"
        )));
    }
    // OCR is CPU-bound inference — keep it off the async runtime's cores.
    let text = {
        let data_dir = data_dir.map(|d| d.to_path_buf());
        let bytes = bytes.clone();
        tokio::task::spawn_blocking(move || extract_image_text(data_dir.as_deref(), &bytes))
            .await
            .map_err(|e| OcrError::Engine(format!("inference task: {e}")))??
    };

    let sidecar = Sidecar {
        engine: "ocrs".to_string(),
        media_id: object.id.clone(),
        checksum_sha256: object.checksum_sha256.clone(),
        text: text.clone(),
        extracted_at: crate::render::format_utc_isoformat(chrono::Utc::now()),
    };
    let payload = serde_json::to_vec(&sidecar).unwrap_or_default();
    // Cache write is best-effort: a storage failure must not lose the text.
    let _ = backend
        .put(&cache_key, "application/json", &payload)
        .await;

    Ok(Extraction {
        object,
        text,
        cached: false,
        engine: "ocrs",
    })
}
