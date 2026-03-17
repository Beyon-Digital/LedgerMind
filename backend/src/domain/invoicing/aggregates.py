from dataclasses import dataclass, field
from uuid import UUID, uuid4

@dataclass
class InvoiceAggregate:
    invoice_id: UUID = field(default_factory=uuid4)
    status: str = "DRAFT"

    def send(self) -> None:
        if self.status != "DRAFT":
            raise ValueError("Only draft invoices can be sent")
        self.status = "SENT"

    def record_payment(self, fully_paid: bool) -> None:
        if self.status not in {"SENT", "PARTIALLY_PAID"}:
            raise ValueError("Payments can only be recorded for sent invoices")
        self.status = "PAID" if fully_paid else "PARTIALLY_PAID"

    def mark_overdue(self) -> None:
        if self.status not in {"SENT", "PARTIALLY_PAID"}:
            raise ValueError("Only unpaid sent invoices can be marked overdue")
        self.status = "OVERDUE"

    def write_off(self) -> None:
        if self.status not in {"SENT", "PARTIALLY_PAID", "OVERDUE"}:
            raise ValueError("Only unpaid invoices can be written off")
        self.status = "WRITTEN_OFF"
