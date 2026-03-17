from dataclasses import dataclass

@dataclass(frozen=True)
class ReconciliationCompleted:
    reconciliation_id: str
