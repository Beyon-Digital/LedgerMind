//! Supervise untrusted document parsing in a disposable copy of this binary:
//! PDFs, images and Office files, and the exports a client import is read from.
//!
//! Only document bytes and a small, bounded header cross stdin. The child has
//! no database/provider credentials, does not receive an input path, and must
//! finish within the wall deadline. Input/output limits and process isolation
//! are not an OS-enforced memory limit: deployments should also apply their
//! platform's process/container memory controls.

use std::{
    io::{self, BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use crate::finance::client_import::{table, work, Read as ImportRead, Role};
use crate::ocr::{self, DocumentText, OcrError};

const WORKER_ARGUMENT: &str = "--document-extraction-worker";
const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_CONTENT_TYPE_BYTES: usize = 256;
const MAX_OUTPUT_BYTES: usize = 8 * 1024 * 1024;
/// An import of the most rows a file may have, as JSON.
const MAX_IMPORT_BYTES: usize = 64 * 1024 * 1024;
const PROCESSING_DEADLINE: Duration = Duration::from_secs(100);
// Retain the permit in the supervisor, even if the requesting task is dropped.
// This bounds active parser processes in both media routes and durable jobs.
static PROCESS_SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RequestHeader {
    parser_version: String,
    content_type: String,
    data_dir: Option<PathBuf>,
    byte_len: usize,
    /// Set when the bytes are an export to import, not a document to extract.
    #[serde(default)]
    import: Option<ImportRequest>,
}

/// How an export is to be read.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportRequest {
    role: String,
    settings: table::Settings,
}

/// What [`work::understand`] answered.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ImportResponse {
    Read {
        layout: table::Layout,
        read: ImportRead,
    },
    Refused(String),
}

