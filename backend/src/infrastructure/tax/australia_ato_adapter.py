from .base_tax_adapter import BaseTaxAdapter
class AustraliaATOAdapter(BaseTaxAdapter):
    def jurisdiction(self) -> str:
        return "AU"
