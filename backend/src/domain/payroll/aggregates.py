from dataclasses import dataclass

@dataclass
class PayrollRunAggregate:
    status: str = "PENDING"
