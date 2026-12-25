//! Resolve only sidecars staged inside the application directories.
//!
//! Tauri requires a target suffix in `externalBin` INPUTS, but removes that
//! suffix when it copies the binary into a built application/installer.

use std::path::PathBuf;

/// Expose app-local Windows DLLs to the extracted PostgreSQL children without
/// changing the shell's environment or allowing release executable PATH lookup.
#[cfg(any(windows, test))]
pub fn runtime_search_path(
    roots: &[PathBuf],
    inherited: Option<&std::ffi::OsStr>,
) -> Result<std::ffi::OsString, std::env::JoinPathsError> {
    let mut paths = Vec::new();
    for root in roots {
        // These candidates come from current_exe and Tauri's resource_dir.
        // Never add a relative, missing or empty candidate (which can mean CWD).
        if root.is_absolute() && root.is_dir() && !paths.contains(root) {
            paths.push(root.clone());
        }
    }
    if let Some(inherited) = inherited {
        paths.extend(std::env::split_paths(inherited));
    }
    std::env::join_paths(paths)
}

pub fn find(roots: &[PathBuf], triple: &str, extension: &str) -> Option<PathBuf> {
    find_named(roots, "ledgermind-local", triple, extension)
}

/// [`find`] for any bundled sidecar.
pub fn find_named(roots: &[PathBuf], name: &str, triple: &str, extension: &str) -> Option<PathBuf> {
    let extension = if extension.is_empty() {
        String::new()
    } else {
        format!(".{extension}")
    };
    let names = [
        format!("{name}{extension}"),
        // Also support the unbundled staging layout during development.
        format!("{name}-{triple}{extension}"),
    ];
    roots
        .iter()
        .flat_map(|root| names.iter().map(move |name| root.join(name)))
        .find(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::{find, runtime_search_path};
    use std::{fs, path::PathBuf};

    struct Fixture(PathBuf);

    impl Fixture {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir()
                .join(format!("ledgermind-sidecar-{}-{name}", std::process::id()));
            fs::create_dir_all(&root).unwrap();
            Self(root)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn installed_sidecar_uses_unsuffixed_name_on_every_platform() {
        for (triple, extension) in [
            ("x86_64-unknown-linux-gnu", ""),
            ("aarch64-apple-darwin", ""),
            ("x86_64-apple-darwin", ""),
            ("x86_64-pc-windows-msvc", "exe"),
        ] {
            let fixture = Fixture::new(triple);
            let filename = if extension.is_empty() {
                "ledgermind-local"
            } else {
                "ledgermind-local.exe"
            };
            let binary = fixture.0.join(filename);
            fs::write(&binary, b"packaged sidecar").unwrap();
            assert_eq!(
                find(std::slice::from_ref(&fixture.0), triple, extension),
                Some(binary)
            );
        }
    }

    #[test]
    fn installed_name_wins_over_stale_staging_name() {
        let fixture = Fixture::new("precedence");
        let binary = fixture.0.join("ledgermind-local");
        fs::write(&binary, b"current").unwrap();
        fs::write(
            fixture.0.join("ledgermind-local-x86_64-unknown-linux-gnu"),
            b"stale staging input",
        )
        .unwrap();
        assert_eq!(
            find(
                std::slice::from_ref(&fixture.0),
                "x86_64-unknown-linux-gnu",
                ""
            ),
            Some(binary)
        );
    }

    #[test]
    fn searches_resource_roots_and_supports_staged_development_binary() {
        let fixture = Fixture::new("resources");
        let resources = fixture.0.join("Resources/binaries");
        fs::create_dir_all(&resources).unwrap();
        let binary = resources.join("ledgermind-local-aarch64-apple-darwin");
        fs::write(&binary, b"development sidecar").unwrap();
        assert_eq!(
            find(&[fixture.0.clone(), resources], "aarch64-apple-darwin", ""),
            Some(binary)
        );
    }

    #[test]
    fn missing_binary_or_directory_is_not_a_sidecar() {
        let fixture = Fixture::new("missing");
        fs::create_dir(fixture.0.join("ledgermind-local")).unwrap();
        assert_eq!(
            find(
                std::slice::from_ref(&fixture.0),
                "x86_64-unknown-linux-gnu",
                ""
            ),
            None
        );
    }

    #[test]
    fn runtime_libraries_prepend_bundle_directories_and_preserve_inherited_path() {
        let fixture = Fixture::new("library path with spaces");
        let resources = fixture.0.join("resources");
        fs::create_dir(&resources).unwrap();
        let existing = [fixture.0.join("system"), fixture.0.join("developer tools")];
        let inherited = std::env::join_paths(&existing).unwrap();
        let result = runtime_search_path(
            &[fixture.0.clone(), resources.clone(), fixture.0.clone()],
            Some(&inherited),
        )
        .unwrap();
        assert_eq!(
            std::env::split_paths(&result).collect::<Vec<_>>(),
            vec![
                fixture.0.clone(),
                resources,
                existing[0].clone(),
                existing[1].clone()
            ]
        );
    }

    #[test]
    fn runtime_libraries_do_not_add_relative_missing_or_file_candidates() {
        let fixture = Fixture::new("library-invalid");
        let file = fixture.0.join("file");
        fs::write(&file, b"not a directory").unwrap();
        let result = runtime_search_path(
            &[
                PathBuf::from(""),
                PathBuf::from("."),
                fixture.0.join("missing"),
                file,
                fixture.0.clone(),
            ],
            None,
        )
        .unwrap();
        assert_eq!(
            std::env::split_paths(&result).collect::<Vec<_>>(),
            vec![fixture.0.clone()]
        );
    }
}
