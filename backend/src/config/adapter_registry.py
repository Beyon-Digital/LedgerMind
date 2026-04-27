from __future__ import annotations

from dataclasses import dataclass

from config.settings import Settings, get_settings


class AdapterPolicyError(RuntimeError):
    """Raised when adapter policy blocks startup or feature access."""


@dataclass(frozen=True, slots=True)
class AdapterCapability:
    module: str
    configured_adapter: str
    is_stub: bool
    critical: bool
    action_hint: str


@dataclass(slots=True)
class Container:
    db: object
    event_store: object
    llm: object
    adapter_capabilities: dict[str, AdapterCapability]


def resolve_database_adapter(settings: Settings):
    from infrastructure.database.postgres_adapter import PostgresAdapter
    from infrastructure.database.sqlite_adapter import SQLiteAdapter
    from infrastructure.database.supabase_adapter import SupabaseAdapter

    db_cls = {
        'sqlite': SQLiteAdapter,
        'postgres': PostgresAdapter,
        'postgresql': PostgresAdapter,
        'supabase': SupabaseAdapter,
    }.get(settings.database_adapter, SQLiteAdapter)
    return db_cls(settings)


def resolve_llm_adapter(settings: Settings):
    from infrastructure.llm.anthropic_adapter import AnthropicAdapter
    from infrastructure.llm.ollama_adapter import OllamaAdapter
    from infrastructure.llm.openai_adapter import OpenAIAdapter

    llm_cls = {
        'anthropic': AnthropicAdapter,
        'openai': OpenAIAdapter,
        'ollama': OllamaAdapter,
    }.get(settings.llm_adapter, AnthropicAdapter)
    return llm_cls()


def resolve_email_adapter(settings: Settings):
    mode = settings.email_adapter.lower()
    if mode == 'auto':
        mode = 'aws_ses' if settings.aws_ses_from_email and (settings.aws_access_key_id or settings.aws_region) else 'stub'
    if mode == 'aws_ses':
        from infrastructure.email.aws_ses_adapter import AwsSesAdapter
        return AwsSesAdapter(), 'aws_ses'
    from infrastructure.email.stub_email_adapter import StubEmailAdapter
    return StubEmailAdapter(), 'stub'


def resolve_sms_adapter(settings: Settings):
    mode = settings.sms_adapter.lower()
    if mode == 'auto':
        mode = 'aws_sms' if settings.aws_access_key_id or settings.aws_sms_origination_number or settings.aws_sms_sender_id else 'stub'
    if mode == 'aws_sms':
        from infrastructure.sms.aws_sms_adapter import AwsSmsAdapter
        return AwsSmsAdapter(), 'aws_sms'
    from infrastructure.sms.stub_sms_adapter import StubSmsAdapter
    return StubSmsAdapter(), 'stub'


def resolve_payment_adapter(settings: Settings):
    mode = settings.payment_adapter.lower()
    if mode == 'auto':
        mode = 'razorpay' if settings.razorpay_key_id else 'stub'
    if mode == 'razorpay':
        from infrastructure.payments.razorpay_adapter import RazorpayAdapter
        return RazorpayAdapter(), 'razorpay'
    from infrastructure.payments.stub_payment_adapter import StubPaymentAdapter
    return StubPaymentAdapter(), 'stub'


def resolve_signing_adapter(settings: Settings):
    mode = settings.signing_adapter.lower()
    if mode not in {'auto', 'stub'}:
        raise AdapterPolicyError(
            f"Unknown signing adapter '{settings.signing_adapter}'. Only 'stub' is currently supported."
        )
    from infrastructure.signing.stub_signing_adapter import StubSigningAdapter
    return StubSigningAdapter(), 'stub'


def collect_adapter_capabilities(settings: Settings) -> dict[str, AdapterCapability]:
    _, email_mode = resolve_email_adapter(settings)
    _, sms_mode = resolve_sms_adapter(settings)
    _, payment_mode = resolve_payment_adapter(settings)
    _, signing_mode = resolve_signing_adapter(settings)
    return {
        'database': AdapterCapability(
            module='database',
            configured_adapter=settings.database_adapter,
            is_stub=False,
            critical=True,
            action_hint='Use DATABASE_ADAPTER=postgresql or supabase for persistent runtime data.',
        ),
        'llm': AdapterCapability(
            module='llm',
            configured_adapter=settings.llm_adapter,
            is_stub=False,
            critical=True,
            action_hint='Set LLM_ADAPTER to anthropic/openai/ollama and provide provider credentials.',
        ),
        'email': AdapterCapability(
            module='email',
            configured_adapter=email_mode,
            is_stub=email_mode == 'stub',
            critical=True,
            action_hint='Set EMAIL_ADAPTER=aws_ses (or auto with AWS_SES_FROM_EMAIL + AWS credentials).',
        ),
        'sms': AdapterCapability(
            module='sms',
            configured_adapter=sms_mode,
            is_stub=sms_mode == 'stub',
            critical=True,
            action_hint='Set SMS_ADAPTER=aws_sms (or auto with AWS SMS settings).',
        ),
        'payments': AdapterCapability(
            module='payments',
            configured_adapter=payment_mode,
            is_stub=payment_mode == 'stub',
            critical=True,
            action_hint='Set PAYMENT_ADAPTER=razorpay and configure Razorpay credentials.',
        ),
        'document_signing': AdapterCapability(
            module='document_signing',
            configured_adapter=signing_mode,
            is_stub=signing_mode == 'stub',
            critical=False,
            action_hint='Configure a non-stub signing adapter once implemented.',
        ),
    }


def adapter_policy_violations(settings: Settings, capabilities: dict[str, AdapterCapability]) -> list[str]:
    if not settings.is_production:
        return []
    violations: list[str] = []
    for capability in capabilities.values():
        if capability.critical and capability.is_stub:
            violations.append(
                f"{capability.module} uses '{capability.configured_adapter}' stub adapter in production. {capability.action_hint}"
            )
    return violations


def validate_adapter_policy(settings: Settings, capabilities: dict[str, AdapterCapability]) -> None:
    violations = adapter_policy_violations(settings, capabilities)
    if violations:
        raise AdapterPolicyError('Adapter policy validation failed: ' + '; '.join(violations))


def feature_runtime_violations(feature_name: str, capabilities: dict[str, AdapterCapability]) -> list[str]:
    feature_requirements: dict[str, tuple[str, ...]] = {
        'digital_signing': ('document_signing',),
    }
    modules = feature_requirements.get(feature_name, ())
    violations: list[str] = []
    for module in modules:
        capability = capabilities.get(module)
        if capability and capability.is_stub:
            violations.append(
                f"Feature '{feature_name}' is blocked because {module} is configured as '{capability.configured_adapter}' stub. "
                f"{capability.action_hint}"
            )
    return violations


def build_container() -> Container:
    settings = get_settings()
    db = resolve_database_adapter(settings)
    llm = resolve_llm_adapter(settings)
    from infrastructure.event_store.postgres_event_store import PostgresEventStore
    event_store = PostgresEventStore(db)
    capabilities = collect_adapter_capabilities(settings)
    validate_adapter_policy(settings, capabilities)
    return Container(db=db, event_store=event_store, llm=llm, adapter_capabilities=capabilities)
