from __future__ import annotations

from typing import TYPE_CHECKING

import strawberry
from strawberry import relay
from sqlalchemy import select

from api.graphql.permissions import IsAuthenticated
from api.graphql.types import (
    Account,
    AuditLogEntry,
    BankConnection,
    BankTransaction,
    BillingPlan,
    Channel,
    CopilotMessage,
    CopilotSuggestion,
    InventoryItem,
    Invoice,
    JournalEntry,
    JournalLine,
    LegalEntity,
    Member,
    Message,
    Organisation,
    OrganisationMembership,
    OrgSubscription,
    PayrollRun,
    Permission,
    RolePreset,
    TaxFiling,
    User,
)
from infrastructure.database.models.auth_models import (
    LegalEntityModel,
    OrganisationModel,
    UserModel,
)
from infrastructure.database.models.billing_models import (
    OrgSubscriptionModel,
    SubscriptionPlanModel,
)
from infrastructure.database.models.copilot_models import (
    CopilotMessageModel,
    CopilotSuggestionModel,
)
from infrastructure.database.models.inventory_models import InventoryItemModel
from infrastructure.database.models.invoice_models import InvoiceModel
from infrastructure.database.models.ledger_models import AccountReadModel, JournalEntryReadModel
from infrastructure.database.models.membership_models import OrganisationMembershipModel
from infrastructure.database.models.payroll_models import PayrollRunModel
from infrastructure.database.models.rbac_models import (
    PermissionModel,
    RolePresetModel,
    UserRoleAssignmentModel,
)
from infrastructure.database.models.reconciliation_models import (
    BankConnectionModel,
    BankTransactionModel,
)
from infrastructure.database.models.tax_models import TaxFilingModel

if TYPE_CHECKING:
    from api.graphql.context import GraphQLContext


