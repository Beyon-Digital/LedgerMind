from dataclasses import dataclass, field

@dataclass
class ReconciliationAggregate:
    status: str = "PENDING"
    unmatched_transaction_ids: set[str] = field(default_factory=set)
    matched_transaction_ids: set[str] = field(default_factory=set)

    def add_unmatched(self, transaction_id: str) -> None:
        self.unmatched_transaction_ids.add(transaction_id)
        if self.status == "PENDING":
            self.status = "IN_PROGRESS"

    def match(self, transaction_id: str) -> None:
        if transaction_id not in self.unmatched_transaction_ids:
            raise ValueError(f"Transaction {transaction_id} is not in the unmatched list")
        self.unmatched_transaction_ids.remove(transaction_id)
        self.matched_transaction_ids.add(transaction_id)
        if not self.unmatched_transaction_ids:
            self.status = "RECONCILED"
