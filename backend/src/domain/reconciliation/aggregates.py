from dataclasses import dataclass

@dataclass
class ReconciliationAggregate:
    status: str = "PENDING"
