# @finops/api — FastAPI Inbound Adapter

The Python perimeter port for the Unified FinOps Engine. It decodes JWTs and
resolves the tenant context (the BOLA boundary), serves a GraphQL endpoint
stub, and routes WebSocket chat envelopes.

Managed by [`uv`](https://docs.astral.sh/uv/); orchestrated by Turbo through the
`package.json` script shim (`dev`/`build`/`lint`/`test` → `uv run` commands).

## Layout

```
apps/api/
├── pyproject.toml          # uv-managed project + dev deps
├── package.json            # Turbo script shim
└── src/finops_api/
    └── main.py             # FastAPI app + GET /health liveness route
```

## Commands

```bash
uv sync          # install dependencies (build task)
uv run uvicorn finops_api.main:app --reload --port 8000   # dev
uv run pytest    # test
uv run ruff check src   # lint
```

The unauthenticated `GET /health` route returns `{"status": "ok"}` and is the
only route that does not require a resolved `TenantContext`.
