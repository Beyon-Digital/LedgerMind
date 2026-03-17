from domain.invoicing.aggregates import InvoiceAggregate


class CreateInvoiceHandler:
    async def handle(self, command: dict) -> dict:
        aggregate = InvoiceAggregate()
        if command.get("send", True):
            aggregate.send()
        if command.get("mark_overdue"):
            aggregate.mark_overdue()
        if command.get("write_off"):
            aggregate.write_off()
        if command.get("record_payment"):
            aggregate.record_payment(bool(command.get("fully_paid")))
        return {"invoice_id": str(aggregate.invoice_id), "status": aggregate.status}
