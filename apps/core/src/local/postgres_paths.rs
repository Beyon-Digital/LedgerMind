//! PostgreSQL tools use shell commands internally on Windows. Rust's
//! canonical `\\?\` paths become unsupported `//?/` paths inside initdb;
//! keep the resolved drive/UNC location in the conventional spelling.

use std::path::PathBuf;

pub(crate) fn canonical_data_dir(path: PathBuf) -> PathBuf {
    let resolved = path.canonicalize().unwrap_or(path);
    if cfg!(windows) {
        if let Some(path) = resolved.to_str().and_then(windows_tool_path) {
            return PathBuf::from(path);
        }
    }
    resolved
}

fn windows_tool_path(path: &str) -> Option<String> {
    if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
        return Some(format!(r"\\{unc}"));
    }
    let drive = path.strip_prefix(r"\\?\")?;
    let bytes = drive.as_bytes();
    if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\' {
        return Some(drive.to_owned());
    }
    // Other device namespaces cannot safely be expressed as a DOS/UNC path.
    None
}

#[cfg(test)]
mod tests {
    use super::{canonical_data_dir, windows_tool_path};
    use std::path::PathBuf;

    #[test]
    fn canonical_drive_path_stays_usable_by_postgres_subprocesses() {
        assert_eq!(
            windows_tool_path(r"\\?\C:\Users\runneradmin\AppData\Local\Temp\LedgerMind smoke\pg"),
            Some(r"C:\Users\runneradmin\AppData\Local\Temp\LedgerMind smoke\pg".into())
        );
    }

    #[test]
    fn canonical_unc_path_preserves_its_share_and_unicode() {
        assert_eq!(
            windows_tool_path(r"\\?\UNC\server\finance share\पुस्तकें"),
            Some(r"\\server\finance share\पुस्तकें".into())
        );
    }

    #[test]
    fn ordinary_paths_and_device_namespaces_are_not_reinterpreted() {
        for path in [
            r"C:\Users\local",
            r"\\server\share",
            "/tmp/books",
            r"\\?\Volume{device}\books",
        ] {
            assert_eq!(windows_tool_path(path), None, "{path}");
        }
    }

    #[test]
    fn absent_data_directory_is_preserved_for_bootstrap_to_create() {
        let path = PathBuf::from("not-created-ledgermind-data-directory");
        assert_eq!(canonical_data_dir(path.clone()), path);
    }

    #[test]
    fn existing_data_directory_is_resolved_before_ownership_checks() {
        assert!(canonical_data_dir(PathBuf::from(".")).is_absolute());
    }
}
