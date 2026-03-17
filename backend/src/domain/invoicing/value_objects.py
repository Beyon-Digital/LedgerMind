from dataclasses import dataclass

@dataclass(frozen=True)
class InvoiceNumber:
    value: str
