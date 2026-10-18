# Desktop CI audit — 18 October 2026

Source reviewed: `e51c70818ee831eb9de9b0c813bb549bfa73bc7d` on main.

| Finding | Evidence | Change |
|---|---|---|
| All four desktop jobs failed while compiling bundled PostgreSQL. | [14 October release run](https://github.com/Beyon-Digital/LedgerMind/actions/runs/38515808604), source `ae8d2926`; each job stopped with `postgresql_embedded 0.21.0` / `Request failed after 3 retries`. | Main's later [e51c7081](https://github.com/Beyon-Digital/LedgerMind/commit/e51c70818ee831eb9de9b0c813bb549bfa73bc7d) already introduced exact-version archive prefetch. Retained that fix, reject unsupported version overrides, select the correct target/Windows cache, bound downloads and recheck hashes. |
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
| Desktop cache was restore-only; actions ran deprecated Node 20 code. | Baseline had no matching save step; latest failed logs report forced Node 24 execution for checkout/setup/cache v4. | Save trusted successful build caches. Use current official action versions that declare Node 24. |
| Ad-hoc signing was described but not configured. | Missing certificate branch returned without an explicit identity. | Pass `APPLE_SIGNING_IDENTITY=-` on unsigned macOS builds, validate optional signing/notarization groups and keep credentials out of PR jobs. |

## Verification boundaries

The sixteen local packaging helper tests exercise invalid tags/targets, missing or
empty sidecars, missing/duplicate/corrupt installers, path traversal,
unmanifested local/remote assets, cache cleanup and source/version mismatch.
The four standalone Rust tests check installed sidecar path behavior without a
GUI or database. Three core parent-pipe tests cover EOF, interrupted reads and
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

## Upstream references

- [PostgreSQL 18.6.0 assets and release digests](https://github.com/theseus-rs/postgresql-binaries/releases/tag/18.6.0)
- [postgresql_embedded 0.21.0 bundle source](https://docs.rs/crate/postgresql_embedded/0.21.0/source/build/bundle.rs)
- [Tauri external binary layout](https://v2.tauri.app/develop/sidecar/)
- [Tauri macOS signing and notarization](https://v2.tauri.app/distribute/sign/macos/)
- [GitHub release asset state, size and SHA-256 digest](https://docs.github.com/en/rest/releases/assets)
- [action-gh-release v3 / Node 24 and draft behavior](https://github.com/softprops/action-gh-release)
