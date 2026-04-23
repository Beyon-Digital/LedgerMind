# shared/

Shared GraphQL operation files and locale resources used across `frontend/` (React web) and `mobile/` (Expo React Native).

## Structure

```
shared/
├── graphql/
│   ├── fragments/          # Reusable fragments — copy into component .tsx files for Relay
│   └── operations/         # Reference operation definitions documenting the API contract
└── locales/                # (Phase 4b) Shared i18n JSON files
```

## Usage

> **Note:** These files are **reference documentation** for the GraphQL API contract. They are **not** compiled
> directly by `relay-compiler`. Both `frontend/relay.config.json` and `mobile/relay.config.json` set `src` to
> `./src`, so Relay reads only the component source trees. To use these operations in Relay components, copy the
> relevant fragment or operation text into your `.tsx` component file inside a `graphql\`...\`` tagged template.

The Relay compiler in `frontend/` and `mobile/` both point to `../backend/schema.graphql` for type generation.

## Schema Generation

Export schema from Python (no running server needed — use for CI):
```bash
cd backend && PYTHONPATH=src python -c "from api.graphql.schema import schema; print(schema.as_str())" > schema.graphql
```

Introspect a running server (uses `get-graphql-schema`):
```bash
cd frontend && npm run schema:fetch   # GET http://localhost:8000/api/graphql
```
