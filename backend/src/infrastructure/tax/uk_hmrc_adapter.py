from .base_tax_adapter import BaseTaxAdapter
class UKHMRCAdapter(BaseTaxAdapter):
    def jurisdiction(self) -> str:
        return "UK"