#[derive(Serialize)]
#[serde(untagged)]
enum Reply {
    Document(WorkerResponse),
    Import(ImportResponse),
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum WorkerResponse {
    Ok { document: DocumentText },
    Error { kind: ErrorKind, message: String },
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ErrorKind {
    Unsupported,
    Invalid,
    Limit,
    Encrypted,
    ModelsUnavailable,
    Timeout,
    Engine,
}

fn timeout_error() -> OcrError {
    OcrError::Timeout(
        "Document processing exceeded 100 seconds; split the file or try a clearer copy.".into(),
    )
}

fn busy_error() -> OcrError {
    OcrError::Busy("Document processing is at capacity; try again shortly.".into())
}

fn process_error() -> OcrError {
    OcrError::Engine("The isolated document processor could not complete; retry extraction.".into())
}

/// Run the hidden parser mode before service configuration, logging or DB boot.
/// `None` means this is a normal service invocation. No shell is involved.
pub fn maybe_run_worker() -> Option<i32> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if !args.iter().any(|arg| arg == WORKER_ARGUMENT) {
        return None;
    }
    if args.len() != 1 {
        return Some(2);
    }
    let stdin = io::stdin();
    let stdout = io::stdout();
    Some(match worker_io(stdin.lock(), stdout.lock()) {
        Ok(()) => 0,
        Err(_) => 2,
    })
}

/// Production entrypoint: execute the already-running, trusted service binary.
pub async fn extract_document(
    data_dir: Option<PathBuf>,
    content_type: String,
    bytes: Vec<u8>,
) -> Result<DocumentText, OcrError> {
    let host = std::env::current_exe().map_err(|_| process_error())?;
    extract_document_with_host(data_dir, content_type, bytes, host).await
}

/// Explicit executable seam for integration tests and embedders. The caller
/// must supply a trusted application binary implementing `maybe_run_worker`;
/// this path must never come from an API, document, request header or env var.
pub async fn extract_document_with_host(
    data_dir: Option<PathBuf>,
    content_type: String,
    bytes: Vec<u8>,
    trusted_host: PathBuf,
) -> Result<DocumentText, OcrError> {
    run_extraction(data_dir, content_type, bytes, trusted_host, true).await
}

/// Is an extraction slot free right now? A hint for callers that must not
/// queue; the claim itself is made by [`extract_document_nowait`].
pub fn has_free_slot() -> bool {
    PROCESS_SLOTS.available_permits() > 0
}

/// Like [`extract_document`], but never waits for a free slot: with both slots
/// busy it answers `Busy` at once. For callers (a chat turn) that must not queue
/// behind the media routes and durable jobs, which keep the waiting path.
pub async fn extract_document_nowait(
    data_dir: Option<PathBuf>,
    content_type: String,
    bytes: Vec<u8>,
) -> Result<DocumentText, OcrError> {
    let host = std::env::current_exe().map_err(|_| process_error())?;
    run_extraction(data_dir, content_type, bytes, host, false).await
}

/// An export's layout and rows, or why it cannot be read, in words.
pub type Understood = Result<(table::Layout, ImportRead), String>;

/// Read an export of another product in the isolated process. The outer error is
/// the process's own: busy, out of time, over a limit, or stopped. `trusted_host`
/// is as in [`extract_document_with_host`]; `None` is this program.
pub async fn read_import(
    role: Role,
    settings: table::Settings,
    bytes: Vec<u8>,
    trusted_host: Option<PathBuf>,
) -> Result<Understood, OcrError> {
    let host = match trusted_host {
        Some(host) => host,
        None => std::env::current_exe().map_err(|_| process_error())?,
    };
    let header = RequestHeader {
        parser_version: ocr::PARSER_VERSION.into(),
        content_type: "application/octet-stream".into(),
        data_dir: None,
        byte_len: bytes.len(),
        import: Some(ImportRequest {
            role: role.as_str().into(),
            settings,
        }),
    };
    let reply = run(header, bytes, host, true, MAX_IMPORT_BYTES).await?;
    match serde_json::from_slice(&reply).map_err(|_| process_error())? {
        ImportResponse::Read { layout, read } => Ok(Ok((layout, read))),
        ImportResponse::Refused(why) if why.len() <= 2048 => Ok(Err(why)),
        ImportResponse::Refused(_) => Err(process_error()),
    }
}

async fn run_extraction(
    data_dir: Option<PathBuf>,
    content_type: String,
    bytes: Vec<u8>,
    trusted_host: PathBuf,
    wait_for_slot: bool,
) -> Result<DocumentText, OcrError> {
    let header = RequestHeader {
        parser_version: ocr::PARSER_VERSION.into(),
        content_type,
        data_dir,
        byte_len: bytes.len(),
        import: None,
    };
    let reply = run(header, bytes, trusted_host, wait_for_slot, MAX_OUTPUT_BYTES).await?;
    decode_response(&reply)
}

/// Send one request to a new process and give back what it wrote.
async fn run(
    header: RequestHeader,
    bytes: Vec<u8>,
    trusted_host: PathBuf,
    wait_for_slot: bool,
    max_output: usize,
) -> Result<Vec<u8>, OcrError> {
    let deadline = Instant::now() + PROCESSING_DEADLINE;
    let encoded_header = encode_header(&header)?;
    if !trusted_host.is_absolute() || !trusted_host.is_file() {
        return Err(process_error());
    }
    let permit = if wait_for_slot {
        acquire_slot(deadline).await?
    } else {
        PROCESS_SLOTS.try_acquire().map_err(|_| busy_error())?
    };
    if Instant::now() >= deadline {
        return Err(busy_error());
    }
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        supervise(
            worker_command(trusted_host)?,
            encoded_header,
            bytes,
            deadline,
            max_output,
        )
    })
    .await
    .map_err(|_| process_error())?
}

async fn acquire_slot(
    deadline: Instant,
) -> Result<tokio::sync::SemaphorePermit<'static>, OcrError> {
    tokio::time::timeout_at(
        tokio::time::Instant::from_std(deadline),
        PROCESS_SLOTS.acquire(),
    )
    .await
    .map_err(|_| busy_error())?
    .map_err(|_| process_error())
}

fn validate_header(header: &RequestHeader) -> Result<(), OcrError> {
    // A running service can outlive an on-disk binary replacement. Never
    // label extraction from a newer child with the old parent's parser ID.
    if header.parser_version != ocr::PARSER_VERSION {
        return Err(process_error());
    }
    if header.byte_len > ocr::MAX_DOCUMENT_BYTES {
        return Err(OcrError::Limit("maximum document size is 25 MiB".into()));
    }
    if header.content_type.is_empty() || header.content_type.len() > MAX_CONTENT_TYPE_BYTES {
        return Err(OcrError::Unsupported(
            "document content type is invalid".into(),
        ));
    }
    Ok(())
}

