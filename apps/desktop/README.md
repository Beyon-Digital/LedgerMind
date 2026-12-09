# LedgerMind Desktop

A thin Tauri shell over the **local runtime** (`ledgermind-local`): one process
embeds Postgres, the document vault, the API/GraphQL perimeter, the SPA, the
OCR engine, and the MCP endpoints. Everything runs offline on `127.0.0.1`;
the only network call is hosted LLM inference, and only after the user signs
in via the Cloud AI card in Settings.

## Workspaces

The app opens one workspace at a time. The **Workspaces** menu, and the
workspace card at the top of the sidebar, switch between them; **Manage
workspaces** creates one on this computer or adds a LedgerMind server. The list
is `workspaces.json` in the data directory. Opening another restarts the app.

- **On this computer**: its own data directory (`workspaces/<id>`, the first
  one is the data directory itself), so books, files, AI key and Copilot
  permissions are separate. Only servers can be removed from the list.
- **LedgerMind server**: no local runtime starts; the main window shows the
  server's web app, where the person signs in. Data and AI are the server's. The
  address must be `https`, or `http` on this computer. The window gets no IPC and
  no launch secret, and its page cannot switch workspaces or see the others.
  Copilot on this computer signs in separately, in the person's browser; the
  server's operator must register the desktop client first (see
  `.kiro/specs/desktop-agent/design.md`).

## Layout

```
apps/desktop/
  package.json            tauri CLI + turbo shims
  src-tauri/
    tauri.conf.json       bundle config (sidecar + web resources)
    tauri.linux.conf.json PostgreSQL runtime dependencies and AppImage libraries
    src/main.rs           spawn sidecar → wait for server.json → navigate window
    src/splash.rs         splash screen until the web app has drawn its first screen
    ui/index.html         the splash screen's page (also under the failure message)
  src-tauri/src/agent.rs  agent host process + the "Copilot on this computer" window
  agent-ui/               that window: React on @finops/ui AI Elements, built by Vite
                          (bundled; the only webview with IPC)
  splash-ui/              splash styles (built into src-tauri/ui/ beside index.html)
packages/agent-host/      Node sidecar: files, terminal, agent-browser, screen, imports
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

The bundled desktop runtime requires macOS 15 or newer on both Apple Silicon
and Intel. Its PostgreSQL 18.6.0 Mach-O binaries declare that minimum OS, and
the application bundle declares the same requirement.

Windows installers include the full x64 Visual C++ CRT DLL set from the build
machine's Visual Studio redistributable directory. PostgreSQL and its ICU
libraries load these DLLs at runtime. CLI 2.12.3 and the matching locked Tauri SDK support
`bundle.windows.bundleVCRuntime` for both NSIS and MSI; the build machine needs
the Visual Studio C++ Redistributable component. No system-directory DLLs are
copied. The shell adds its trusted installation/resource directories only to
the sidecar's inherited `PATH`, so PostgreSQL extracted under app data can
load the bundled DLLs.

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

Linux installers are built on Ubuntu 22.04 x86_64. In addition to Tauri's
build prerequisites, install the PostgreSQL runtime libraries with
`sudo apt-get install libossp-uuid16 libzstd1 liblz4-1 libxml2 libssl3 libgssapi-krb5-2 zlib1g`.
Debian and RPM installers declare these dependencies. AppImage explicitly
includes the libraries and copyright notices from that build environment;
linuxdeploy then resolves their transitive dependencies. The libraries must
be listed explicitly because the PostgreSQL archive is embedded inside the
Rust sidecar, and `uuid-ossp` is loaded during database bootstrap.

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
| `POST /api/v1/local/session` | mint the loopback HS256 token; needs this launch's secret |
| `POST /api/v1/local/mcp-session` | a token for `/mcp` only, while MCP access is on |
| `GET /api/v1/local/status` | mode/data-dir/cloud/OCR status |
| `POST /api/v1/local/cloud/{connect,disconnect}` | hosted LLM on/off |
| `POST /api/v1/media/{id}/extract` | on-device OCR (`ocr` feature) |
| `POST /mcp` | streamable-HTTP MCP (bearer = session or MCP token) |
| `ledgermind-mcp` binary | stdio MCP for agent harnesses — proxies `POST /mcp` when the app is running (MCP access must be on), else boots its own embedded runtime |

Data lives under the OS app-data dir (`~/.local/share/app.ledgermind.desktop`,
`%APPDATA%/app.ledgermind.desktop`,
`~/Library/Application Support/app.ledgermind.desktop`) unless
`LEDGERMIND_DATA_DIR` overrides it.

## Copilot on this computer

Open it from the **Copilot** menu (`Cmd/Ctrl+Shift+K`). The design and what is
never allowed are in
[ADR-0016](../../docs/finance-os/adr/0016-machine-capable-copilot-on-desktop.md)
and `.kiro/specs/desktop-agent/`. In short: pick folders under **Settings** (the cog);
reading inside them is free; every command, file write, click, typing and
browser submit waits for your approval. Screen control is implemented for
macOS only and needs Screen Recording and Accessibility permission.

The session endpoint needs a per-launch secret. The shell passes it to the
runtime and the agent host over stdin. A runtime started by hand writes it to
`<data>/launch-secret`:

```bash
curl -X POST -H "x-ledgermind-launch: $(cat "$DATA_DIR/launch-secret")" \
  http://127.0.0.1:8480/api/v1/local/session
```

Development build with the agent (debug binaries, your own Node):

```bash
npm -w @finops/desktop run prepare-dev
```

```bash
npm -w @finops/desktop run dev
```

To try the agent without an AI account, run the scripted model and point the
runtime at it:

```bash
node scripts/desktop-agent-scripted-model.mjs --folder /path/to/a/test/folder
```

with `<data>/cloud-session.json` containing
`{"token":"scripted","base_url":"http://127.0.0.1:8499/v1","model":"scripted"}`.
`LEDGERMIND_DATA_DIR` keeps such a run away from your real data.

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

PR caches use an explicit PR-number key and GitHub's isolated merge-ref scope;
main and other PRs cannot restore them. Preparation rechecks PostgreSQL/OCR
hashes and rebuilds the runtime before saving a runtime snapshot, so a later
smoke or bundling failure can reuse that compilation. A successful complete
bundle saves the primary cache key. There are at most two snapshots per
platform/toolchain/dependency key, with the existing trusted-main restore
prefix retained. Cached output never replaces the required smoke or artifact
verification gates.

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
