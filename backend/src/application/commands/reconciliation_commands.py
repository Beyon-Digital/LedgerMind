class ReconcileTransactionsHandler:
    async def handle(self, command: dict) -> dict:
        from domain.reconciliation.aggregates import ReconciliationAggregate

        aggregate = ReconciliationAggregate()
        for transaction_id in command.get("unmatched_transaction_ids", []):
            aggregate.add_unmatched(transaction_id)
        for transaction_id in command.get("matched_transaction_ids", []):
            aggregate.match(transaction_id)
        return {
            "status": aggregate.status,
            "matched_transaction_ids": sorted(aggregate.matched_transaction_ids),
            "unmatched_transaction_ids": sorted(aggregate.unmatched_transaction_ids),
        }
