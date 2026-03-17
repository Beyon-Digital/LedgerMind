from fastapi import FastAPI
from api.v1 import auth, ledger, invoices, payroll, inventory, reconciliation, reports, copilot
from api.websocket import collaboration

app = FastAPI(title="LedgerMind API", version="0.1.0")
for router in [auth.router, ledger.router, invoices.router, payroll.router, inventory.router, reconciliation.router, reports.router, copilot.router]:
    app.include_router(router, prefix="/api/v1")
app.include_router(collaboration.router, prefix="/api")

@app.get('/health')
async def health() -> dict[str, str]:
    return {"status": "ok"}
