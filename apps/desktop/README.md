# LedgerMind Desktop

A thin Tauri shell over the **local runtime** (`ledgermind-local`): one process
embeds Postgres, the document vault, the API/GraphQL perimeter, the SPA, the
OCR engine, and the MCP endpoints. Everything runs offline on `127.0.0.1`;
the only network call is hosted LLM inference, and only after the user signs
in via the Cloud AI card in Settings.

## Layout

```
apps/desktop/
  package.json            tauri CLI + turbo shims
  src-tauri/
    tauri.conf.json       bundle config (sidecar + web resources)
    src/main.rs           spawn sidecar → wait for server.json → navigate window
    ui/index.html         static loading surface (frontendDist placeholder)
apps/core/
  src/local/              loopback runtime (embedded PG, session, SPA, /mcp)
  src/mcp.rs              JSON-RPC 2.0 MCP dispatch over the copilot tools
  src/ocr.rs              ocrs/rten extraction + sidecar cache
  src/bin/ledgermind_{local,mcp}.rs
scripts/
  fetch-ocr-models.sh     download detection/recognition .rten models
  fetch-pg-archive.sh     verify the pinned PostgreSQL archive before compilation
  prepare-desktop.sh      build web + sidecar, stage into src-tauri/
  desktop-build.mjs       validate staged inputs; run the locked Tauri build
  desktop-artifacts.mjs   bind complete installer sets to their source/checksums
  smoke-desktop-runtime.mjs  boot the real sidecar with a temporary database
```

## Build & run

```bash
# Node 24 and the platform's Tauri build prerequisites are required.
npm ci

# Fetch and verify pinned PostgreSQL/OCR resources, build the SPA + sidecar.
# Windows uses Git Bash for this preparation script.
npm -w @finops/desktop run prepare-runtime

# Native installers under src-tauri/target/<rust-target>/release/bundle/.
# Missing inputs and Tauri failures return a nonzero exit status.
npm -w @finops/desktop run build
```

Dev loop without packaging (sidecar from PATH or `target/`):

```bash
cd apps/core
CARGO_INCREMENTAL=0 cargo build --locked --features local,ocr \
    --bin ledgermind-local --bin ledgermind-mcp
cd ../..
npm -w @finops/web run build
./target/debug/ledgermind-local --web-dir apps/web/dist --port 8480
# open http://127.0.0.1:8480
```

## What the sidecar exposes (loopback only)

| Route | Purpose |
|---|---|
| `GET /` + SPA assets | the app |
| `GET /runtime-config.json` | SPA boot config (`local: true`) |
| `POST /api/v1/local/session` | mint the loopback HS256 token |
| `GET /api/v1/local/status` | mode/data-dir/cloud/OCR status |
| `POST /api/v1/local/cloud/{connect,disconnect}` | hosted LLM on/off |
| `POST /api/v1/media/{id}/extract` | on-device OCR (`ocr` feature) |
| `POST /mcp` | streamable-HTTP MCP (bearer = session token) |
| `ledgermind-mcp` binary | stdio MCP for agent harnesses — mints a session token and proxies `POST /mcp` when the app is running, else boots its own embedded runtime |

Data lives under the OS app-data dir (`~/.local/share/app.ledgermind.desktop`,
`%APPDATA%/app.ledgermind.desktop`,
`~/Library/Application Support/app.ledgermind.desktop`) unless
`LEDGERMIND_DATA_DIR` overrides it.

## Build and release CI

`Desktop build CI` builds Linux x86_64, Windows x86_64, Apple Silicon and Intel
macOS installers when a relevant PR or main commit changes. Every platform
uses Rust 1.97.1, locked Cargo/npm dependencies, checksum-verified PostgreSQL
18.6.0 and OCR models. The runtime smoke test starts a temporary embedded
database, checks the SPA/local session/finance API and requires bundled OCR.
It then closes and reopens the same database, requiring graceful PostgreSQL
shutdown and unchanged local user/tenant identity. Shared validation runs web,
API client and UI type checks and regression suites before the native matrix.
PR builds upload seven installers and source/checksum manifests as run
artifacts. They do not publish a release or receive signing credentials.

`Desktop release` accepts a `desktop-vX.Y.Z` tag push or manual dispatch.
Versions must also fit MSI limits (major/minor <=255, patch <=65535).
An existing tag selects its exact commit, including when the workflow was
dispatched from another branch. A new manual tag uses the selected workflow
ref's commit. That source must belong to main. The workflow runs the counted
default and real-PostgreSQL suites on the same source, while the reusable
desktop build matrix runs in parallel. Ancestry alone does not count as test
acceptance.

One publisher verifies all four platform manifests, seven expected installers,
source/version identity and file hashes. It uploads them to a draft release,
then verifies the exact remote asset names, uploaded states, sizes and SHA-256
digests before publication. A moved tag, failed
matrix leg, missing/corrupt asset, or already published version blocks the
publish job. A failed upload leaves a draft for a retry; published releases
require a new version. Unexpected assets in an existing draft block publication
and require review rather than being silently included. Only the publisher has
`contents: write`.

macOS builds use explicit ad-hoc signing when no certificate is configured.
Developer ID signing uses `APPLE_CERTIFICATE`,
`APPLE_CERTIFICATE_PASSWORD` and `APPLE_SIGNING_IDENTITY`. Optional
notarization uses `APPLE_ID`, `APPLE_PASSWORD` (an app-specific password) and
`APPLE_TEAM_ID`; partial groups fail with the missing secret's name. Ad-hoc
or unnotarized packages still require the OS's user trust flow. Windows
certificate signing remains unconfigured. CI does not claim trusted signing
without credentials.

Tauri removes the target suffix when packaging an `externalBin`; the shell
resolves the installed `ledgermind-local[.exe]` first. Missing packaged
sidecars fail clearly; only debug builds can fall back to PATH.
The shell owns a private stdin pipe to the runtime. Closing that pipe requests
graceful worker/PostgreSQL shutdown on every OS, including Windows; an
unresponsive process has a bounded native termination fallback. Ordinary CLI
servers do not opt into this pipe behavior.

See [CI audit and verification](../../docs/deployment/desktop-ci-audit.md) for
the diagnosed failures, evidence and remaining platform checks.
