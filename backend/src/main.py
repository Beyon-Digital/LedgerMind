from __future__ import annotations

import logging
from contextlib import asynccontextmanager

from fastapi import FastAPI
from fastapi.middleware.cors import CORSMiddleware

from api.graphql.router import graphql_router
from api.middleware import EntityScopeMiddleware, JWTAuthMiddleware, RateLimitMiddleware
from api.v1 import auth, ledger, invoices, payroll, inventory, reconciliation, reports, copilot, pipelines, audit, billing, tax_filing, i18n, catalog, orgs, roles
from config.adapter_registry import build_container
from config.settings import settings


logger = logging.getLogger(__name__)


@asynccontextmanager
async def lifespan(_app: FastAPI):
    container = build_container()
    await container.db.initialise()
    from application.services.rbac_service import RbacService
    try:
        await RbacService(container.db).seed_permissions_and_presets()
    except Exception:
        logger.warning("RBAC seeding skipped — DB may not be ready yet", exc_info=True)
    yield


app = FastAPI(title='LedgerMind API', version='0.2.0', lifespan=lifespan)
app.add_middleware(CORSMiddleware, allow_origins=settings.allowed_origins, allow_credentials=True, allow_methods=['*'], allow_headers=['*'])
app.add_middleware(RateLimitMiddleware)
app.add_middleware(EntityScopeMiddleware)
app.add_middleware(JWTAuthMiddleware)
for router in [auth.router, ledger.router, audit.router, invoices.router, payroll.router, inventory.router, reconciliation.router, reports.router, copilot.router, pipelines.router, billing.router, tax_filing.router, i18n.router, catalog.router, orgs.router, roles.router]:
    app.include_router(router, prefix='/api/v1')

app.include_router(graphql_router, prefix='/api/graphql')


@app.get('/health')
async def health() -> dict[str, str]:
    return {'status': 'ok'}