@strawberry.type
class Query:
    """Root query type — all fields require authentication unless noted."""

    # ------------------------------------------------------------------ #
    # Relay node lookup (resolves any registered Node type by GlobalID)    #
    # ------------------------------------------------------------------ #
    node: relay.Node = relay.node()

    # ------------------------------------------------------------------ #
    # Current user / org                                                   #
    # ------------------------------------------------------------------ #

    @strawberry.field(permission_classes=[IsAuthenticated])
    async def me(self, info: strawberry.Info) -> User | None:
        """Return the currently authenticated user."""
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        async with ctx.db.session() as session:
            row = await session.get(UserModel, actor.user_id)
        return User.from_db(row) if row else None

    @strawberry.field(permission_classes=[IsAuthenticated])
    async def org(self, info: strawberry.Info) -> Organisation | None:
        """Return the organisation the current actor belongs to."""
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        async with ctx.db.session() as session:
            row = await session.get(OrganisationModel, actor.org_id)
        return Organisation.from_db(row) if row else None

    # ------------------------------------------------------------------ #
    # Paginated lists — all scoped to the actor's org                     #
    # ------------------------------------------------------------------ #

    @relay.connection(relay.ListConnection[LegalEntity], permission_classes=[IsAuthenticated])
    async def legal_entities(self, info: strawberry.Info) -> list[LegalEntity]:
        """All legal entities for the current organisation."""
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(LegalEntityModel).where(LegalEntityModel.org_id == actor.org_id)
                )
            ).scalars().all()
        return [LegalEntity.from_db(r) for r in rows]

    @relay.connection(relay.ListConnection[Account], permission_classes=[IsAuthenticated])
    async def accounts(self, info: strawberry.Info, entity_id: str) -> list[Account]:
        """Chart of accounts for a legal entity."""
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        if not actor.can_access_entity(entity_id):
            return []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(AccountReadModel).where(AccountReadModel.entity_id == entity_id)
                )
            ).scalars().all()
        return [Account.from_db(r) for r in rows]

    @relay.connection(relay.ListConnection[JournalEntry], permission_classes=[IsAuthenticated])
    async def journal_entries(
        self,
        info: strawberry.Info,
        entity_id: str,
    ) -> list[JournalEntry]:
        """Journal entries for a legal entity, newest first."""
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        if not actor.can_access_entity(entity_id):
            return []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(JournalEntryReadModel)
                    .where(JournalEntryReadModel.entity_id == entity_id)
                    .order_by(JournalEntryReadModel.created_at.desc())
                )
            ).scalars().all()
        return [JournalEntry.from_db(r) for r in rows]

    @relay.connection(relay.ListConnection[JournalLine], permission_classes=[IsAuthenticated])
    async def journal_lines(
        self,
        info: strawberry.Info,
        entry_id: str,
    ) -> list[JournalLine]:
        """Individual debit/credit lines for a specific journal entry."""
        from infrastructure.database.models.ledger_models import JournalLineReadModel

        ctx: GraphQLContext = info.context
        ctx.require_actor()
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(JournalLineReadModel).where(
                        JournalLineReadModel.entry_id == entry_id
                    )
                )
            ).scalars().all()
        return [JournalLine.from_db(r) for r in rows]

    @relay.connection(relay.ListConnection[Invoice], permission_classes=[IsAuthenticated])
    async def invoices(self, info: strawberry.Info, entity_id: str) -> list[Invoice]:
        """Invoices for a legal entity, newest first."""
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        if not actor.can_access_entity(entity_id):
            return []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(InvoiceModel)
                    .where(InvoiceModel.entity_id == entity_id)
                    .order_by(InvoiceModel.created_at.desc())
                )
            ).scalars().all()
        return [Invoice.from_db(r) for r in rows]

    @relay.connection(relay.ListConnection[PayrollRun], permission_classes=[IsAuthenticated])
    async def payroll_runs(self, info: strawberry.Info, entity_id: str) -> list[PayrollRun]:
        """Payroll runs for a legal entity, newest first."""
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        if not actor.can_access_entity(entity_id):
            return []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(PayrollRunModel)
                    .where(PayrollRunModel.entity_id == entity_id)
                    .order_by(PayrollRunModel.created_at.desc())
                )
            ).scalars().all()
        return [PayrollRun.from_db(r) for r in rows]

    @relay.connection(relay.ListConnection[InventoryItem], permission_classes=[IsAuthenticated])
    async def inventory_items(
        self,
        info: strawberry.Info,
        entity_id: str,
    ) -> list[InventoryItem]:
        """Inventory items for a legal entity."""
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        if not actor.can_access_entity(entity_id):
            return []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(InventoryItemModel).where(
                        InventoryItemModel.entity_id == entity_id
                    )
                )
            ).scalars().all()
        return [InventoryItem.from_db(r) for r in rows]

    @relay.connection(relay.ListConnection[BankConnection], permission_classes=[IsAuthenticated])
    async def bank_connections(
        self,
        info: strawberry.Info,
        entity_id: str,
    ) -> list[BankConnection]:
        """Bank connections for a legal entity."""
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        if not actor.can_access_entity(entity_id):
            return []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(BankConnectionModel).where(
                        BankConnectionModel.entity_id == entity_id
                    )
                )
            ).scalars().all()
        return [BankConnection.from_db(r) for r in rows]

    @relay.connection(relay.ListConnection[BankTransaction], permission_classes=[IsAuthenticated])
    async def bank_transactions(
        self,
        info: strawberry.Info,
        entity_id: str,
    ) -> list[BankTransaction]:
        """Bank transactions for a legal entity, newest first."""
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        if not actor.can_access_entity(entity_id):
            return []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(BankTransactionModel)
                    .where(BankTransactionModel.entity_id == entity_id)
                    .order_by(BankTransactionModel.created_at.desc())
                )
            ).scalars().all()
        return [BankTransaction.from_db(r) for r in rows]

    @relay.connection(relay.ListConnection[CopilotMessage], permission_classes=[IsAuthenticated])
    async def copilot_messages(
        self,
        info: strawberry.Info,
        entity_id: str,
    ) -> list[CopilotMessage]:
        """Copilot conversation history for a legal entity."""
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        if not actor.can_access_entity(entity_id):
            return []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(CopilotMessageModel)
                    .where(CopilotMessageModel.entity_id == entity_id)
                    .order_by(CopilotMessageModel.created_at.asc())
                )
            ).scalars().all()
        return [CopilotMessage.from_db(r) for r in rows]

    @relay.connection(
        relay.ListConnection[CopilotSuggestion],
        permission_classes=[IsAuthenticated],
    )
    async def copilot_suggestions(
        self,
        info: strawberry.Info,
        entity_id: str,
    ) -> list[CopilotSuggestion]:
        """Pending and historical AI suggestions for a legal entity."""
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        if not actor.can_access_entity(entity_id):
            return []
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(CopilotSuggestionModel)
                    .where(CopilotSuggestionModel.entity_id == entity_id)
                    .order_by(CopilotSuggestionModel.created_at.desc())
                )
            ).scalars().all()
        return [CopilotSuggestion.from_db(r) for r in rows]

    @relay.connection(relay.ListConnection[TaxFiling], permission_classes=[IsAuthenticated])
    async def tax_filings(self, info: strawberry.Info) -> list[TaxFiling]:
        """All tax filings for the current organisation."""
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(TaxFilingModel)
                    .where(TaxFilingModel.org_id == actor.org_id)
                    .order_by(TaxFilingModel.created_at.desc())
                )
            ).scalars().all()
        return [TaxFiling.from_db(r) for r in rows]

    @relay.connection(relay.ListConnection[BillingPlan])
    async def billing_plans(self, info: strawberry.Info) -> list[BillingPlan]:
        """All active billing plans (public, no auth required)."""
        async with info.context.db.session() as session:
            rows = (
                await session.execute(
                    select(SubscriptionPlanModel).where(SubscriptionPlanModel.is_active.is_(True))
                )
            ).scalars().all()
        return [BillingPlan.from_db(r) for r in rows]

    @relay.connection(relay.ListConnection[OrgSubscription], permission_classes=[IsAuthenticated])
    async def org_subscriptions(self, info: strawberry.Info) -> list[OrgSubscription]:
        """Active subscriptions for the current organisation."""
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(OrgSubscriptionModel).where(
                        OrgSubscriptionModel.org_id == actor.org_id
                    )
                )
            ).scalars().all()
        return [OrgSubscription.from_db(r) for r in rows]

    @relay.connection(relay.ListConnection[Permission], permission_classes=[IsAuthenticated])
    async def permissions(self, info: strawberry.Info) -> list[Permission]:
        """All available permission definitions."""
        async with info.context.db.session() as session:
            rows = (
                await session.execute(select(PermissionModel).order_by(PermissionModel.module))
            ).scalars().all()
        return [Permission.from_db(r) for r in rows]

    @relay.connection(relay.ListConnection[RolePreset], permission_classes=[IsAuthenticated])
    async def role_presets(self, info: strawberry.Info) -> list[RolePreset]:
        """Role presets available for the current organisation (system + org-specific)."""
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        from sqlalchemy import or_
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(RolePresetModel).where(
                        or_(
                            RolePresetModel.is_system.is_(True),
                            RolePresetModel.org_id == actor.org_id,
                        )
                    )
                )
            ).scalars().all()
        return [RolePreset.from_db(r) for r in rows]

    @relay.connection(relay.ListConnection[Member], permission_classes=[IsAuthenticated])
    async def members(self, info: strawberry.Info) -> list[Member]:
        """All role assignments within the current organisation."""
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(UserRoleAssignmentModel).where(
                        UserRoleAssignmentModel.org_id == actor.org_id
                    )
                )
            ).scalars().all()
        return [Member.from_db(r) for r in rows]

    @relay.connection(
        relay.ListConnection[OrganisationMembership],
        permission_classes=[IsAuthenticated],
    )
    async def org_memberships(self, info: strawberry.Info) -> list[OrganisationMembership]:
        """Membership records for all users in the current organisation."""
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(OrganisationMembershipModel).where(
                        OrganisationMembershipModel.org_id == actor.org_id
                    )
                )
            ).scalars().all()
        return [OrganisationMembership.from_db(r) for r in rows]

    # ---------------------------------------------------------------- #
    # Chat queries                                                       #
    # ---------------------------------------------------------------- #

    @relay.connection(relay.ListConnection[Channel], permission_classes=[IsAuthenticated])
    async def channels(
        self, info: strawberry.Info, org_id: relay.GlobalID
    ) -> list[Channel]:
        """Channels for an organisation, scoped to the authenticated actor's org."""
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        if org_id.node_id != actor.org_id:
            raise PermissionError("Not authorized to access channels for this organisation.")
        from infrastructure.database.models.chat_models import ChatChannelModel  # noqa: PLC0415

        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(ChatChannelModel)
                    .where(ChatChannelModel.org_id == actor.org_id)
                    .order_by(ChatChannelModel.created_at.asc())
                )
            ).scalars().all()
        return [Channel.from_db(r) for r in rows]

    @strawberry.field(permission_classes=[IsAuthenticated])
    async def channel(
        self, info: strawberry.Info, id: relay.GlobalID
    ) -> Channel | None:
        """Single channel lookup by GlobalID, scoped to the actor's org."""
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        from infrastructure.database.models.chat_models import ChatChannelModel  # noqa: PLC0415

        async with ctx.db.session() as session:
            row = (
                await session.execute(
                    select(ChatChannelModel).where(
                        ChatChannelModel.id == id.node_id,
                        ChatChannelModel.org_id == actor.org_id,
                    )
                )
            ).scalar_one_or_none()
        return Channel.from_db(row) if row else None

    @relay.connection(relay.ListConnection[Message], permission_classes=[IsAuthenticated])
    async def messages(
        self,
        info: strawberry.Info,
        channel_id: relay.GlobalID,
    ) -> list[Message]:
        """Messages in a channel, newest first. Channel must belong to actor's org."""
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        from infrastructure.database.models.chat_models import (  # noqa: PLC0415
            ChatChannelModel,
            ChatMessageModel,
        )

        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(ChatMessageModel)
                    .join(
                        ChatChannelModel,
                        ChatChannelModel.id == ChatMessageModel.channel_id,
                    )
                    .where(ChatMessageModel.channel_id == channel_id.node_id)
                    .where(ChatChannelModel.org_id == actor.org_id)
                    .order_by(ChatMessageModel.created_at.desc())
                )
            ).scalars().all()
        return [Message.from_db(r) for r in rows]

    # ---------------------------------------------------------------- #
    # Audit log queries                                                  #
    # ---------------------------------------------------------------- #

    @relay.connection(
        relay.ListConnection[AuditLogEntry], permission_classes=[IsAuthenticated]
    )
    async def audit_log(
        self, info: strawberry.Info, first: int = 50
    ) -> list[AuditLogEntry]:
        """Audit log entries for the current organisation, newest first."""
        ctx: GraphQLContext = info.context
        actor = ctx.require_actor()
        from infrastructure.database.models.audit_models import ImmutableAuditLogModel  # noqa: PLC0415

        async with ctx.db.session() as session:
            rows = (
                await session.execute(
                    select(ImmutableAuditLogModel)
                    .where(ImmutableAuditLogModel.org_id == actor.org_id)
                    .order_by(ImmutableAuditLogModel.created_at.desc())
                    .limit(first)
                )
            ).scalars().all()
        return [AuditLogEntry.from_db(r) for r in rows]
