from dataclasses import dataclass
from uuid import UUID, uuid4

@dataclass
class InvoiceAggregate:
    invoice_id: UUID = uuid4()
    status: str = "DRAFT"