fn encode_header(header: &RequestHeader) -> Result<Vec<u8>, OcrError> {
    validate_header(header)?;
    let mut encoded = serde_json::to_vec(header).map_err(|_| process_error())?;
    encoded.push(b'\n');
    if encoded.len() > MAX_HEADER_BYTES {
        return Err(process_error());
    }
    Ok(encoded)
}

fn worker_command(trusted_host: PathBuf) -> Result<Command, OcrError> {
    let mut command = Command::new(&trusted_host);
    command.arg(WORKER_ARGUMENT).env_clear();
    // This operator-owned path is the only extraction setting required by the
    // OCR engine. Do not forward JWT, storage, catalog, LM or tenant settings.
    if let Some(directory) = std::env::var_os(ocr::OCR_MODELS_DIR_ENV) {
        command.env(ocr::OCR_MODELS_DIR_ENV, directory);
    }
    command.env("RAYON_NUM_THREADS", "2");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Rebuild the DLL search path from the exact trusted executable and
        // system directories. Never forward the service's inherited PATH.
        let system_root = std::env::var_os("SystemRoot").map(PathBuf::from);
        let paths = windows_loader_paths(&trusted_host, system_root.as_deref());
        let path = std::env::join_paths(paths).map_err(|_| process_error())?;
        command.env("PATH", path);
        if let Some(root) = system_root.filter(|root| root.is_absolute() && root.is_dir()) {
            command.env("SystemRoot", root);
        }
        // Suppress a flashing console for desktop use.
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    Ok(command)
}

/// The installed Tauri sidecar can live directly beside its runtime DLLs, or
/// under a `binaries` resource directory with the DLLs one directory above.
/// This helper has no environment input and never includes CWD/PATH entries.
#[cfg(any(windows, test))]
fn windows_loader_paths(
    trusted_host: &std::path::Path,
    system_root: Option<&std::path::Path>,
) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let mut add = |candidate: &std::path::Path| {
        if candidate.is_absolute()
            && candidate.is_dir()
            && !paths.iter().any(|path| path == candidate)
        {
            paths.push(candidate.to_path_buf());
        }
    };
    if trusted_host.is_absolute() {
        if let Some(directory) = trusted_host.parent().filter(|directory| directory.is_dir()) {
            add(directory);
            if directory
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.eq_ignore_ascii_case("binaries"))
            {
                if let Some(resources) = directory.parent() {
                    add(resources);
                }
            }
        }
    }
    if let Some(root) = system_root.filter(|root| root.is_absolute() && root.is_dir()) {
        add(&root.join("System32"));
        add(root);
    }
    paths
}

/// Every exit path, including unwind, kills and reaps the child before the
/// supervisor releases its concurrency slot. `try_wait` also reaps successes.
struct ReapedChild(Child);

impl Drop for ReapedChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn supervise(
    mut command: Command,
    encoded_header: Vec<u8>,
    bytes: Vec<u8>,
    deadline: Instant,
    max_output: usize,
) -> Result<Vec<u8>, OcrError> {
    if Instant::now() >= deadline {
        return Err(busy_error());
    }
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = ReapedChild(command.spawn().map_err(|_| process_error())?);
    let stdin = child.0.stdin.take().ok_or_else(process_error)?;
    let stdout = child.0.stdout.take().ok_or_else(process_error)?;
    let (output_tx, output_rx) = mpsc::sync_channel(1);
    let reader = std::thread::Builder::new()
        .name("document-output".into())
        .spawn(move || {
            let mut output = Vec::new();
            let result = stdout
                .take((max_output + 1) as u64)
                .read_to_end(&mut output)
                .map(|_| output);
            let _ = output_tx.send(result);
        })
        .map_err(|_| process_error())?;
    let (input_tx, input_rx) = mpsc::sync_channel(1);
    let writer = match std::thread::Builder::new()
        .name("document-input".into())
        .spawn(move || {
            let mut stdin = stdin;
            let result = stdin
                .write_all(&encoded_header)
                .and_then(|_| stdin.write_all(&bytes))
                .and_then(|_| stdin.flush());
            // Closing stdin is part of the protocol: trailing bytes are an
            // invalid request and the worker waits for EOF before parsing.
            drop(stdin);
            let _ = input_tx.send(result);
        }) {
        Ok(writer) => writer,
        Err(_) => {
            drop(child);
            let _ = reader.join();
            return Err(process_error());
        }
    };

    let result = (|| {
        let mut output = None;
        let mut input_done = false;
        let mut exit = None;
        loop {
            if Instant::now() >= deadline {
                return Err(timeout_error());
            }
            match output_rx.try_recv() {
                Ok(Ok(bytes)) if bytes.len() > max_output => {
                    return Err(OcrError::Limit(
                        "document processor output exceeded its limit".into(),
                    ));
                }
                Ok(Ok(bytes)) => output = Some(bytes),
                Ok(Err(_)) => return Err(process_error()),
                Err(mpsc::TryRecvError::Disconnected) if output.is_none() => {
                    return Err(process_error());
                }
                Err(_) => {}
            }
            match input_rx.try_recv() {
                Ok(Ok(())) => input_done = true,
                Ok(Err(_)) => return Err(process_error()),
                Err(mpsc::TryRecvError::Disconnected) if !input_done => {
                    return Err(process_error());
                }
                Err(_) => {}
            }
            if exit.is_none() {
                exit = child.0.try_wait().map_err(|_| process_error())?;
            }
            if let Some(status) = exit {
                if !status.success() {
                    return Err(process_error());
                }
                if input_done {
                    if let Some(bytes) = output.take() {
                        return Ok(bytes);
                    }
                }
            }
            std::thread::sleep(
                Duration::from_millis(10).min(deadline.saturating_duration_since(Instant::now())),
            );
        }
    })();
    // Killing the child closes the pipe endpoints, so writer/reader threads
    // also finish when parsing hangs or exits before consuming its input.
    drop(child);
    let _ = writer.join();
    let _ = reader.join();
    result
}

