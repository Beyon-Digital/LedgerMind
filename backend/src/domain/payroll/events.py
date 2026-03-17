from dataclasses import dataclass

@dataclass(frozen=True)
class PayrollProcessed:
    run_id: str
