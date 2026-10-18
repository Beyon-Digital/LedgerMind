//! Resolve only sidecars staged inside the application directories.
//!
//! Tauri requires a target suffix in `externalBin` INPUTS, but removes that
//! suffix when it copies the binary into a built application/installer.

use std::path::PathBuf;

pub fn find(roots: &[PathBuf], triple: &str, extension: &str) -> Option<PathBuf> {
    let extension = if extension.is_empty() {
        String::new()
    } else {
        format!(".{extension}")
    };
    let names = [
        format!("ledgermind-local{extension}"),
        // Also support the unbundled staging layout during development.
        format!("ledgermind-local-{triple}{extension}"),
    ];
    roots
        .iter()
        .flat_map(|root| names.iter().map(move |name| root.join(name)))
        .find(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::find;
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
            assert_eq!(find(&[fixture.0.clone()], triple, extension), Some(binary));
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
            find(&[fixture.0.clone()], "x86_64-unknown-linux-gnu", ""),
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
            find(&[fixture.0.clone()], "x86_64-unknown-linux-gnu", ""),
            None
        );
    }
}