fn decode_response(bytes: &[u8]) -> Result<DocumentText, OcrError> {
    let response: WorkerResponse = serde_json::from_slice(bytes).map_err(|_| process_error())?;
    match response {
        WorkerResponse::Ok { document } => {
            if document.pages.len() > ocr::MAX_DOCUMENT_PAGES
                || document.text.len() > ocr::MAX_TEXT_BYTES + ocr::MAX_DOCUMENT_PAGES * 2
                || document
                    .pages
                    .iter()
                    .map(|page| page.text.len())
                    .sum::<usize>()
                    > ocr::MAX_TEXT_BYTES
                || document.warnings.len() > ocr::MAX_DOCUMENT_PAGES + 4
                || document.warnings.iter().any(|warning| warning.len() > 2048)
                || document.engine.len() > 128
            {
                return Err(OcrError::Limit(
                    "document processor output exceeded its limit".into(),
                ));
            }
            Ok(document)
        }
        WorkerResponse::Error { kind, message } => {
            if message.len() > 2048 {
                return Err(process_error());
            }
            Err(match kind {
                ErrorKind::Unsupported => OcrError::Unsupported(message),
                ErrorKind::Invalid => OcrError::Invalid(message),
                ErrorKind::Limit => OcrError::Limit(message),
                ErrorKind::Encrypted => OcrError::Encrypted,
                ErrorKind::ModelsUnavailable => OcrError::ModelsUnavailable(message),
                ErrorKind::Timeout => OcrError::Timeout(message),
                ErrorKind::Engine => process_error(),
            })
        }
    }
}

fn worker_io(input: impl Read, output: impl Write) -> io::Result<()> {
    let response = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut input = BufReader::new(input);
        let mut header = Vec::new();
        (&mut input)
            .take((MAX_HEADER_BYTES + 1) as u64)
            .read_until(b'\n', &mut header)
            .map_err(|_| process_error())?;
        if header.len() > MAX_HEADER_BYTES || header.last() != Some(&b'\n') {
            return Err(process_error());
        }
        let header: RequestHeader = serde_json::from_slice(&header).map_err(|_| process_error())?;
        validate_header(&header)?;
        let mut bytes = vec![0; header.byte_len];
        input.read_exact(&mut bytes).map_err(|_| process_error())?;
        let mut extra = [0];
        if input.read(&mut extra).map_err(|_| process_error())? != 0 {
            return Err(process_error());
        }
        if let Some(import) = header.import {
            let role = Role::parse(&import.role).ok_or_else(process_error)?;
            return Ok(Reply::Import(
                match work::understand(&bytes, role, &import.settings) {
                    Ok((layout, read)) => ImportResponse::Read { layout, read },
                    Err(why) => ImportResponse::Refused(why),
                },
            ));
        }
        ocr::extract_document_bytes(header.data_dir.as_deref(), &header.content_type, &bytes)
            .map(|document| Reply::Document(WorkerResponse::Ok { document }))
    })) {
        Ok(Ok(reply)) => reply,
        Ok(Err(error)) => Reply::Document(error_response(error)),
        Err(_) => Reply::Document(error_response(process_error())),
    };
    let mut output = BoundedWriter {
        output,
        remaining: match &response {
            Reply::Document(_) => MAX_OUTPUT_BYTES,
            Reply::Import(_) => MAX_IMPORT_BYTES,
        },
    };
    serde_json::to_writer(&mut output, &response).map_err(io::Error::other)?;
    output.flush()
}

