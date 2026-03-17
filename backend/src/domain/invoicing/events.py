from dataclasses import dataclass

@dataclass(frozen=True)
class InvoiceCreated:
    invoice_id: str
