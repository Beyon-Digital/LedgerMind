from dataclasses import dataclass, field
from uuid import UUID, uuid4

@dataclass
class InvoiceAggregate:
    invoice_id: UUID = field(default_factory=uuid4)
    status: str = "DRAFT"
