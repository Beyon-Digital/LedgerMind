from __future__ import annotations

from datetime import date, datetime
from decimal import Decimal
from typing import TYPE_CHECKING
from uuid import UUID

import strawberry
from strawberry import relay
from sqlalchemy import select

from api.graphql.permissions import IsAuthenticated
from api.graphql.types.chat import (
    Channel,
    ChannelType,
    Message,
    MessageDeletedEvent,
)
from api.graphql.types.inventory import InventoryItem
from api.graphql.types.invoices import Invoice
from api.graphql.types.ledger import Account, JournalEntry
from api.graphql.types.payroll import PayrollRun
from api.graphql.types.reconciliation import BankConnection, BankTransaction
from api.graphql.types.tax import TaxFiling
from domain.ledger.commands import CreateJournalEntry, JournalEntryLine
from infrastructure.database.models.inventory_models import InventoryItemModel
from infrastructure.database.models.invoice_models import InvoiceModel
from infrastructure.database.models.ledger_models import (
    AccountReadModel,
    JournalEntryReadModel,
)
from infrastructure.database.models.payroll_models import PayrollRunModel
from infrastructure.database.models.reconciliation_models import (
    BankConnectionModel,
    BankTransactionModel,
)
from infrastructure.database.models.tax_models import TaxFilingModel

if TYPE_CHECKING:
    from api.graphql.context import GraphQLContext


# ------------------------------------------------------------------ #
# Input types                                                          #
# ------------------------------------------------------------------ #


@strawberry.input
class CreateChannelInput:
    org_id: relay.GlobalID
    name: str
    display_name: str
    type: ChannelType = ChannelType.PUBLIC  # type: ignore[assignment]
    description: str | None = None


@strawberry.input
class SendMessageInput:
    channel_id: relay.GlobalID
    content: str
    reply_to_id: relay.GlobalID | None = None


@strawberry.input
class CreateAccountInput:
    entity_id: str
    code: str
    name: str
    type: str
    parent_code: str | None = None


@strawberry.input
class JournalEntryLineInput:
    account_id: str | None = None
    account_code: str
    debit: Decimal = Decimal("0")
    credit: Decimal = Decimal("0")
    memo: str | None = None
    tax_metadata: strawberry.scalars.JSON | None = None


@strawberry.input
class CreateJournalEntryInput:
    entity_id: str
    entry_date: date
    description: str
    lines: list[JournalEntryLineInput]
    currency: str = "USD"
    reference: str | None = None


@strawberry.input
class CreateInvoiceLineItemInput:
    description: str
    quantity: float
    unit_price: Decimal
    tax_rate: Decimal = Decimal("0")


@strawberry.input
class CreateInvoiceInput:
    entity_id: str
    counterparty: str
    issue_date: date
    due_date: date
    line_items: list[CreateInvoiceLineItemInput]
    currency: str = "USD"
    notes: str | None = None


@strawberry.input
class CreatePayrollRunInput:
    entity_id: str
    period: str
    employee_count: int
    gross_total: Decimal
    tax_withheld: Decimal
    currency: str = "USD"


@strawberry.input
class ReceiveInventoryInput:
    entity_id: str
    sku: str
    name: str
    quantity: int
    unit_cost: Decimal
    currency: str = "USD"


@strawberry.input
class ConnectBankInput:
    entity_id: str
    provider: str = "plaid-sandbox"


@strawberry.input
class MatchBankTransactionInput:
    transaction_id: relay.GlobalID
    journal_entry_id: relay.GlobalID
    category: str | None = None


@strawberry.input
class PrepareTaxFilingInput:
    entity_id: str
    period_start: str
    period_end: str
    jurisdiction: str


# ------------------------------------------------------------------ #
# Payload types                                                        #
# ------------------------------------------------------------------ #


@strawberry.type
class CreateChannelPayload:
    channel: Channel


@strawberry.type
class SendMessagePayload:
    message: Message


@strawberry.type
class EditMessagePayload:
    message: Message