fn error_response(error: OcrError) -> WorkerResponse {
    // Limit/deadline details are static messages owned by our byte parser,
    // never a third-party error. Preserve those specific remediation steps.
    // Library errors, model paths and document contents are never forwarded.
    let (kind, message) = match error {
        OcrError::Limit(message) if message.len() <= 2048 => {
            return WorkerResponse::Error { kind: ErrorKind::Limit, message };
        }
        OcrError::Timeout(message) if message.len() <= 2048 => {
            return WorkerResponse::Error { kind: ErrorKind::Timeout, message };
        }
        OcrError::Unsupported(_) => (ErrorKind::Unsupported, "Upload a PDF, supported image, UTF-8 text, DOCX or XLSX (Office files need an OCR-enabled runtime)."),
        OcrError::Invalid(_) => (ErrorKind::Invalid, "The document is damaged or unreadable."),
        OcrError::Limit(_) => (ErrorKind::Limit, "The document exceeded a processing limit; split it into smaller files."),
        OcrError::Encrypted => (ErrorKind::Encrypted, "This PDF is password protected; upload an unlocked copy."),
        OcrError::ModelsUnavailable(_) => (ErrorKind::ModelsUnavailable, "Image recognition models are unavailable; install an OCR-enabled runtime with its models."),
        OcrError::Timeout(_) => (ErrorKind::Timeout, "Document processing exceeded its time limit."),
        _ => (ErrorKind::Engine, "The isolated document processor could not complete; retry extraction."),
    };
    WorkerResponse::Error {
        kind,
        message: message.into(),
    }
}

struct BoundedWriter<W> {
    output: W,
    remaining: usize,
}

