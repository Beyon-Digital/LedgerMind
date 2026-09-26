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
  prepare-desktop.sh      build web + sidecar, stage into src-tauri/
```

## Build & run

```bash
# once: OCR models (optional; without them /media/{id}/extract returns 503)
./scripts/fetch-ocr-models.sh

# build the SPA + the embedded-core sidecar and stage them for the bundle
./scripts/prepare-desktop.sh

# native installers (.deb/.app/.msi under src-tauri/target/release/bundle)
cd apps/desktop && npx tauri build
```

Dev loop without packaging (sidecar from PATH or `target/`):

```bash
CARGO_INCREMENTAL=0 cargo build --features local,ocr \
    --bin ledgermind-local --bin ledgermind-mcp
./apps/web/../node_modules/.bin/vite build --config apps/web/vite.config.ts  # or npm -w apps/web run build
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
