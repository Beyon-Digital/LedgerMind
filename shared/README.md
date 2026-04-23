# shared/

Shared GraphQL operation files and locale resources used across `frontend/` (React web) and `mobile/` (Expo React Native).

## Structure

```
shared/
├── graphql/
│   ├── fragments/          # Reusable fragments (co-locate in component files for Relay)
│   └── operations/         # Named operations referenced in relay.config.json
└── locales/                # (Phase 4b) Shared i18n JSON files
```

## Usage

The Relay compiler in `frontend/` and `mobile/` both point to `../backend/schema.graphql` for type generation.
Operation files here serve as **shared documentation** of the API contract. They may be copied into component files when wiring Relay.

## Schema Generation

Export schema from Python (no running server needed):
```bash
cd backend && PYTHONPATH=src python -c "from api.graphql.schema import schema; print(schema.as_str())" > schema.graphql
```

Introspect a running server (requires backend running):
```bash
cd frontend && npm run schema:fetch
```
