from __future__ import annotations

from logging.config import fileConfig

from alembic import context
from sqlalchemy import engine_from_config, pool
from sqlalchemy.engine import make_url

from config.settings import settings
from infrastructure.database.base import Base
from infrastructure.database.models.auth_models import (
    LegalEntityModel,
    OrganisationModel,
    UserModel,
)
from infrastructure.database.models.billing_models import (
    BillingInvoiceModel,
    OrgSubscriptionModel,
    PaymentEventModel,
    PaymentOrderModel,
    SubscriptionPlanModel,
)
from infrastructure.database.models.copilot_models import (
    CopilotMessageModel,
    CopilotSuggestionModel,
)
from infrastructure.database.models.event_store_model import DomainEventRecord
from infrastructure.database.models.inventory_models import InventoryItemModel
from infrastructure.database.models.invoice_models import InvoiceModel
from infrastructure.database.models.ledger_models import (
    AccountReadModel,
    JournalEntryReadModel,
    JournalLineReadModel,
)
from infrastructure.database.models.membership_models import OrganisationMembershipModel
from infrastructure.database.models.otp_models import InvitationModel, OtpTokenModel
from infrastructure.database.models.payroll_models import PayrollRunModel
from infrastructure.database.models.rbac_models import (
    PermissionModel,
    RolePresetModel,
    RolePresetPermissionModel,
    UserRoleAssignmentModel,
)
from infrastructure.database.models.reconciliation_models import (
    BankConnectionModel,
    BankTransactionModel,
from infrastructure.database.models.tax_models import (
    AICompiledProgramModel,
    AITrainingExampleModel,
    TaxFilingModel,
)
)

config = context.config
if config.config_file_name is not None:
    fileConfig(config.config_file_name)
alembic_url = make_url(settings.database_url)
if alembic_url.drivername.startswith("postgresql+"):
    alembic_url = alembic_url.set(drivername="postgresql+psycopg")
config.set_main_option(
    "sqlalchemy.url", alembic_url.render_as_string(hide_password=False)
)
target_metadata = Base.metadata


def run_migrations_offline() -> None:
    context.configure(
        url=settings.database_url,
        target_metadata=target_metadata,
        literal_binds=True,
        compare_type=True,
    )
    with context.begin_transaction():
        context.run_migrations()


def run_migrations_online() -> None:
    connectable = engine_from_config(
        config.get_section(config.config_ini_section, {}),
        prefix="sqlalchemy.",
        poolclass=pool.NullPool,
    )
    with connectable.connect() as connection:
        context.configure(
            connection=connection, target_metadata=target_metadata, compare_type=True
        )
        with context.begin_transaction():
            context.run_migrations()


if context.is_offline_mode():
    run_migrations_offline()
else:
    run_migrations_online()