@strawberry.type
class DeleteMessagePayload:
    message_id: str
    success: bool


@strawberry.type
class MarkReadPayload:
    success: bool


@strawberry.type
class ReconciliationSyncPayload:
    imported: int
    connection_id: str | None


# ------------------------------------------------------------------ #
# Mutation root                                                        #
# ------------------------------------------------------------------ #


@strawberry.type
class Mutation:
    """Root mutation type."""

    @strawberry.mutation
    def ping(self) -> str:
        """Health-check mutation — always returns ``"pong"``."""
        return "pong"

    # ---------------------------------------------------------------- #
    # Chat — channels                                                   #
    # ---------------------------------------------------------------- #

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def create_channel(
        self, info: strawberry.Info, input: CreateChannelInput
    ) -> CreateChannelPayload:
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        from application.services.chat_service import ChatService  # noqa: PLC0415

        svc = ChatService(ctx.db)
        channel = await svc.create_channel(
            org_id=actor.org_id,
            name=input.name,
            display_name=input.display_name,
            type=input.type.value,
            description=input.description,
            created_by=actor.user_id,
        )
        return CreateChannelPayload(channel=Channel.from_db(channel))

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def archive_channel(
        self, info: strawberry.Info, channel_id: relay.GlobalID
    ) -> Channel:
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        from application.services.chat_service import ChatService  # noqa: PLC0415

        svc = ChatService(ctx.db)
        channel = await svc.archive_channel(channel_id.node_id, actor.user_id)
        return Channel.from_db(channel)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def join_channel(
        self, info: strawberry.Info, channel_id: relay.GlobalID
    ) -> Channel:
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        from application.services.chat_service import ChatService  # noqa: PLC0415

        svc = ChatService(ctx.db)
        await svc.join_channel(channel_id.node_id, actor.user_id)
        channel = await svc.get_channel(channel_id.node_id)
        if channel is None:
            raise ValueError(f"Channel {channel_id.node_id} not found")
        return Channel.from_db(channel)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def leave_channel(
        self, info: strawberry.Info, channel_id: relay.GlobalID
    ) -> bool:
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        from application.services.chat_service import ChatService  # noqa: PLC0415

        svc = ChatService(ctx.db)
        await svc.leave_channel(channel_id.node_id, actor.user_id)
        return True

    # ---------------------------------------------------------------- #
    # Chat — messages                                                    #
    # ---------------------------------------------------------------- #

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def send_message(
        self, info: strawberry.Info, input: SendMessageInput
    ) -> SendMessagePayload:
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        from application.services.chat_service import ChatService  # noqa: PLC0415
        from api.graphql.pubsub import pubsub  # noqa: PLC0415

        svc = ChatService(ctx.db)
        reply_id = input.reply_to_id.node_id if input.reply_to_id else None
        message = await svc.send_message(
            org_id=actor.org_id,
            channel_id=input.channel_id.node_id,
            author_id=actor.user_id,
            content=input.content,
            reply_to_id=reply_id,
        )
        msg_obj = Message.from_db(message)
        await pubsub.publish(
            f"channel:{input.channel_id.node_id}:messages", ("added", msg_obj)
        )
        return SendMessagePayload(message=msg_obj)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def edit_message(
        self,
        info: strawberry.Info,
        message_id: relay.GlobalID,
        content: str,
    ) -> EditMessagePayload:
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        from application.services.chat_service import ChatService  # noqa: PLC0415
        from api.graphql.pubsub import pubsub  # noqa: PLC0415

        svc = ChatService(ctx.db)
        message = await svc.edit_message(message_id.node_id, actor.user_id, content)
        msg_obj = Message.from_db(message)
        if message.channel_id:
            await pubsub.publish(
                f"channel:{message.channel_id}:messages", ("edited", msg_obj)
            )
        return EditMessagePayload(message=msg_obj)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def delete_message(
        self, info: strawberry.Info, message_id: relay.GlobalID
    ) -> DeleteMessagePayload:
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        from application.services.chat_service import ChatService  # noqa: PLC0415
        from api.graphql.pubsub import pubsub  # noqa: PLC0415
        from datetime import UTC  # noqa: PLC0415

        svc = ChatService(ctx.db)
        message = await svc.delete_message(message_id.node_id, actor.user_id)
        if message.channel_id:
            event = MessageDeletedEvent(
                message_id=message.id,
                channel_id=message.channel_id,
                deleted_by=actor.user_id,
                deleted_at=message.deleted_at or datetime.now(UTC),
            )
            await pubsub.publish(
                f"channel:{message.channel_id}:messages", ("deleted", event)
            )
        return DeleteMessagePayload(message_id=message.id, success=True)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def mark_read(
        self,
        info: strawberry.Info,
        channel_id: relay.GlobalID,
        message_id: relay.GlobalID,
    ) -> MarkReadPayload:
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        from application.services.chat_service import ChatService  # noqa: PLC0415

        svc = ChatService(ctx.db)
        await svc.mark_read(actor.user_id, channel_id.node_id, message_id.node_id)
        return MarkReadPayload(success=True)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def create_ledger_account(
        self, info: strawberry.Info, input: CreateAccountInput
    ) -> Account:
        from application.commands.ledger_commands import CreateAccountHandler  # noqa: PLC0415
        from config.adapter_registry import build_container  # noqa: PLC0415

        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        if not actor.can_access_entity(input.entity_id):
            raise PermissionError("Entity is outside user scope")
        container = build_container()
        code = await CreateAccountHandler(container.event_store).handle(
            entity_id=input.entity_id,
            code=input.code,
            name=input.name,
            account_type=input.type,
            parent_code=input.parent_code,
            actor_id=actor.user_id,
        )
        async with ctx.db.session() as session:
            row = (
                await session.execute(
                    select(AccountReadModel).where(
                        AccountReadModel.entity_id == input.entity_id,
                        AccountReadModel.code == code,
                    )
                )
            ).scalar_one()
        return Account.from_db(row)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def create_journal_entry(
        self, info: strawberry.Info, input: CreateJournalEntryInput
    ) -> JournalEntry:
        from application.commands.ledger_commands import CreateJournalEntryHandler  # noqa: PLC0415
        from config.adapter_registry import build_container  # noqa: PLC0415

        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        if not actor.can_access_entity(input.entity_id):
            raise PermissionError("Entity is outside user scope")
        command = CreateJournalEntry(
            entry_date=input.entry_date,
            description=input.description,
            lines=[
                JournalEntryLine(
                    account_id=UUID(line.account_id) if line.account_id else None,
                    account_code=line.account_code,
                    debit=line.debit,
                    credit=line.credit,
                    memo=line.memo,
                    tax_metadata=line.tax_metadata,
                )
                for line in input.lines
            ],
            currency=input.currency,
            created_by=UUID(actor.user_id),
            entity_id=UUID(input.entity_id),
            reference=input.reference,
        )
        container = build_container()
        entry_id = await CreateJournalEntryHandler(container.event_store).handle(command)
        async with ctx.db.session() as session:
            row = await session.get(JournalEntryReadModel, entry_id)
        if row is None:
            raise ValueError("Created journal entry not found")
        return JournalEntry.from_db(row)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def post_journal_entry(
        self, info: strawberry.Info, entry_id: relay.GlobalID
    ) -> JournalEntry:
        from application.commands.ledger_commands import PostJournalEntryHandler  # noqa: PLC0415
        from config.adapter_registry import build_container  # noqa: PLC0415

        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        container = build_container()
        await PostJournalEntryHandler(container.event_store).handle(entry_id.node_id, actor.user_id)
        async with ctx.db.session() as session:
            row = await session.get(JournalEntryReadModel, entry_id.node_id)
        if row is None:
            raise ValueError("Journal entry not found")
        return JournalEntry.from_db(row)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def void_journal_entry(
        self, info: strawberry.Info, entry_id: relay.GlobalID, reason: str
    ) -> JournalEntry:
        from application.commands.ledger_commands import VoidJournalEntryHandler  # noqa: PLC0415
        from config.adapter_registry import build_container  # noqa: PLC0415

        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        container = build_container()
        await VoidJournalEntryHandler(container.event_store).handle(
            entry_id.node_id, actor.user_id, reason
        )
        async with ctx.db.session() as session:
            row = await session.get(JournalEntryReadModel, entry_id.node_id)
        if row is None:
            raise ValueError("Journal entry not found")
        return JournalEntry.from_db(row)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def create_invoice(
        self, info: strawberry.Info, input: CreateInvoiceInput
    ) -> Invoice:
        from application.services.invoice_service import InvoiceService  # noqa: PLC0415

        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        if not actor.can_access_entity(input.entity_id):
            raise PermissionError("Entity is outside user scope")
        svc = InvoiceService(ctx.db)
        invoice = await svc.create_invoice(
            org_id=actor.org_id,
            entity_id=input.entity_id,
            counterparty=input.counterparty,
            issue_date=input.issue_date,
            due_date=input.due_date,
            line_items=[
                {
                    "description": line.description,
                    "quantity": line.quantity,
                    "unit_price": line.unit_price,
                    "tax_rate": line.tax_rate,
                }
                for line in input.line_items
            ],
            currency=input.currency,
            notes=input.notes,
        )
        async with ctx.db.session() as session:
            row = await session.get(InvoiceModel, invoice["id"])
        if row is None:
            raise ValueError("Created invoice not found")
        return Invoice.from_db(row)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def send_invoice(self, info: strawberry.Info, invoice_id: relay.GlobalID) -> Invoice:
        from application.services.invoice_service import InvoiceService  # noqa: PLC0415

        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        svc = InvoiceService(ctx.db)
        invoice = await svc.send_invoice(actor.org_id, invoice_id.node_id)
        async with ctx.db.session() as session:
            row = await session.get(InvoiceModel, invoice["id"])
        if row is None:
            raise ValueError("Invoice not found")
        return Invoice.from_db(row)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def record_invoice_payment(
        self, info: strawberry.Info, invoice_id: relay.GlobalID, amount: Decimal
    ) -> Invoice:
        from application.services.invoice_service import InvoiceService  # noqa: PLC0415

        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        svc = InvoiceService(ctx.db)
        invoice = await svc.record_payment(actor.org_id, invoice_id.node_id, amount)
        async with ctx.db.session() as session:
            row = await session.get(InvoiceModel, invoice["id"])
        if row is None:
            raise ValueError("Invoice not found")
        return Invoice.from_db(row)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def write_off_invoice(
        self, info: strawberry.Info, invoice_id: relay.GlobalID
    ) -> Invoice:
        from application.services.invoice_service import InvoiceService  # noqa: PLC0415

        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        svc = InvoiceService(ctx.db)
        invoice = await svc.write_off(actor.org_id, invoice_id.node_id)
        async with ctx.db.session() as session:
            row = await session.get(InvoiceModel, invoice["id"])
        if row is None:
            raise ValueError("Invoice not found")
        return Invoice.from_db(row)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def create_payroll_run(
        self, info: strawberry.Info, input: CreatePayrollRunInput
    ) -> PayrollRun:
        from application.services.payroll_service import PayrollService  # noqa: PLC0415

        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        if not actor.can_access_entity(input.entity_id):
            raise PermissionError("Entity is outside user scope")
        svc = PayrollService(ctx.db)
        run = await svc.create_run(
            org_id=actor.org_id,
            entity_id=input.entity_id,
            period=input.period,
            employee_count=input.employee_count,
            gross_total=input.gross_total,
            tax_withheld=input.tax_withheld,
            currency=input.currency,
        )
        async with ctx.db.session() as session:
            row = await session.get(PayrollRunModel, run["id"])
        if row is None:
            raise ValueError("Created payroll run not found")
        return PayrollRun.from_db(row)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def process_payroll_run(
        self, info: strawberry.Info, run_id: relay.GlobalID
    ) -> PayrollRun:
        from application.services.payroll_service import PayrollService  # noqa: PLC0415

        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        svc = PayrollService(ctx.db)
        run = await svc.transition(actor.org_id, run_id.node_id, "process")
        async with ctx.db.session() as session:
            row = await session.get(PayrollRunModel, run["id"])
        if row is None:
            raise ValueError("Payroll run not found")
        return PayrollRun.from_db(row)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def approve_payroll_run(
        self, info: strawberry.Info, run_id: relay.GlobalID
    ) -> PayrollRun:
        from application.services.payroll_service import PayrollService  # noqa: PLC0415

        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        svc = PayrollService(ctx.db)
        run = await svc.transition(actor.org_id, run_id.node_id, "approve")
        async with ctx.db.session() as session:
            row = await session.get(PayrollRunModel, run["id"])
        if row is None:
            raise ValueError("Payroll run not found")
        return PayrollRun.from_db(row)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def pay_payroll_run(
        self, info: strawberry.Info, run_id: relay.GlobalID
    ) -> PayrollRun:
        from application.services.payroll_service import PayrollService  # noqa: PLC0415

        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        svc = PayrollService(ctx.db)
        run = await svc.transition(actor.org_id, run_id.node_id, "pay")
        async with ctx.db.session() as session:
            row = await session.get(PayrollRunModel, run["id"])
        if row is None:
            raise ValueError("Payroll run not found")
        return PayrollRun.from_db(row)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def receive_inventory(
        self, info: strawberry.Info, input: ReceiveInventoryInput
    ) -> InventoryItem:
        from application.services.inventory_service import InventoryService  # noqa: PLC0415

        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        if not actor.can_access_entity(input.entity_id):
            raise PermissionError("Entity is outside user scope")
        svc = InventoryService(ctx.db)
        item = await svc.receive(
            org_id=actor.org_id,
            entity_id=input.entity_id,
            sku=input.sku,
            name=input.name,
            quantity=input.quantity,
            unit_cost=input.unit_cost,
            currency=input.currency,
        )
        async with ctx.db.session() as session:
            row = await session.get(InventoryItemModel, item["id"])
        if row is None:
            raise ValueError("Inventory item not found")
        return InventoryItem.from_db(row)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def issue_inventory(
        self, info: strawberry.Info, item_id: relay.GlobalID, quantity: int
    ) -> InventoryItem:
        from application.services.inventory_service import InventoryService  # noqa: PLC0415

        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        svc = InventoryService(ctx.db)
        item = await svc.issue(actor.org_id, item_id.node_id, quantity)
        async with ctx.db.session() as session:
            row = await session.get(InventoryItemModel, item["id"])
        if row is None:
            raise ValueError("Inventory item not found")
        return InventoryItem.from_db(row)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def connect_bank(
        self, info: strawberry.Info, input: ConnectBankInput
    ) -> BankConnection:
        from application.services.reconciliation_service import ReconciliationService  # noqa: PLC0415

        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        if not actor.can_access_entity(input.entity_id):
            raise PermissionError("Entity is outside user scope")
        svc = ReconciliationService(ctx.db)
        connection = await svc.connect_bank(actor.org_id, input.entity_id, input.provider)
        async with ctx.db.session() as session:
            row = await session.get(BankConnectionModel, connection["id"])
        if row is None:
            raise ValueError("Bank connection not found")
        return BankConnection.from_db(row)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def sync_bank_transactions(
        self, info: strawberry.Info, entity_id: str
    ) -> ReconciliationSyncPayload:
        from application.services.reconciliation_service import ReconciliationService  # noqa: PLC0415

        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        if not actor.can_access_entity(entity_id):
            raise PermissionError("Entity is outside user scope")
        svc = ReconciliationService(ctx.db)
        result = await svc.sync_transactions(actor.org_id, entity_id)
        return ReconciliationSyncPayload(
            imported=result["imported"],
            connection_id=result["connectionId"],
        )

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def match_bank_transaction(
        self, info: strawberry.Info, input: MatchBankTransactionInput
    ) -> BankTransaction:
        from application.services.reconciliation_service import ReconciliationService  # noqa: PLC0415

        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        svc = ReconciliationService(ctx.db)
        tx = await svc.match_transaction(
            actor.org_id,
            input.transaction_id.node_id,
            input.journal_entry_id.node_id,
            input.category,
        )
        async with ctx.db.session() as session:
            row = await session.get(BankTransactionModel, tx["id"])
        if row is None:
            raise ValueError("Bank transaction not found")
        return BankTransaction.from_db(row)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def reconcile_bank_transaction(
        self, info: strawberry.Info, transaction_id: relay.GlobalID
    ) -> BankTransaction:
        from application.services.reconciliation_service import ReconciliationService  # noqa: PLC0415

        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        svc = ReconciliationService(ctx.db)
        tx = await svc.reconcile_transaction(actor.org_id, transaction_id.node_id)
        async with ctx.db.session() as session:
            row = await session.get(BankTransactionModel, tx["id"])
        if row is None:
            raise ValueError("Bank transaction not found")
        return BankTransaction.from_db(row)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def prepare_tax_filing(
        self, info: strawberry.Info, input: PrepareTaxFilingInput
    ) -> TaxFiling:
        from application.services.tax_filing_service import TaxFilingService  # noqa: PLC0415
        from config.adapter_registry import build_container  # noqa: PLC0415

        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        if not actor.can_access_entity(input.entity_id):
            raise PermissionError("Entity is outside user scope")
        container = build_container()
        svc = TaxFilingService(ctx.db, container.llm)
        filing = await svc.prepare_filing(
            entity_id=input.entity_id,
            org_id=actor.org_id,
            period_start=input.period_start,
            period_end=input.period_end,
            jurisdiction=input.jurisdiction,
        )
        async with ctx.db.session() as session:
            row = await session.get(TaxFilingModel, filing["id"])
        if row is None:
            raise ValueError("Tax filing not found")
        return TaxFiling.from_db(row)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def approve_tax_filing(
        self, info: strawberry.Info, filing_id: relay.GlobalID
    ) -> TaxFiling:
        from application.services.tax_filing_service import TaxFilingService  # noqa: PLC0415
        from config.adapter_registry import build_container  # noqa: PLC0415

        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        container = build_container()
        svc = TaxFilingService(ctx.db, container.llm)
        filing = await svc.approve_filing(
            org_id=actor.org_id,
            filing_id=filing_id.node_id,
            approver_id=actor.user_id,
        )
        async with ctx.db.session() as session:
            row = await session.get(TaxFilingModel, filing["id"])
        if row is None:
            raise ValueError("Tax filing not found")
        return TaxFiling.from_db(row)

    @strawberry.mutation(permission_classes=[IsAuthenticated])
    async def submit_tax_filing(
        self, info: strawberry.Info, filing_id: relay.GlobalID
    ) -> TaxFiling:
        from application.services.tax_filing_service import TaxFilingService  # noqa: PLC0415
        from config.adapter_registry import build_container  # noqa: PLC0415
        from infrastructure.tax.base_tax_adapter import BaseTaxAdapter  # noqa: PLC0415

        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        container = build_container()
        svc = TaxFilingService(ctx.db, container.llm)
        filing = await svc.submit_filing(
            org_id=actor.org_id,
            filing_id=filing_id.node_id,
            approver_id=actor.user_id,
            tax_port=BaseTaxAdapter(),
        )
        async with ctx.db.session() as session:
            row = await session.get(TaxFilingModel, filing["id"])
        if row is None:
            raise ValueError("Tax filing not found")
        return TaxFiling.from_db(row)
