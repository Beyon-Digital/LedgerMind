from domain.ledger.value_objects import FiscalPeriod, EntityId


class BaseTaxAdapter:
    def jurisdiction(self) -> str:
        return "BASE"

    async def calculate_tax(self, transaction: dict) -> dict:
        return {"tax": 0, "jurisdiction": self.jurisdiction(), "status": "stub"}

    async def generate_report(self, period: FiscalPeriod, entity: EntityId) -> dict:
        return {"jurisdiction": self.jurisdiction(), "status": "stub", "period_start": period.start.isoformat(), "period_end": period.end.isoformat()}

    async def validate_filing(self, report: dict) -> dict:
        return {"valid": True, "errors": [], "status": "stub"}

    async def get_deadlines(self, entity: EntityId, year: int) -> list[dict]:
        return []

    async def submit_filing(self, entity_id: str, period, filing_data: dict, approver_id: str) -> dict:
        return {
            "status": "stub",
            "jurisdiction": self.jurisdiction(),
            "message": "Real filing not yet implemented",
            "filing_reference": f"STUB-{entity_id[:8]}",
        }

    async def get_filing_status(self, filing_reference: str) -> dict:
        return {
            "status": "stub",
            "filing_reference": filing_reference,
            "jurisdiction": self.jurisdiction(),
            "message": "Real filing status not yet implemented",
        }

    async def get_filing_history(self, entity_id: str) -> list[dict]:
        return []

