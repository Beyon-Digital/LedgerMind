# Desktop CI audit — 18 October 2026

Source reviewed: `e51c70818ee831eb9de9b0c813bb549bfa73bc7d` on main.

| Finding | Evidence | Change |
|---|---|---|
| All four desktop jobs failed while compiling bundled PostgreSQL. | [14 October release run](https://github.com/Beyon-Digital/LedgerMind/actions/runs/38515808604), source `ae8d2926`; each job stopped with `postgresql_embedded 0.21.0` / `Request failed after 3 retries`. | Main's later [e51c7081](https://github.com/Beyon-Digital/LedgerMind/commit/e51c70818ee831eb9de9b0c813bb549bfa73bc7d) already introduced exact-version archive prefetch. Retained that fix, reject unsupported version overrides, select the correct target/Windows cache, bound downloads and recheck hashes. |
| The bundled runtime passed compilation but could not extract PostgreSQL at first boot. | [PR #138 Apple Silicon smoke](https://github.com/Beyon-Digital/LedgerMind/actions/runs/39098458869/job/117589981278) failed with `invalid Zip archive: Could not find EOCD`. The runtime selected Zonky's ZIP/JAR extractor for the embedded Theseus tar.gz bytes. | Select the Theseus provider for `local-bundled`, preserving Zonky for download-on-first-run `local` builds. The native bootstrap smoke remains required on every platform. |
| The Linux PostgreSQL archive omitted a library required by canonical bootstrap. | Local native smoke then failed loading `uuid-ossp.so` because `libossp-uuid.so.16` was absent. ELF inspection also identifies PostgreSQL's zstd/lz4/xml2/OpenSSL/Kerberos/zlib dependencies; the opaque embedded archive is outside linuxdeploy's initial ELF scan. | Declare the direct runtime dependencies in Debian/RPM metadata. Put all eight required non-base shared libraries and their copyright notices into AppImage `usr/lib`/`usr/share/doc`; linuxdeploy scans those visible ELF files to collect the transitive dependency closure. Install the same packages explicitly in the Ubuntu build job. |
| The macOS bundle advertised a lower OS version than its PostgreSQL runtime supports. | SHA-verified inspection of both pinned macOS archives found `LC_BUILD_VERSION minos=15.0.0` throughout the eight-file startup/extension closure on each architecture. The required libraries resolve within each archive or to macOS system libraries. | Set `bundle.macOS.minimumSystemVersion` to `15.0` and document the actual runtime requirement. |
| Windows PostgreSQL relied on Visual C++ DLLs absent from the archive. | Inspection of the exact pinned archive found 18 files in the startup/extension dependency closure. `VCRUNTIME140.dll`, `VCRUNTIME140_1.dll` and `MSVCP140.dll` were required but no VC runtime was shipped; a developer/CI host's existing runtime can conceal this requirement. | Pin CLI 2.12.3, Tauri 2.12.4 and tauri-build 2.7.3 with matching locks. Enable supported `bundleVCRuntime` for NSIS and MSI, which copies the entire target CRT DLL directory from Visual Studio's redistributable component. Give only the sidecar and its PostgreSQL descendants the trusted application directories on inherited `PATH`; installed release executable lookup remains restricted to bundled paths. |
| Restored build output can bypass a newly verified PostgreSQL archive. | Upstream 0.21.0 `build/bundle.rs` returns early if both output archive/version files exist, before checking the requested version or archive cache. | Clear only `postgresql_embedded` package output before a bundled build; retain other compiled dependencies. |
| Installed sidecar lookup used the wrong name. | Desktop shell searched `ledgermind-local-<target>`. [Tauri's build helper](https://github.com/tauri-apps/tauri/blob/dev/crates/tauri-build/src/lib.rs) strips that suffix in `copy_binaries`. | Search installed names first. Four pure Rust tests cover all supported targets, fallback layouts and missing/invalid files. |
| Windows app closure could leave PostgreSQL running and block relaunch. | Shell `Child::kill()` killed only the runtime; the core's orphan reaper is Unix-only, and PostgreSQL is started through short-lived `pg_ctl`. | The shell owns a private stdin pipe. EOF opts the runtime into its existing graceful worker→PG shutdown; standard CLI use is unchanged. Bounded native termination is a fallback. Native CI requires a clean close and reopening the same database with the same tenant/user. |
| npm desktop build could return success after Tauri failed. | Baseline `test -d ... && tauri build || echo ...` returned the successful echo exit code. | Cross-platform Node build shim verifies nonempty matching inputs and propagates the Tauri exit code. It always passes a target and `--locked`. |
| Cached installer output can mix versions in the next build. | Rust target caches include Tauri's `release/bundle` directory; collection must reject duplicate installers. | Clear only generated installer bundles before building. A regression proves compiled dependencies remain cached. |
| Manual release tag and built source were independent. | Baseline checkout used the workflow ref, while release_tag only changed bundle version/release metadata. | Resolve an existing tag to its commit or bind a new tag to the selected ref. Recheck the tag before publication. |
| Main ancestry was described as test acceptance. | Desktop workflow only called `git merge-base`; web/script changes were outside core CI's filters. | Release runs default and real-PostgreSQL counted suites against the exact source; no skip flags or advisory test failures. |
| The counted gate's timeout depended on receiving log lines. | Baseline iterated blocking stdout reads and checked time only after each line; `proc.kill()` terminated only Cargo. | A deadline-driven reader enforces timeout even with silent/closed stdout. POSIX suite process groups are killed and reaped, including descendants retaining the pipe after Cargo exits. Nine process-level regressions cover deadlines and gate failure semantics. |
| A successful matrix leg could publish an incomplete release. | Every baseline platform published independently via action-gh-release. Unmatched installer globs did not fail explicitly. | One final publisher requires all four jobs, seven installers, source/version manifests and SHA-256 verification, then publishes a draft after all uploads succeed. |
| Retrying a draft can retain assets from an earlier build. | Uploading named assets updates those names; it does not remove unrelated assets already attached to a release. | After upload, require an exact remote asset set, uploaded state, matching sizes and GitHub SHA-256 digests before publication. Extra, duplicate, incomplete or mismatched remote files leave the release unpublished. |
| Desktop changes had no PR build pipeline. | Baseline desktop workflow only handled tag pushes and workflow_dispatch. | Add reusable nonpublishing desktop CI for relevant PR/main changes, including native runtime bootstrap smoke checks. |
| Vite packaging did not establish frontend type or test acceptance. | `apps/web` build invokes Vite only; baseline desktop release did not run web/API-client/shared-UI tests, and icon changes were outside workflow filters. | Shared desktop validation runs real nonempty Vitest suites and type checks for those packages, web lint, and includes icons in PR/main triggers. |
| Failed runtime smoke discarded successful native compilation; actions ran deprecated Node 20 code. | Baseline had no matching save step. The first PR matrix compiled for 20–61 minutes before the extractor failure, and the end-of-job trusted-only save was unreachable. GitHub documents that PR merge-ref caches cannot be restored by main or other PRs. | Save a verified runtime snapshot immediately after successful preparation, with explicit PR-number keys and the trusted-main restore prefix. Save the completed bundle under the primary key; do not make per-commit snapshots. Retain all required gates. Use current official action versions that declare Node 24. |
| Ad-hoc signing was described but not configured. | Missing certificate branch returned without an explicit identity. | Pass `APPLE_SIGNING_IDENTITY=-` on unsigned macOS builds, validate optional signing/notarization groups and keep credentials out of PR jobs. |

## Verification boundaries

The sixteen local packaging helper tests exercise invalid tags/targets, missing or
empty sidecars, missing/duplicate/corrupt installers, path traversal,
unmanifested local/remote assets, cache cleanup and source/version mismatch.
The six standalone Rust tests check installed sidecar path behavior and the
trusted runtime library path without a GUI or database. The new CLI's actual
schema validates the base and Linux-merged configs, including typed recognition
of `bundleVCRuntime`. Three core parent-pipe tests cover EOF, interrupted reads and
ordinary CLI behavior without blocking Tokio.
Nine Python gate tests run real subprocesses, including silent timeouts and
process cleanup; they do not substitute for financial or PostgreSQL proofs.
`actionlint` validates all three affected workflow graphs and expressions. These are targeted
regression proofs, not native installer acceptance.

The CI matrix is responsible for the real `local-bundled,ocr` sidecar build,
temporary PostgreSQL bootstrap, local session/auth/SPA/finance API checks,
same-data-dir shutdown/relaunch and actual Tauri installer creation on each OS. Release additionally requires
the counted financial suites. Native installer builds, UI launch and trusted
signing/notarization must be reported as pending until those runners and any
required credentials provide evidence. No installer was released as part of
preparing these changes.

The first PR matrix built and staged all four native sidecars, then each failed
on the same archive extractor mismatch. A corrected bundled Linux runtime with
the declared OSSP UUID library subsequently passed local bootstrap, mounted tax
API acceptance and same-database restart as a non-root user. That local proof
does not establish installer acceptance on the other operating systems. A local
Tauri shell compile is unavailable because this container lacks GTK 3,
WebKitGTK 4.1, JavaScriptCoreGTK 4.1 and libsoup 3 pkg-config packages; the native
matrix installs the required Linux dependencies and compiles the locked shell.

## Upstream references

- [PostgreSQL 18.6.0 assets and release digests](https://github.com/theseus-rs/postgresql-binaries/releases/tag/18.6.0)
- [postgresql_embedded 0.21.0 bundle source](https://docs.rs/crate/postgresql_embedded/0.21.0/source/build/bundle.rs)
- [Theseus 18.6.0 Linux build and archive contents](https://github.com/theseus-rs/postgresql-binaries/blob/18.6.0/dockerfiles/Dockerfile.linux-gnu)
- [linuxdeploy's existing-library dependency scan](https://github.com/linuxdeploy/linuxdeploy/blob/07333c6/src/core/appdir.cpp)
- [AppRun's inherited library search path](https://github.com/AppImage/AppImageKit/blob/13/src/AppRun.c)
- [Tauri external binary layout](https://v2.tauri.app/develop/sidecar/)
- [Tauri CLI 2.12.3 Visual C++ runtime discovery and complete DLL collection](https://github.com/tauri-apps/tauri/blob/tauri-cli-v2.12.3/crates/tauri-bundler/src/bundle/windows/util.rs)
- [Tauri CLI 2.12.3 release](https://github.com/tauri-apps/tauri/releases/tag/tauri-cli-v2.12.3)
- [Microsoft's Visual Studio redistribution list and release CRT source directories](https://learn.microsoft.com/en-us/visualstudio/releases/2022/redistribution)
- [Tauri macOS signing and notarization](https://v2.tauri.app/distribute/sign/macos/)
- [GitHub cache access restrictions and pull-request merge-ref scope](https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching#restrictions-for-accessing-a-cache)
- [GitHub release asset state, size and SHA-256 digest](https://docs.github.com/en/rest/releases/assets)
- [action-gh-release v3 / Node 24 and draft behavior](https://github.com/softprops/action-gh-release)