impl<W: Write> Write for BoundedWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.remaining {
            return Err(io::Error::other("document output limit"));
        }
        let written = self.output.write(bytes)?;
        self.remaining -= written;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn capacity_wait_expires_as_retryable_busy_without_starting_a_parser() {
        let held = PROCESS_SLOTS.acquire_many(2).await.unwrap();
        assert!(matches!(
            acquire_slot(Instant::now() + Duration::from_millis(30)).await,
            Err(OcrError::Busy(_))
        ));
        // The no-wait path (a chat turn) answers Busy at once and never queues.
        assert!(!has_free_slot());
        let started = Instant::now();
        let busy = extract_document_nowait(None, "text/plain".into(), b"hello".to_vec()).await;
        assert!(matches!(busy, Err(OcrError::Busy(_))), "{busy:?}");
        assert!(started.elapsed() < Duration::from_millis(500));
        drop(held);
        assert!(has_free_slot());
        assert!(acquire_slot(Instant::now() + Duration::from_secs(1))
            .await
            .is_ok());
    }

    #[test]
    fn exhausted_blocking_pool_budget_is_busy_before_any_child_starts() {
        assert!(matches!(
            supervise(
                Command::new("must-not-start"),
                vec![],
                vec![],
                Instant::now(),
                MAX_OUTPUT_BYTES,
            ),
            Err(OcrError::Busy(_))
        ));
    }

    #[test]
    fn worker_protocol_classifies_corrupt_pdf_without_raw_parser_details() {
        let bytes = b"%PDF-corrupt-sensitive-document-value";
        let header = encode_header(&RequestHeader {
            parser_version: ocr::PARSER_VERSION.into(),
            content_type: "application/pdf".into(),
            data_dir: None,
            byte_len: bytes.len(),
            import: None,
        })
        .unwrap();
        let mut request = header;
        request.extend_from_slice(bytes);
        let mut output = Vec::new();
        worker_io(request.as_slice(), &mut output).unwrap();
        assert!(matches!(
            decode_response(&output),
            Err(OcrError::Invalid(_))
        ));
        assert!(!String::from_utf8_lossy(&output).contains("sensitive-document-value"));
    }

    #[test]
    fn worker_protocol_reads_an_export_or_says_why_not() {
        let ask = |bytes: &[u8]| -> ImportResponse {
            let mut request = encode_header(&RequestHeader {
                parser_version: ocr::PARSER_VERSION.into(),
                content_type: "application/octet-stream".into(),
                data_dir: None,
                byte_len: bytes.len(),
                import: Some(ImportRequest {
                    role: Role::TrialBalance.as_str().into(),
                    settings: table::Settings::default(),
                }),
            })
            .unwrap();
            request.extend_from_slice(bytes);
            let mut output = Vec::new();
            worker_io(request.as_slice(), &mut output).unwrap();
            serde_json::from_slice(&output).unwrap()
        };
        let csv = b"Account,Debit,Credit\nCash,12.50,\nCapital,,12.50\n";
        let expected = work::understand(csv, Role::TrialBalance, &table::Settings::default());
        match ask(csv) {
            ImportResponse::Read { layout, read } => assert_eq!(Ok((layout, read)), expected),
            ImportResponse::Refused(why) => panic!("{why}"),
        }
        assert!(matches!(ask(b"\n\n"), ImportResponse::Refused(why) if why.contains("empty")));
    }

    #[test]
    fn worker_protocol_round_trips_exact_utf8_source_and_rejects_oversized_text() {
        let source = "Invoice INV-1\nTaxable 9007199254740993.1250\n";
        let mut request = encode_header(&RequestHeader {
            parser_version: ocr::PARSER_VERSION.into(),
            content_type: "text/plain; charset=utf-8".into(),
            data_dir: None,
            byte_len: source.len(),
            import: None,
        })
        .unwrap();
        request.extend_from_slice(source.as_bytes());
        let mut output = Vec::new();
        worker_io(request.as_slice(), &mut output).unwrap();
        let document = decode_response(&output).unwrap();
        assert_eq!(document.text, source);
        assert_eq!(document.pages[0].text, source);
        assert_eq!(document.engine, "utf8-v1");
        let oversized = vec![b'a'; ocr::MAX_TEXT_BYTES + 1];
        let mut request = encode_header(&RequestHeader {
            parser_version: ocr::PARSER_VERSION.into(),
            content_type: "text/csv".into(),
            data_dir: None,
            byte_len: oversized.len(),
            import: None,
        })
        .unwrap();
        request.extend_from_slice(&oversized);
        output.clear();
        worker_io(request.as_slice(), &mut output).unwrap();
        assert!(matches!(decode_response(&output), Err(OcrError::Limit(_))));
    }

    #[test]
    fn worker_protocol_rejects_oversized_headers_and_payloads() {
        let mut output = Vec::new();
        worker_io(vec![b'a'; MAX_HEADER_BYTES + 1].as_slice(), &mut output).unwrap();
        assert!(decode_response(&output).is_err());
        let payload = serde_json::to_vec(&RequestHeader {
            parser_version: ocr::PARSER_VERSION.into(),
            content_type: "application/pdf".into(),
            data_dir: None,
            byte_len: ocr::MAX_DOCUMENT_BYTES + 1,
            import: None,
        })
        .unwrap();
        let mut request = payload;
        request.push(b'\n');
        output.clear();
        worker_io(request.as_slice(), &mut output).unwrap();
        assert!(
            matches!(decode_response(&output), Err(OcrError::Limit(message)) if message.contains("25 MiB"))
        );
    }

    #[test]
    fn worker_protocol_requires_exact_payload_length() {
        for bytes in [&b"%PDF"[..], &b"%PDF-with-trailing-bytes"[..]] {
            let mut request = encode_header(&RequestHeader {
                parser_version: ocr::PARSER_VERSION.into(),
                content_type: "application/pdf".into(),
                data_dir: None,
                byte_len: 5,
                import: None,
            })
            .unwrap();
            request.extend_from_slice(bytes);
            let mut output = Vec::new();
            worker_io(request.as_slice(), &mut output).unwrap();
            assert!(matches!(decode_response(&output), Err(OcrError::Engine(_))));
        }
    }

    #[test]
    fn process_does_not_inherit_service_environment() {
        let command = worker_command(PathBuf::from("trusted-host")).unwrap();
        let allowed = [
            ocr::OCR_MODELS_DIR_ENV,
            "RAYON_NUM_THREADS",
            "SystemRoot",
            "PATH",
        ];
        for (name, _) in command.get_envs() {
            assert!(allowed.iter().any(|allowed| name == *allowed));
        }
        assert_eq!(command.get_args().collect::<Vec<_>>(), [WORKER_ARGUMENT]);
    }

    struct LoaderFixture(PathBuf);

    impl LoaderFixture {
        fn new() -> Self {
            let root =
                std::env::temp_dir().join(format!("document-loader-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&root).unwrap();
            Self(root)
        }
    }

    impl Drop for LoaderFixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn windows_loader_uses_only_trusted_application_and_system_roots() {
        let fixture = LoaderFixture::new();
        let app = fixture.0.join("application with spaces");
        let resources = app.join("resources");
        let binaries = resources.join("binaries");
        let system_root = fixture.0.join("Windows");
        let system32 = system_root.join("System32");
        std::fs::create_dir_all(&binaries).unwrap();
        std::fs::create_dir_all(&system32).unwrap();
        assert_eq!(
            windows_loader_paths(&app.join("ledgermind-local.exe"), Some(&system_root)),
            vec![app.clone(), system32.clone(), system_root.clone()]
        );
        assert_eq!(
            windows_loader_paths(&binaries.join("ledgermind-local.exe"), Some(&system_root)),
            vec![binaries, resources.clone(), system32, system_root]
        );
        // An ordinary subdirectory does not authorize its parent as a DLL root.
        let tools = resources.join("tools");
        std::fs::create_dir(&tools).unwrap();
        assert_eq!(
            windows_loader_paths(&tools.join("core.exe"), None),
            vec![tools]
        );
    }

    #[test]
    fn windows_loader_rejects_relative_missing_and_file_candidates() {
        let fixture = LoaderFixture::new();
        let missing = fixture.0.join("missing");
        let file = fixture.0.join("file");
        std::fs::write(&file, b"not a directory").unwrap();
        assert!(windows_loader_paths(
            std::path::Path::new("binaries/core.exe"),
            Some(std::path::Path::new("Windows"))
        )
        .is_empty());
        assert!(windows_loader_paths(&missing.join("core.exe"), Some(&missing)).is_empty());
        assert!(windows_loader_paths(&file.join("core.exe"), Some(&file)).is_empty());
        assert!(windows_loader_paths(&fixture.0.join("binaries/core.exe"), None).is_empty());
        // SystemRoot itself is usable when its optional System32 is absent.
        assert_eq!(
            windows_loader_paths(std::path::Path::new("relative/core.exe"), Some(&fixture.0)),
            vec![fixture.0.clone()]
        );
    }

    // This test is a subprocess fixture only when explicitly selected by the
    // deadline tests. In an ordinary test run it returns immediately.
    #[test]
    fn supervisor_fixture() {
        match std::env::var("DOCUMENT_SUPERVISOR_TEST_FIXTURE").as_deref() {
            Ok("hang") => std::thread::sleep(Duration::from_secs(60)),
            Ok("flood") => {
                let bytes = [b'a'; 64 * 1024];
                for _ in 0..MAX_OUTPUT_BYTES / bytes.len() + 2 {
                    if io::stdout().write_all(&bytes).is_err() {
                        return;
                    }
                }
                std::thread::sleep(Duration::from_secs(60));
            }
            _ => {}
        }
    }

    fn fixture_command(mode: &str) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "document_process::tests::supervisor_fixture",
                "--nocapture",
            ])
            .env_clear()
            .env("DOCUMENT_SUPERVISOR_TEST_FIXTURE", mode);
        command
    }

    #[test]
    fn supervisor_kills_hung_parser_even_while_stdin_is_blocked() {
        let started = Instant::now();
        let result = supervise(
            fixture_command("hang"),
            vec![b'a'; 1024],
            vec![0; 2 * 1024 * 1024],
            Instant::now() + Duration::from_millis(300),
            MAX_OUTPUT_BYTES,
        );
        assert!(matches!(result, Err(OcrError::Timeout(_))));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn supervisor_kills_worker_when_output_exceeds_bound() {
        let started = Instant::now();
        let result = supervise(
            fixture_command("flood"),
            vec![],
            vec![],
            Instant::now() + Duration::from_secs(10),
            MAX_OUTPUT_BYTES,
        );
        assert!(matches!(result, Err(OcrError::Limit(_))));
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}
