from __future__ import annotations

from dataclasses import dataclass
from functools import lru_cache

from config.settings import get_settings
from infrastructure.database.postgres_adapter import PostgresAdapter
from infrastructure.database.sqlite_adapter import SQLiteAdapter
from infrastructure.database.supabase_adapter import SupabaseAdapter
from infrastructure.event_store.postgres_event_store import PostgresEventStore
from infrastructure.llm.anthropic_adapter import AnthropicAdapter
from infrastructure.llm.ollama_adapter import OllamaAdapter
from infrastructure.llm.openai_adapter import OpenAIAdapter


@dataclass(slots=True)
class Container:
    db: object
    event_store: object
    llm: object


@lru_cache
def build_container() -> Container:
    settings = get_settings()
    db_cls = {
        'sqlite': SQLiteAdapter,
        'postgres': PostgresAdapter,
        'postgresql': PostgresAdapter,
        'supabase': SupabaseAdapter,
    }.get(settings.database_adapter, SQLiteAdapter)
    db = db_cls(settings)
    llm_cls = {
        'anthropic': AnthropicAdapter,
        'openai': OpenAIAdapter,
        'ollama': OllamaAdapter,
    }.get(settings.llm_adapter, AnthropicAdapter)
    llm = llm_cls()
    event_store = PostgresEventStore(db)
    return Container(db=db, event_store=event_store, llm=llm)
