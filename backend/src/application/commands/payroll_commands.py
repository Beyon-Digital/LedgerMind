class ProcessPayrollHandler:
    async def handle(self, command: dict) -> dict:
        from domain.payroll.aggregates import PayrollRunAggregate

        aggregate = PayrollRunAggregate()
        aggregate.process()
        if command.get("approve", True):
            aggregate.approve()
        if command.get("pay"):
            aggregate.pay()
        return {"status": aggregate.status}
