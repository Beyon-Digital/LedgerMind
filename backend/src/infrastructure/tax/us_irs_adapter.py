from .base_tax_adapter import BaseTaxAdapter
class USIRSAdapter(BaseTaxAdapter):
    def jurisdiction(self) -> str:
        return "US"
