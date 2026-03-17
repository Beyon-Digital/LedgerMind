from dataclasses import dataclass

@dataclass
class PayrollRunAggregate:
    status: str = "PENDING"

    def process(self) -> None:
        if self.status != "PENDING":
            raise ValueError("Only pending payroll runs can be processed")
        self.status = "PROCESSED"

    def approve(self) -> None:
        if self.status != "PROCESSED":
            raise ValueError("Only processed payroll runs can be approved")
        self.status = "APPROVED"

    def pay(self) -> None:
        if self.status != "APPROVED":
            raise ValueError("Only approved payroll runs can be paid")
        self.status = "PAID"
