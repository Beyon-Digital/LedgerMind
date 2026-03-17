from .base_tax_adapter import BaseTaxAdapter
class EUVATAdapter(BaseTaxAdapter):
    def jurisdiction(self) -> str:
        return "EU"
