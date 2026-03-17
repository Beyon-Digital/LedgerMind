from .base_tax_adapter import BaseTaxAdapter
class IndiaGSTAdapter(BaseTaxAdapter):
    def jurisdiction(self) -> str:
        return "IN"
