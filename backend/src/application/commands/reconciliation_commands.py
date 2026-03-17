class ReconcileTransactionsHandler:
    async def handle(self, command: dict) -> dict:
        from domain.reconciliation.aggregates import ReconciliationAggregate

        unmatched_transaction_ids = command.get("unmatched_transaction_ids", [])
        matched_transaction_ids = command.get("matched_transaction_ids", [])
        if len(unmatched_transaction_ids) != len(set(unmatched_transaction_ids)):
            raise ValueError("Unmatched transaction IDs must be unique")
        if not set(matched_transaction_ids).issubset(set(unmatched_transaction_ids)):
            raise ValueError("Matched transaction IDs must be present in unmatched transaction IDs")

        aggregate = ReconciliationAggregate()
        for transaction_id in unmatched_transaction_ids:
            aggregate.add_unmatched(transaction_id)
        for transaction_id in matched_transaction_ids:
            aggregate.match(transaction_id)
        return {
            "status": aggregate.status,
            "matched_transaction_ids": sorted(aggregate.matched_transaction_ids),
            "unmatched_transaction_ids": sorted(aggregate.unmatched_transaction_ids),
        }
