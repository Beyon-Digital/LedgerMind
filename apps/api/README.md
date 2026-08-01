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


## Legacy golden-corpus capture environment

The capture environment is isolated from normal development and pins both offline providers in `.env.capture`. From `apps/api`, run:

```bash
npm run capture:up
npm run capture:run
```

`capture:up` starts the version-pinned PostgreSQL and Redis services from the repository-root `docker-compose.yml`. `capture:run` validates and prepares that environment, starts the Legacy ledger and Python service on real listeners, reapplies the named fixture before every invocation, and captures all frozen GraphQL operations plus health and WebSocket frames. It writes `corpus/golden-corpus.json`, the introspected `schema.graphql` and `schema.introspection.json`, `format-money.json`, `grounding-context.json`, and an updated `manifest.json`. Every copilot entry records the exact `build_mock_lm` mapping used for that entry.

`capture:prepare` remains available when only the database fixture and manifest are needed. `capture:serve` runs the service manually for investigation. The named states `empty_two_tenants`, `cross_tenant_baseline`, and `copilot_workflows` are safe to reapply; the last adds stable suggestions, proposals, chat, and automation records used by independent accept/read captures.

Stop the Compose services with `npm run capture:down`.

In restricted sandboxes where the container runtime cannot create cgroups or network namespaces, the harness also accepts explicit PostgreSQL, Redis, and Legacy-service Unix-socket overrides plus `--in-process-ledger`. This fallback is opt-in, validates the authoritative Compose targets before substituting transports, executes the same ledger-stub semantics, and records the substitution and reason in the manifest rather than hiding the environment limitation.